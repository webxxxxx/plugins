use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::spill::{SpillFileWriter, SpillStore, SPILL_READ_HINT};
use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};

use super::path::resolve_workspace_path;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_MAX_OUTPUT_BYTES: usize = 1024 * 1024;
const MAX_CALL_TIMEOUT_MS: u64 = 600_000;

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
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default, rename = "description")]
    _description: Option<String>,
}

#[async_trait]
impl Tool for ExecTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "exec",
            "以 argv 数组直接启动命令，不经过 shell；cwd 可选，默认工作区，full_access 模式允许工作区外目录。输出包含 stdout/stderr 与退出码；默认超时 120 秒，可用 timeout_ms 按调用覆盖（1–600000）。长脚本或含 heredoc、引号、中文的命令先用文件工具写入脚本，再以 argv 启动脚本，避免在工具参数中多层转义。description 必填：用一句简短中文说明这条命令要做什么，思考过程会显示它而不是完整命令。",
            json!({
                "type": "object",
                "properties": {
                    "argv": {
                        "type": "array",
                        "items": {"type": "string"},
                        "minItems": 1
                    },
                    "cwd": {"type": "string"},
                    "timeout_ms": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 600000,
                        "description": "本次命令超时毫秒数，缺省 120000；超时会终止整个进程树。"
                    },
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
        let timeout = match args.timeout_ms {
            Some(ms) if (1..=MAX_CALL_TIMEOUT_MS).contains(&ms) => {
                Duration::from_millis(ms)
            }
            Some(ms) => {
                return Err(ToolError::InvalidArguments(format!(
                    "timeout_ms 必须在 1 到 {MAX_CALL_TIMEOUT_MS} 之间，收到 {ms}"
                )));
            }
            None => self.timeout,
        };
        Ok(self
            .run_argv_with_timeout(context, args.argv, args.cwd.as_deref(), None, timeout)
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
        self.run_argv_with_timeout(context, argv, cwd, stdin, self.timeout)
            .await
    }

    async fn run_argv_with_timeout(
        &self,
        context: &ToolContext,
        argv: Vec<String>,
        cwd: Option<&str>,
        stdin: Option<String>,
        timeout: Duration,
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
        apply_stable_env(&mut command);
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
        let head_chars = context.spill_preview_head_chars;
        let tail_chars = context.spill_preview_tail_chars;
        let spill = context.spill.clone();

        let execution = async move {
            let stdout = read_stream(
                stdout,
                cap,
                head_chars,
                tail_chars,
                spill.as_deref().map(|store| (store, "exec-stdout")),
            );
            let stderr = read_stream(
                stderr,
                cap,
                head_chars,
                tail_chars,
                spill.as_deref().map(|store| (store, "exec-stderr")),
            );
            let (stdout, stderr, status) = tokio::join!(stdout, stderr, child.wait());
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
            result = tokio::time::timeout(timeout, execution) => result,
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
        let stdout =
            stdout.map_err(|error| ToolError::Failed(format!("读取 stdout 失败：{error}")))?;
        let stderr =
            stderr.map_err(|error| ToolError::Failed(format!("读取 stderr 失败：{error}")))?;
        let status = status.map_err(|error| ToolError::Failed(format!("等待命令失败：{error}")))?;
        guard.disarm();
        let exit_code = status.code();
        Ok(ExecOutput {
            output: format_exec_output(stdout, stderr, exit_code),
            exit_code,
        })
    }
}

/// 给子进程注入稳定环境，避免颜色、分页器与本地化消息污染输出；
/// 保留 UTF-8/LC_CTYPE 语义：若外层设了 LC_ALL，则解除它并在未显式设置
/// LC_CTYPE 时继承原值。
fn apply_stable_env(command: &mut Command) {
    command
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .env("PAGER", "cat")
        .env("GIT_PAGER", "cat")
        .env("LC_MESSAGES", "C");
    if let Some(lc_all) = std::env::var_os("LC_ALL") {
        if !lc_all.is_empty() {
            command.env_remove("LC_ALL");
            if std::env::var_os("LC_CTYPE").is_none() {
                command.env("LC_CTYPE", lc_all);
            }
        }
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

struct StreamCapture {
    content: String,
    truncated: bool,
}

fn clip_head_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    text.chars().take(max_chars).collect()
}

fn clip_tail_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let total = text.chars().count();
    if total <= max_chars {
        text.to_string()
    } else {
        text.chars().skip(total - max_chars).collect()
    }
}

fn format_exec_output(
    stdout: StreamCapture,
    stderr: StreamCapture,
    exit_code: Option<i32>,
) -> ToolOutput {
    let mut output = String::new();
    if !stdout.content.is_empty() {
        output.push_str(&stdout.content);
        if !output.ends_with('\n') {
            output.push('\n');
        }
    }
    if !stderr.content.is_empty() {
        output.push_str("[stderr]\n");
        output.push_str(&stderr.content);
        if !output.ends_with('\n') {
            output.push('\n');
        }
    }
    if stdout.truncated || stderr.truncated {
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

/// 读取一个输出流：小输出完整内联；超过内联上限时保留头尾预览，并在配置了
/// spill 存储时把完整输出（受单文件上限约束）流式写入 spill 文件。
async fn read_stream<R: AsyncRead + Unpin>(
    reader: Option<R>,
    max_inline_bytes: usize,
    preview_head_chars: usize,
    preview_tail_chars: usize,
    spill: Option<(&SpillStore, &str)>,
) -> std::io::Result<StreamCapture> {
    let Some(mut reader) = reader else {
        return Ok(StreamCapture {
            content: String::new(),
            truncated: false,
        });
    };
    let inline_cap = max_inline_bytes.max(1);
    let head_cap_bytes = preview_head_chars
        .saturating_mul(4)
        .min((inline_cap * 3 / 4).max(1));
    let tail_cap_bytes = preview_tail_chars
        .saturating_mul(4)
        .min((inline_cap / 4).max(1));
    let mut inline = Vec::new();
    let mut head = Vec::new();
    let mut tail: Vec<u8> = Vec::new();
    let mut total_bytes = 0_usize;
    let mut overflowed = false;
    let mut writer: Option<SpillFileWriter> = None;
    let mut spill_failed = false;
    let mut buffer = [0_u8; 8192];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        let chunk = &buffer[..read];
        total_bytes = total_bytes.saturating_add(read);
        if head.len() < head_cap_bytes {
            let take = (head_cap_bytes - head.len()).min(read);
            head.extend_from_slice(&chunk[..take]);
        }
        tail.extend_from_slice(chunk);
        if tail.len() > tail_cap_bytes {
            let drain = tail.len() - tail_cap_bytes;
            tail.drain(..drain);
        }
        if !overflowed {
            if inline.len() + read <= inline_cap {
                inline.extend_from_slice(chunk);
                continue;
            }
            overflowed = true;
            if let Some((store, label)) = spill {
                match store.create_writer(label).await {
                    Ok(mut new_writer) => {
                        let buffered = new_writer.write_chunk(&inline).await;
                        let current = new_writer.write_chunk(chunk).await;
                        if buffered.is_ok() && current.is_ok() {
                            writer = Some(new_writer);
                        } else {
                            spill_failed = true;
                        }
                    }
                    Err(_) => spill_failed = true,
                }
            }
        } else if let Some(active_writer) = writer.as_mut() {
            if active_writer.write_chunk(chunk).await.is_err() {
                writer = None;
                spill_failed = true;
            }
        }
    }
    if !overflowed {
        return Ok(StreamCapture {
            content: String::from_utf8_lossy(&inline).into_owned(),
            truncated: false,
        });
    }
    let head_text = clip_head_chars(&String::from_utf8_lossy(&head), preview_head_chars);
    let tail_text = clip_tail_chars(&String::from_utf8_lossy(&tail), preview_tail_chars);
    let omitted = total_bytes.saturating_sub(head_text.len() + tail_text.len());
    let spill_file = match writer {
        Some(writer) => writer.finish().await.ok(),
        None => None,
    };
    let (content, truncated) = match spill_file {
        Some(file) => {
            let mut content = format!(
                "{head_text}\n\n[... exec output spilled: {omitted} bytes omitted; full output saved to: {} ...]\n[... {SPILL_READ_HINT} to retrieve omitted output ...]\n\n{tail_text}",
                file.path.display()
            );
            if file.truncated {
                content.push_str(
                    "\n[... spill file reached its byte limit; remaining output was not saved ...]",
                );
            }
            (content, file.truncated)
        }
        None => (
            format!(
                "{head_text}\n\n[... output preview: {omitted} bytes omitted; {} ...]\n\n{tail_text}",
                if spill_failed {
                    "spill write failed, keeping head/tail preview only"
                } else {
                    "configure context storage to keep full exec output"
                }
            ),
            true,
        ),
    };
    Ok(StreamCapture {
        content,
        truncated,
    })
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
