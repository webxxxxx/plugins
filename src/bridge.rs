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

/// 上游同名薄封装（票面 23 个，顺序固定）。它们共用 `tools/call` 的同一套转发、
/// 边界与重试语义，只是参数不用套一层 `{tool, arguments}`。
pub const WRAPPER_TOOLS: &[&str] = &[
    "execute_command",
    "list_commands",
    "list_windows",
    "inspect_workbook",
    "read_range",
    "write_range",
    "set_cell",
    "get_cell",
    "evaluate_formula",
    "select",
    "format_range",
    "insert_chart",
    "create_table",
    "sort_range",
    "filter",
    "open_workbook",
    "save_workbook",
    "new_workbook",
    "undo",
    "redo",
    "screenshot",
    "list_functions",
    "agent_folders",
];

/// 上游 v0.20.0 还没有的工具（上游 AGENTS.md 里“应有”但从没实现），由插件自己回答。
pub const PLUGIN_ANSWERED_TOOLS: &[&str] = &["agent_folders"];

/// 插件侧能力（不是上游 MCP 工具）：`batch` 的项只能转发上游 MCP 工具，不能是这些。
pub const LOCAL_CAPABILITIES: &[&str] = &["ping", "state", "bootstrap", "tools", "call", "batch"];

/// `batch` 一次最多转发多少项（含 256；超过就报错，不静默截断）。
pub const BATCH_MAX_ITEMS: usize = 256;

/// 返回值文本的字节预算。宿主控制帧上限是 1 MiB（`svcd_plugin::MAX_FRAME_BYTES`），
/// 返回值还套着一层 JSON-RPC 信封，所以给信封留出余量。
pub const MAX_RESULT_TEXT_BYTES: usize = 900 * 1024;

/// 结果超出控制帧时的可读错误：说清多大、卡在哪、下一步怎么办。
pub fn oversized_result_message(tool: &str, bytes: usize) -> String {
    format!(
        "`{tool}` 的结果有 {bytes} 字节，超过宿主 1 MiB（{} 字节）的控制帧上限，整份无法交回。\n下一步：缩小查询范围（例如 read_range 只取需要的 range、list_commands 用 search 过滤），或者用 batch 分几次读。",
        1024 * 1024
    )
}

pub fn is_wrapper(name: &str) -> bool {
    WRAPPER_TOOLS.contains(&name)
}

pub fn is_plugin_answered(name: &str) -> bool {
    PLUGIN_ANSWERED_TOOLS.contains(&name)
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
    /// 上游工具面里没有这个名字：没发给上游。
    UnknownTool {
        tool: String,
        candidates: Vec<String>,
        all: Vec<String>,
    },
    /// 协议层坏掉了（握手不过 / 版本不匹配 / 上游吐非法 JSON）。
    Protocol(String),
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
            | BridgeError::Protocol(text)
            | BridgeError::Timeout(text)
            | BridgeError::Broken(text)
            | BridgeError::Upstream(text)
            | BridgeError::Cancelled(text) => text.clone(),
            BridgeError::UnknownTool {
                tool,
                candidates,
                all,
            } => {
                let hint = if candidates.is_empty() {
                    String::from("没有名字相近的工具")
                } else {
                    format!("名字相近的候选：{}", candidates.join("、"))
                };
                format!(
                    "上游没有名为 `{tool}` 的 MCP 工具（请求没有发给上游）。{hint}。\n可用工具（{} 个）：{}。\n先用 tools 能力看每个工具的参数，再调用。",
                    all.len(),
                    all.join("、")
                )
            }
        }
    }
}

pub struct Bridge {
    settings: Result<Settings, String>,
    search: CliSearch,
    cli: Option<Result<ResolvedCli, String>>,
    root_flags: Option<bool>,
    session: Option<Session>,
    /// 会话报出的工具名（一个会话一份）；会话丢了就作废。
    known_tools: Option<Vec<String>>,
}

impl Bridge {
    pub fn new(settings: Result<Settings, String>, search: CliSearch) -> Self {
        Bridge {
            settings,
            search,
            cli: None,
            root_flags: None,
            session: None,
            known_tools: None,
        }
    }

    /// 丢掉当前会话（管道断 / 超时 / 取消 / 放弃）：下次调用重新起子进程，
    /// 工具名缓存跟着作废（上游可能换了一份工具面）。
    fn drop_session(&mut self) {
        self.session = None;
        self.known_tools = None;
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
        let listing = self.with_session_retry(true, timeout, |session, timeout| {
            session.list_tools(timeout, cancel).map_err(FailureKind::from)
        })?;
        let names = tool_names(&listing);
        self.known_tools = Some(names);
        Ok(listing)
    }

    /// 上游当前报出的工具名（带缓存）。
    pub fn known_tools(&mut self, cancel: &dyn Fn() -> bool) -> Result<Vec<String>, BridgeError> {
        if let Some(names) = &self.known_tools {
            return Ok(names.clone());
        }
        let listing = self.list_tools(cancel)?;
        let _ = listing;
        Ok(self.known_tools.clone().unwrap_or_default())
    }

    /// 上游工具面里有没有这个名字（插件自己回答的几个也算）。
    pub fn knows_tool(&mut self, tool: &str, cancel: &dyn Fn() -> bool) -> Result<bool, BridgeError> {
        if is_plugin_answered(tool) {
            return Ok(true);
        }
        Ok(self.known_tools(cancel)?.iter().any(|name| name == tool))
    }

