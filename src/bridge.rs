//! MCP 桥：CLI 解析、会话生命周期与重试语义。
//!
//! 规则（票面约定，也是验收点）：
//!
//! * 会话报错 / 管道断 → 丢掉这个会话，下一次调用起新子进程（即重启）；
//! * **只读**调用在会话坏掉后，在新子进程里重试一次；
//! * **写**调用不自动重试，并把「可能已执行」说清楚；
//! * 超时一律不重试（也不留在原地：直接把会话丢掉，避免管道里留着迟到的回复）；
//! * 上游的 JSON-RPC error 是协议层抱怨，会话还活着，不重启也不重试。

use crate::cli::{resolve_cli, ResolvedCli};
use crate::config::Settings;
use crate::roots;
use crate::session::{CallFailure, Session, ToolReply};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

/// 只读工具：可以在新子进程里重试，以及不适合被当成写操作。
pub const READ_ONLY_TOOLS: &[&str] = &[
    "tools",
    "list_commands",
    "list_windows",
    "inspect_workbook",
    "read_range",
    "get_cell",
    "evaluate_formula",
    "list_functions",
    "agent_folders",
    "screenshot",
];

pub fn is_read_only(tool: &str) -> bool {
    READ_ONLY_TOOLS.contains(&tool)
}

/// 去哪里找包内 CLI：插件二进制所在目录与 PATH。
#[derive(Clone, Debug)]
pub struct CliSearch {
    pub exe_dir: PathBuf,
    pub path_env: Option<OsString>,
}

impl CliSearch {
    pub fn from_process() -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        CliSearch {
            exe_dir,
            path_env: std::env::var_os("PATH"),
        }
    }
}

/// 面向用户的能力失败（都是可读文本，直接进 `ToolOutcome::Error`）。
#[derive(Clone, Debug)]
pub enum BridgeError {
    /// CLI 不可用 / 配置错：不重试、不起进程。
    Unavailable(String),
    /// 参数越界：没发给上游。
    Denied(String),
    Timeout(String),
    Broken(String),
    Upstream(String),
    Cancelled(String),
}

impl BridgeError {
    pub fn message(&self) -> String {
        match self {
            BridgeError::Unavailable(text)
            | BridgeError::Denied(text)
            | BridgeError::Timeout(text)
            | BridgeError::Broken(text)
            | BridgeError::Upstream(text)
            | BridgeError::Cancelled(text) => text.clone(),
        }
    }
}

pub struct Bridge {
    settings: Result<Settings, String>,
    search: CliSearch,
    cli: Option<Result<ResolvedCli, String>>,
    root_flags: Option<bool>,
    session: Option<Session>,
}

impl Bridge {
    pub fn new(settings: Result<Settings, String>, search: CliSearch) -> Self {
        Bridge {
            settings,
            search,
            cli: None,
            root_flags: None,
            session: None,
        }
    }

    /// `svc status` 的一行摘要：便宜，不解析 CLI、不起进程、不碰会话。
    pub fn describe(&self) -> String {
        let settings = match &self.settings {
            Ok(settings) => settings,
            Err(error) => return format!("配置有问题：{error}"),
        };
        match &self.cli {
            Some(Ok(cli)) => format!(
                "gridcraft-cli {}（{}）· {}",
                cli.version,
                cli.path.display(),
                settings.cli_summary()
            ),
            Some(Err(error)) => format!("gridcraft-cli 不可用：{error}"),
            None => format!("gridcraft-cli 尚未解析（首次 MCP 调用时解析）· {}", settings.cli_summary()),
        }
    }

    pub fn list_tools(&mut self, cancel: &dyn Fn() -> bool) -> Result<Value, BridgeError> {
        let timeout = self.timeout_ms()?;
        self.with_session_retry(true, timeout, |session, timeout| {
            session.list_tools(timeout, cancel).map_err(FailureKind::from)
        })
    }

