use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};

use super::path::resolve_workspace_path;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_MAX_OUTPUT_BYTES: usize = 1024 * 1024;

pub(crate) struct ExecOutput {
    pub output: ToolOutput,
    pub exit_code: Option<i32>,
}

/// 以 argv 直接启动命令的 exec 工具；不经过 shell，支持超时、输出上限与取消时终止进程树。
pub struct ExecTool {
    timeout: Duration,
    max_output_bytes: usize,
}

impl ExecTool {
    /// 创建使用默认超时与输出上限的 exec 工具。
    pub fn new() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }

    /// 设置超时。
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 设置 stdout/stderr 合计读取上限（字节）。
    pub fn with_output_limit(mut self, max_output_bytes: usize) -> Self {
        self.max_output_bytes = max_output_bytes;
        self
    }
}

impl Default for ExecTool {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct ExecArgs {
    argv: Vec<String>,
    cwd: Option<String>,
    #[serde(default, rename = "description")]
    description: Option<String>,
}

#[async_trait]
impl Tool for ExecTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "exec",
            "以 argv 数组直接启动命令，不经过 shell；cwd 可选，默认工作区，full_access 模式允许工作区外目录。输出包含 stdout/stderr 与退出码。description 必填：用一句简短中文说明这条命令要做什么，思考过程会显示它而不是完整命令。",
            json!({
                "type": "object",
                "properties": {
                    "argv": {
                        "type": "array",
                        "items": {"type": "string"},
                        "minItems": 1
                    },
                    "cwd": {"type": "string"},
                    "description": {
                        "type": "string",
                        "description": "一句话说明这条命令要做什么（例如“查看插件目录结构”），会显示在思考过程中；不要重复完整命令。"
                    }
                },
                "required": ["argv", "description"],
                "additionalProperties": false
            }),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::Execute
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let args: ExecArgs = serde_json::from_value(arguments)
            .map_err(|error| ToolError::InvalidArguments(error.to_string()))?;
        if args
            .description
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .is_none()
        {
            return Err(ToolError::InvalidArguments(
                "description 必填：用一句简短中文说明这条命令要做什么".to_string(),
            ));
        }
        Ok(self
            .run_argv(context, args.argv, args.cwd.as_deref(), None)
            .await?
            .output)
    }
}

impl ExecTool {
    pub(crate) async fn run_argv(
        &self,
        context: &ToolContext,
        argv: Vec<String>,
        cwd: Option<&str>,
        stdin: Option<String>,
    ) -> Result<ExecOutput, ToolError> {
        if argv.is_empty() || argv[0].trim().is_empty() {
            return Err(ToolError::InvalidArguments("argv 不能为空".to_string()));
        }
        let cwd = match cwd {
            Some(cwd) => {
                let path = resolve_workspace_path(
                    &context.workspace,
                    cwd,
                    true,
                    context.full_access,
                )?;
                if !path.is_dir() {
                    return Err(ToolError::Failed(format!("cwd 不是目录：{cwd}")));
                }
                path
            }
            None => std::fs::canonicalize(&context.workspace)
                .map_err(|error| ToolError::Failed(format!("workspace 不可用：{error}")))?,
        };

        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .current_dir(&cwd)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);

        let mut child = command
            .spawn()
            .map_err(|error| ToolError::Failed(format!("无法启动命令：{error}")))?;
        let mut guard = ProcessTreeGuard::new(child.id());
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let mut stdin_writer = match (stdin, child.stdin.take()) {
            (Some(input), Some(mut pipe)) => Some(tokio::spawn(async move {
                let _ = pipe.write_all(input.as_bytes()).await;
                let _ = pipe.shutdown().await;
            })),
            _ => None,
        };
        let cap = self.max_output_bytes;

        let execution = async move {
            let (stdout, stderr, status) = tokio::join!(
                read_capped(stdout, cap),
                read_capped(stderr, cap),
                child.wait()
            );
            (stdout, stderr, status)
        };

        let result = tokio::select! {
            _ = context.cancel.cancelled() => {
                guard.kill();
                if let Some(writer) = stdin_writer.take() {
                    writer.abort();
                }
                return Err(ToolError::Cancelled);
            }
            result = tokio::time::timeout(self.timeout, execution) => result,
        };

        let (stdout, stderr, status) = match result {
            Ok(result) => result,
            Err(_elapsed) => {
                guard.kill();
                if let Some(writer) = stdin_writer.take() {
                    writer.abort();
                }
                return Err(ToolError::TimedOut);
            }
        };
        if let Some(writer) = stdin_writer.take() {
            writer.abort();
        }
        let (stdout, stdout_truncated) =
            stdout.map_err(|error| ToolError::Failed(format!("读取 stdout 失败：{error}")))?;
        let (stderr, stderr_truncated) =
            stderr.map_err(|error| ToolError::Failed(format!("读取 stderr 失败：{error}")))?;
        let status = status.map_err(|error| ToolError::Failed(format!("等待命令失败：{error}")))?;
        guard.disarm();
        let exit_code = status.code();
        Ok(ExecOutput {
            output: format_exec_output(
                stdout,
                stdout_truncated,
                stderr,
                stderr_truncated,
                exit_code,
            ),
            exit_code,
        })
    }
}

struct ProcessTreeGuard {
    pid: Option<u32>,
}

impl ProcessTreeGuard {
    fn new(pid: Option<u32>) -> Self {
        Self { pid }
    }

    fn kill(&mut self) {
        if let Some(pid) = self.pid.take() {
            kill_process_tree(pid);
        }
    }

    fn disarm(&mut self) {
        self.pid = None;
    }
}

impl Drop for ProcessTreeGuard {
    fn drop(&mut self) {
        self.kill();
    }
}

fn format_exec_output(
    stdout: String,
    stdout_truncated: bool,
    stderr: String,
    stderr_truncated: bool,
    exit_code: Option<i32>,
) -> ToolOutput {
    let mut output = String::new();
    if !stdout.is_empty() {
        output.push_str(&stdout);
        if !output.ends_with('\n') {
            output.push('\n');
        }
    }
    if !stderr.is_empty() {
        output.push_str("[stderr]\n");
        output.push_str(&stderr);
        if !output.ends_with('\n') {
            output.push('\n');
        }
    }
    if stdout_truncated || stderr_truncated {
        output.push_str("[输出已截断]\n");
    }
    match exit_code {
        Some(code) => output.push_str(&format!("[exit code: {code}]")),
        None => output.push_str("[exit code: none]"),
    }
    let is_error = exit_code != Some(0);
    ToolOutput {
        content: output,
        is_error,
    }
}

async fn read_capped<R: AsyncRead + Unpin>(
    reader: Option<R>,
    cap: usize,
) -> std::io::Result<(String, bool)> {
    let Some(mut reader) = reader else {
        return Ok((String::new(), false));
    };
    let mut output = Vec::new();
    let mut truncated = false;
    let mut buffer = [0_u8; 8192];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        if output.len() < cap {
            let take = (cap - output.len()).min(read);
            output.extend_from_slice(&buffer[..take]);
            if take < read {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    Ok((String::from_utf8_lossy(&output).into_owned(), truncated))
}

#[cfg(unix)]
pub(crate) fn kill_process_tree(pid: u32) {
    let _ = std::process::Command::new("kill")
        .args(["-KILL".to_string(), format!("-{pid}")])
        .status();
    let _ = std::process::Command::new("kill")
        .args(["-KILL".to_string(), pid.to_string()])
        .status();
}

#[cfg(windows)]
pub(crate) fn kill_process_tree(pid: u32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .output();
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn kill_process_tree(_pid: u32) {}