    /// 未知工具名的报错：回显名字 + 近似候选 + 指路。
    pub fn unknown_tool(&mut self, tool: &str, cancel: &dyn Fn() -> bool) -> BridgeError {
        let mut candidates = self.known_tools(cancel).unwrap_or_default();
        for name in PLUGIN_ANSWERED_TOOLS {
            if !candidates.iter().any(|item| item == name) {
                candidates.push((*name).to_string());
            }
        }
        BridgeError::UnknownTool {
            tool: tool.to_string(),
            candidates: suggest_names(tool, &candidates),
            all: candidates,
        }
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

    /// 当前配置（已校验）；配置本身有错时给出可读错误。
    pub fn settings(&self) -> Result<Settings, BridgeError> {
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
                self.drop_session();
                Err(BridgeError::Cancelled(message))
            }
            Err(FailureKind::Upstream(message)) => Err(BridgeError::Upstream(format!(
                "上游返回 JSON-RPC 错误 {message}（会话仍然可用，未重启）"
            ))),
            Err(FailureKind::Protocol(message)) => {
                // 协议层坏掉（握手不过 / 版本不匹配 / 上游吐非法 JSON）：会话丢掉，不重试。
                self.drop_session();
                Err(BridgeError::Protocol(format!(
                    "{message}\n会话已丢弃，下一次调用会重启子进程；在那之前不要重发写类调用。"
                )))
            }
            Err(FailureKind::Timeout(message)) => {
                // 超时一律不重试；顺手把会话丢掉，免得迟到的回复污染下一次调用。
                self.drop_session();
                Err(BridgeError::Timeout(format!(
                    "gridcraft-cli {message}。超时不会自动重试：先看看工作簿状态，再按需调大配置项 timeout_ms（或本次调用的 timeout_ms）。"
                )))
            }
            Err(FailureKind::Broken(message)) => {
                self.drop_session(); // 会话坏了就重启：下一次调用用新子进程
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
                        self.drop_session();
                        Err(BridgeError::Cancelled(message))
                    }
                    Err(FailureKind::Upstream(message)) => Err(BridgeError::Upstream(format!(
                        "重试时上游返回 JSON-RPC 错误 {message}"
                    ))),
                    Err(FailureKind::Protocol(message)) => {
                        self.drop_session();
                        Err(BridgeError::Protocol(message))
                    }
                    Err(FailureKind::Timeout(message)) => {
                        self.drop_session();
                        Err(BridgeError::Timeout(format!(
                            "重试之后 gridcraft-cli 仍然{message}。超时不会再次重试。"
                        )))
                    }
                    Err(FailureKind::Broken(message)) => {
                        self.drop_session();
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

/// 把会话层的失败分成「会话坏了 / 超时 / 上游抱怨 / 协议层 / 装不起来」。
enum FailureKind {
    Unavailable(String),
    Timeout(String),
    Broken(String),
    Upstream(String),
    Protocol(String),
    Cancelled(String),
}

impl From<CallFailure> for FailureKind {
    fn from(failure: CallFailure) -> Self {
        match failure {
            CallFailure::Timeout(message) => FailureKind::Timeout(message),
            CallFailure::Broken(message) => FailureKind::Broken(message),
            CallFailure::Upstream(message) => FailureKind::Upstream(message),
            CallFailure::Protocol(message) => FailureKind::Protocol(message),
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

/// 从 `tools/list` 的结果里取工具名。
pub fn tool_names(listing: &Value) -> Vec<String> {
    listing
        .get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `agent_folders` 的返回体：本插件允许读写操作的目录。
/// 上游 v0.20.0 还没实现这个工具（它跟 automation 根是同一个未实现特性），
/// 但答案本来就是插件配置里的根，自己回答比转发更准。
pub fn folders_payload(settings: &Settings) -> Value {
    json!({
        "ok": true,
        "source": "plugin",
        "read_roots": settings
            .read_roots
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>(),
        "write_root": settings.write_root.display().to_string(),
        "note": "上游 v0.20.0 的 gridcraft-cli mcp 还没有 agent_folders；这里是插件配置里的读写根，插件也在把请求交给上游之前按它们守住边界。",
    })
}

/// 给写错工具名的人几个候选：前缀/包含优先，其次编辑距离不超过 3。
pub fn suggest_names(typed: &str, candidates: &[String]) -> Vec<String> {
    let needle = typed.to_ascii_lowercase();
    let mut scored: Vec<(usize, &String)> = candidates
        .iter()
        .filter_map(|name| {
            let lower = name.to_ascii_lowercase();
            let distance = edit_distance(&needle, &lower);
            let close = lower.contains(&needle)
                || needle.contains(&lower)
                || lower.starts_with(&needle[..needle.len().min(4)])
                || distance <= 3;
            close.then_some((distance, name))
        })
        .collect();
    scored.sort_by_key(|(distance, name)| (*distance, (*name).clone()));
    scored.into_iter().take(3).map(|(_, name)| name.clone()).collect()
}

/// Levenshtein 距离：短名工具上的 3 个字符内误差足够找人名了。
fn edit_distance(left: &str, right: &str) -> usize {
    let a: Vec<char> = left.chars().collect();
    let b: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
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