    pub fn call_tool(
        &mut self,
        tool: &str,
        arguments: &Value,
        timeout_override: Option<u64>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<ToolReply, BridgeError> {
        let timeout = match timeout_override {
            Some(ms) => Duration::from_millis(ms),
            None => self.timeout_ms()?,
        };
        let mut arguments = arguments.clone();
        {
            let settings = self.settings()?;
            roots::enforce(&settings, tool, &mut arguments)
                .map_err(BridgeError::Denied)?;
        }
        let read_only = is_read_only(tool);
        self.with_session_retry(read_only, timeout, |session, timeout| {
            session
                .call_tool(tool, &arguments, timeout, cancel)
                .map_err(FailureKind::from)
        })
    }

    fn timeout_ms(&self) -> Result<Duration, BridgeError> {
        Ok(Duration::from_millis(self.settings()?.timeout_ms))
    }

    fn settings(&self) -> Result<Settings, BridgeError> {
        self.settings.clone().map_err(BridgeError::Unavailable)
    }

    /// 跑一次调用，按重试语义收口。
    fn with_session_retry<T>(
        &mut self,
        read_only: bool,
        timeout: Duration,
        mut action: impl FnMut(&mut Session, Duration) -> Result<T, FailureKind>,
    ) -> Result<T, BridgeError> {
        match self.attempt(&mut action, timeout) {
            Ok(value) => Ok(value),
            Err(FailureKind::Unavailable(message)) => Err(BridgeError::Unavailable(message)),
            Err(FailureKind::Cancelled(message)) => {
                self.session = None;
                Err(BridgeError::Cancelled(message))
            }
            Err(FailureKind::Upstream(message)) => Err(BridgeError::Upstream(format!(
                "上游返回 JSON-RPC 错误 {message}（会话仍然可用，未重启）"
            ))),
            Err(FailureKind::Timeout(message)) => {
                // 超时一律不重试；顺手把会话丢掉，免得迟到的回复污染下一次调用。
                self.session = None;
                Err(BridgeError::Timeout(format!(
                    "gridcraft-cli {message}。超时不会自动重试：先看看工作簿状态，再按需调大配置项 timeout_ms（或本次调用的 timeout_ms）。"
                )))
            }
            Err(FailureKind::Broken(message)) => {
                self.session = None; // 会话坏了就重启：下一次调用用新子进程
                if !read_only {
                    return Err(BridgeError::Broken(format!(
                        "MCP 会话中断（{message}）。这是写类调用，未自动重试——它可能已执行；先查一遍当前状态再决定要不要重发。会话会在下一次调用时重启。"
                    )));
                }
                // 只读调用：在新子进程里重试一次
                match self.attempt(&mut action, timeout) {
                    Ok(value) => Ok(value),
                    Err(FailureKind::Unavailable(message)) => Err(BridgeError::Unavailable(message)),
                    Err(FailureKind::Cancelled(message)) => {
                        self.session = None;
                        Err(BridgeError::Cancelled(message))
                    }
                    Err(FailureKind::Upstream(message)) => Err(BridgeError::Upstream(format!(
                        "重试时上游返回 JSON-RPC 错误 {message}"
                    ))),
                    Err(FailureKind::Timeout(message)) => {
                        self.session = None;
                        Err(BridgeError::Timeout(format!(
                            "重试之后 gridcraft-cli 仍然{message}。超时不会再次重试。"
                        )))
                    }
                    Err(FailureKind::Broken(message)) => {
                        self.session = None;
                        Err(BridgeError::Broken(format!(
                            "只读调用已在新子进程重试一次，MCP 会话仍然中断（{message}）。不再重试；插件会在下一次调用时重启会话。"
                        )))
                    }
                }
            }
        }
    }

    fn attempt<T>(
        &mut self,
        action: &mut impl FnMut(&mut Session, Duration) -> Result<T, FailureKind>,
        timeout: Duration,
    ) -> Result<T, FailureKind> {
        self.ensure_session().map_err(FailureKind::Unavailable)?;
        let session = self.session.as_mut().expect("session was just ensured");
        action(session, timeout)
    }

    fn ensure_session(&mut self) -> Result<(), String> {
        if self.session.is_some() {
            return Ok(());
        }
        let settings = self.settings.clone()?;
        let cli = self.resolve_cli()?;
        let root_flags = match self.root_flags {
            Some(value) => value,
            None => {
                let supported = detect_automation_roots(&cli, &settings);
                self.root_flags = Some(supported);
                supported
            }
        };
        match Session::open(&cli, &settings, root_flags) {
            Ok(session) => {
                self.session = Some(session);
                Ok(())
            }
            Err(failure) => Err(format!(
                "起不来 gridcraft-cli mcp 会话（{}）：{}",
                cli.path.display(),
                failure.detail()
            )),
        }
    }

    fn resolve_cli(&mut self) -> Result<ResolvedCli, String> {
        if self.cli.is_none() {
            let settings = self.settings.clone()?;
            let resolved = resolve_cli(
                &settings.cli_path,
                &self.search.exe_dir,
                self.search.path_env.as_deref(),
                &settings.env,
            );
            self.cli = Some(resolved);
        }
        match self.cli.as_ref().expect("just set") {
            Ok(cli) => Ok(cli.clone()),
            Err(error) => Err(error.clone()),
        }
    }
}

/// 探测上游 CLI 认不认 automation 根旗标（AGENTS.md 第 18 条要求，v0.20.0 尚未实现）。
/// 认就带上，不认就退回纯 `mcp`——否则会话根本起不来。
fn detect_automation_roots(cli: &ResolvedCli, settings: &Settings) -> bool {
    let Some(first_read) = settings.read_roots.first() else {
        return false;
    };
    let mut command = Command::new(&cli.path);
    command
        .arg("mcp")
        .arg("--headless")
        .arg("--automation-read-root")
        .arg(first_read)
        .arg("--automation-write-root")
        .arg(&settings.write_root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (key, value) in &settings.env {
        command.env(key, value);
    }
    let output = command.output();
    match output {
        Ok(output) if output.status.success() => true,
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            if stderr.contains("unknown option") {
                eprintln!(
                    "[gridcraft] {} 不认 --headless/--automation-*-root（实测 v0.20.0 未实现），会话改用纯 `mcp`；文件边界由插件自己守。",
                    cli.path.display()
                );
            }
            false
        }
        Err(_) => false,
    }
}

/// 把会话层的失败分成「会话坏了 / 超时 / 上游抱怨 / 装不起来」四类。
enum FailureKind {
    Unavailable(String),
    Timeout(String),
    Broken(String),
    Upstream(String),
    Cancelled(String),
}

impl From<CallFailure> for FailureKind {
    fn from(failure: CallFailure) -> Self {
        match failure {
            CallFailure::Timeout(message) => FailureKind::Timeout(message),
            CallFailure::Broken(message) => FailureKind::Broken(message),
            CallFailure::Upstream(message) => FailureKind::Upstream(message),
            CallFailure::Cancelled(message) => FailureKind::Cancelled(message),
        }
    }
}

impl Settings {
}

/// `tools` 能力的返回体：`{ok, count, tools:[...]}`。
pub fn tools_payload(result: &Value) -> Value {
    let tools = result.get("tools").cloned().unwrap_or_else(|| json!([]));
    let count = tools.as_array().map(|items| items.len()).unwrap_or(0);
    json!({ "ok": true, "count": count, "tools": tools })
}

/// `call` 能力的返回体：上游 `result` 原样带着 `content` 与 `isError`。
pub fn call_payload(tool: &str, reply: &ToolReply) -> Value {
    let mut payload = json!({
        "ok": !reply.is_error,
        "tool": tool,
        "isError": reply.is_error,
    });
    if let Some(object) = payload.as_object_mut() {
        if let Some(content) = reply.result.get("content") {
            object.insert("content".to_string(), content.clone());
        }
        for (key, value) in reply.result.as_object().into_iter().flatten() {
            if key != "content" && key != "isError" {
                object.insert(key.clone(), value.clone());
            }
        }
    }
    payload
}
