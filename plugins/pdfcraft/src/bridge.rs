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
pub use crate::session::ToolReply;
use crate::session::{CallFailure, Session};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

/// 只读工具：会话坏掉后可以在新子进程里重试一次。
///
/// 口径照规格 1.1：`tools` / `command_list` / `agent_folders` / `render_preview` 与
/// 纯检查、读取类工具（`doc_inspect` / `page_list` / `text_extract` / `search_text`）
/// 为 read；**其余一律按 write 处理**（未知工具名也按 write：宁可少重试一次，也不能
/// 把已经落盘的写操作重发）。
///
/// **实测**（`pdfcraft-cli` v0.23.2 的 `tools` 表）：上游给每个工具带 `read_only` 布尔，
/// 与这里逐项一致；我们按实测真名落到表上（`text_find` 取代候选名 `search_text`）。
pub const READ_ONLY_TOOLS: &[&str] = &[
    "tools",
    "command_list",
    "render_preview",
    "doc_inspect",
    "text_extract",
    "text_find",
];

pub fn is_read_only(tool: &str) -> bool {
    READ_ONLY_TOOLS.contains(&tool)
}

/// 上游同名薄封装的**候选**清单（规格 1.1 点名，共 16 个）。
///
/// 这份候选不是承诺：真实上线的清单由 `pdfcraft-cli tools` + 无头实测裁定
/// （[`WRAPPER_TOOLS`]）。实测跑不通 / 上游没有的工具不做薄封装，只保留经 `call`
/// 的可达性。上游自带的 `command_batch` 只经同名薄封装 / `call` 调用，不与插件侧
/// `batch` 混名。
pub const WRAPPER_CANDIDATES: &[&str] = &[
    // 桥 / 命令层（4）
    "command_list",
    "command_run",
    "command_batch",
    "agent_folders",
    // 渲染（1）
    "render_preview",
    // 高频 PDF 操作候选（11）
    "doc_open",
    "doc_inspect",
    "doc_save",
    "doc_export",
    "doc_close",
    "page_list",
    "text_extract",
    "search_text",
    "doc_combine",
    "doc_split",
    "doc_optimize",
];

/// 实际交付的同名薄封装清单：由**无头实测**定稿（`pdfcraft-cli` v0.23.2，217 个上游工具；
/// 实测条件：`mcp --automation-read-root <dir> --automation-write-root <dir>` + 样例 PDF），
/// 必须与 `package/manifest.json` 的 capabilities 逐项一致（有 drift 测试盯着）。
///
/// 实测结论（逐条见票 04 的验收记录）：
///
/// * 12 个候选与上游同名、无头可调：`command_list` / `command_run` / `command_batch` /
///   `render_preview` / `doc_open` / `doc_inspect` / `doc_save` / `doc_close` /
///   `text_extract` / `doc_combine` / `doc_split` / `doc_optimize`；
/// * `search_text` 在上游没有同名工具 —— 同一操作的真名是 **`text_find`**（规格 1.1
///   「实际工具名以实测为准」），按实测名上线；
/// * `agent_folders` 上游**不存在**（整个工具表里没有任何 folder / root 类工具）；
/// * `doc_export` 上游**不存在**：被拆成 `doc_export_text` / `doc_export_images` /
///   `doc_export_data` / `doc_export_office`（不猜一个「合并壳」），都不做薄封装；
/// * `page_list` 上游**不存在**：`doc_list` 列的是打开的文档、`doc_inspect` 回 doc_info
///   （含页尺寸 / 标签），语义都对不上，不做薄封装。
///
/// 这三个（`agent_folders` / `doc_export` / `page_list`）的语义都有上游真工具可达，
/// 但都只经 `call` 走，不进薄封装清单。
pub const WRAPPER_TOOLS: &[&str] = &[
    "command_list",
    "command_run",
    "command_batch",
    "render_preview",
    "doc_open",
    "doc_inspect",
    "doc_save",
    "doc_close",
    "text_extract",
    "text_find",
    "doc_combine",
    "doc_split",
    "doc_optimize",
];

/// 上游根本没有同名工具、只经 `call` 可达的候选（实测记录，`manifest` 里不出现）。
pub const WRAPPER_CANDIDATES_NOT_UPSTREAM: &[&str] = &["agent_folders", "doc_export", "page_list"];

/// 候选名 → 实测真名（同一操作的改名；`search_text` → `text_find`）。
pub const WRAPPER_RENAMED: &[(&str, &str)] = &[("search_text", "text_find")];

/// 薄封装里的 read 类（与 manifest 的 `effect: read` 逐项一致）。
///
/// 规格 1.1 的口径 + 实测：`command_list` / `render_preview` 与纯检查、读取类
/// （`doc_inspect` / `text_extract` / `text_find`）为 read；其余（`doc_open` /
/// `doc_save` / `doc_close` / `doc_combine` / `doc_split` / `doc_optimize` /
/// `command_run` / `command_batch`）为 write。上游 `tools` 表里每个工具的
/// `read_only` 布尔与这张表逐项一致（实测核对过）。
pub const WRAPPER_READ_ONLY: &[&str] = &[
    "command_list",
    "render_preview",
    "doc_inspect",
    "text_extract",
    "text_find",
];

pub fn is_wrapper(name: &str) -> bool {
    WRAPPER_TOOLS.contains(&name)
}

/// 插件侧能力（不是上游 MCP 工具）：`batch` 的项只能转发上游 MCP 工具，不能是这些。
pub const LOCAL_CAPABILITIES: &[&str] = &["ping", "state", "bootstrap", "tools", "call", "batch"];

/// `batch` 一次最多转发多少项（含 256；超过就报错，不静默截断）。
pub const BATCH_MAX_ITEMS: usize = 256;

/// `tools/list` 最多翻多少页：再多就说明上游分页坏了，别无限转圈。
pub const MAX_TOOLS_PAGES: usize = 200;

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

    /// 给报错挂上能力名：超时 / 会话中断这类报错必须说清是哪一次调用出的问题。
    pub fn named(self, tool: &str) -> BridgeError {
        match self {
            BridgeError::Timeout(text) => {
                BridgeError::Timeout(format!("能力 `{tool}` 超时：{text}"))
            }
            BridgeError::Broken(text) => {
                BridgeError::Broken(format!("能力 `{tool}` 的 MCP 会话中断：{text}"))
            }
            other => other,
        }
    }
}

pub struct Bridge {
    settings: Result<Settings, String>,
    search: CliSearch,
    cli: Option<Result<ResolvedCli, String>>,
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
                "pdfcraft-cli {}（{}）· {}",
                cli.version,
                cli.path.display(),
                settings.cli_summary()
            ),
            Some(Err(error)) => format!("pdfcraft-cli 不可用：{error}"),
            None => format!(
                "pdfcraft-cli 尚未解析（首次 MCP 调用时解析）· {}",
                settings.cli_summary()
            ),
        }
    }

    /// `tools`：翻页取上游**完整**工具表（`{ok, count, tools:[...]}`）。
    ///
    /// 上游 `tools/list` 分页时靠 `nextCursor` 往下走，插件自动翻完，不让调用方看到
    /// 「只拿到第一页」的缩水清单。
    pub fn list_tools(&mut self, cancel: &dyn Fn() -> bool) -> Result<Value, BridgeError> {
        let timeout = self.timeout_ms()?;
        let listing = self.with_session_retry(true, timeout, |session, timeout| {
            list_all_tools(session, timeout, cancel).map_err(FailureKind::from)
        })?;
        let names = tool_names(&listing);
        self.known_tools = Some(names);
        Ok(tools_payload(&listing))
    }

    /// 上游当前报出的工具名（带缓存）。
    pub fn known_tool_names(
        &mut self,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<String>, BridgeError> {
        if let Some(names) = &self.known_tools {
            return Ok(names.clone());
        }
        let timeout = self.timeout_ms()?;
        let listing = self.with_session_retry(true, timeout, |session, timeout| {
            list_all_tools(session, timeout, cancel).map_err(FailureKind::from)
        })?;
        let names = tool_names(&listing);
        self.known_tools = Some(names.clone());
        Ok(names)
    }

    /// 上游工具面里有没有这个名字。
    pub fn knows_tool(
        &mut self,
        tool: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<bool, BridgeError> {
        Ok(self
            .known_tool_names(cancel)?
            .iter()
            .any(|name| name == tool))
    }

    /// 未知工具名的报错：回显名字 + 近似候选 + 指路。
    pub fn unknown_tool(&mut self, tool: &str, cancel: &dyn Fn() -> bool) -> BridgeError {
        let candidates = self.known_tool_names(cancel).unwrap_or_default();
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
            // 只做路径解析，不做越界判定：越界由上游拒绝，错误原样透传。
            let settings = self.settings()?;
            roots::resolve(&settings, tool, &mut arguments);
        }

        // 未知工具名不发给上游：回显错名 + 近似候选 + 可用工具清单。
        // 薄封装的工具名来自上游自己的工具面（实测定稿），不必每次先问一遍 `tools/list`。
        if !is_wrapper(tool) && !self.knows_tool(tool, cancel)? {
            return Err(self.unknown_tool(tool, cancel));
        }

        let read_only = is_read_only(tool);
        self.with_session_retry(read_only, timeout, |session, timeout| {
            session
                .call_tool(tool, &arguments, timeout, cancel)
                .map_err(FailureKind::from)
        })
        .map_err(|error| error.named(tool))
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
                    "pdfcraft-cli {message}。超时不会自动重试：先看看文档状态，再按需调大配置项 timeout_ms（或本次调用的 timeout_ms）。"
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
                    Err(FailureKind::Unavailable(message)) => {
                        Err(BridgeError::Unavailable(message))
                    }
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
                            "重试之后 pdfcraft-cli 仍然{message}。超时不会再次重试。"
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
        match Session::open(&cli, &settings) {
            Ok(session) => {
                self.session = Some(session);
                Ok(())
            }
            Err(failure) => Err(format!(
                "起不来 pdfcraft-cli mcp 会话（{}）：{}",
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

/// 自动翻页取上游完整工具表：`nextCursor` 一路跟到底（最多 [`MAX_TOOLS_PAGES`] 页）。
fn list_all_tools(
    session: &mut Session,
    timeout: Duration,
    cancel: &dyn Fn() -> bool,
) -> Result<Value, CallFailure> {
    let mut tools: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_TOOLS_PAGES {
        let page = session.list_tools(cursor.as_deref(), timeout, cancel)?;
        if let Some(items) = page.get("tools").and_then(Value::as_array) {
            tools.extend(items.iter().cloned());
        }
        let next = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|value| !value.is_empty());
        match next {
            Some(value) if Some(value.clone()) != cursor => cursor = Some(value),
            _ => return Ok(json!({ "tools": tools })),
        }
    }
    Err(CallFailure::Protocol(format!(
        "上游 tools/list 翻了 {MAX_TOOLS_PAGES} 页还有 nextCursor：分页没有尽头，工具表拿不完整（已收集 {} 个工具）",
        tools.len()
    )))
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

/// 给写错工具名的人几个候选：前缀/包含优先，其次编辑距离不超过 3。
///
/// 入参是用户输入（前端人可能写中文或别的多字节字符），所以一切切分都按**字符**
/// 走，不按字节——按字节切会切在多字节字符中间而 panic（规格 1.6：错误路径不 panic）。
pub fn suggest_names(typed: &str, candidates: &[String]) -> Vec<String> {
    let needle = typed.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    // 前缀取前 4 个字符（不是前 4 个字节）。
    let prefix: String = needle.chars().take(4).collect();
    let mut scored: Vec<(usize, &String)> = candidates
        .iter()
        .filter_map(|name| {
            let lower = name.to_ascii_lowercase();
            if lower.is_empty() {
                return None;
            }
            let distance = edit_distance(&needle, &lower);
            let close = lower.contains(&needle)
                || needle.contains(&lower)
                || lower.starts_with(&prefix)
                || distance <= 3;
            close.then_some((distance, name))
        })
        .collect();
    scored.sort_by_key(|(distance, name)| (*distance, (*name).clone()));
    scored
        .into_iter()
        .take(3)
        .map(|(_, name)| name.clone())
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typo_gets_a_close_candidate() {
        let candidates: Vec<String> = ["doc_open", "doc_inspect", "doc_save", "text_extract"]
            .iter()
            .map(|name| name.to_string())
            .collect();

        let suggested = suggest_names("doc_oppen", &candidates);

        assert!(suggested.contains(&"doc_open".to_string()), "{suggested:?}");
    }

    #[test]
    fn an_unknown_tool_with_no_close_name_suggests_nothing() {
        let candidates: Vec<String> = vec!["doc_open".to_string()];
        assert!(suggest_names("zzzzzzzzzzzz", &candidates).is_empty());
    }

    #[test]
    fn a_non_ascii_unknown_tool_name_gets_suggestions_instead_of_a_panic() {
        // 规格 1.6：错误路径不许 panic。上游工具名全是 ASCII，但 `call` 的名字是
        // 用户输入：按字节切前 4 个字符会切在 "文档打开" 的字符中间。
        let candidates: Vec<String> = ["doc_open", "doc_save", "text_extract"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let suggested = suggest_names("文档打开", &candidates);
        assert!(suggested.len() <= 3, "{suggested:?}");
        assert!(
            suggested.is_empty(),
            "没有相近的 ASCII 工具名就别瞎猜：{suggested:?}"
        );
        // 全角 / 混合输入的其它形状也不能炸
        for typed in ["文档", "ｄｏｃ", "doc打", " 𝄞 ", "doc_open_文档"] {
            assert!(suggest_names(typed, &candidates).len() <= 3, "{typed}");
        }
    }

    #[test]
    fn a_four_character_prefix_still_finds_the_close_name() {
        let candidates: Vec<String> = ["doc_open", "doc_save", "text_extract"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let suggested = suggest_names("doc_zzzzz", &candidates);
        assert!(!suggested.is_empty(), "前 4 个字符 doc_ 是前缀，应当有候选");
        assert!(suggested.iter().all(|name| name.starts_with("doc_")));
    }

    #[test]
    fn an_empty_tool_name_does_not_match_every_candidate() {
        // 空串是「X 包含空串」的退化命中：不能因此把整个工具表都当候选倒出来。
        let candidates: Vec<String> = vec!["doc_open".to_string(), "doc_save".to_string()];
        assert!(suggest_names("", &candidates).is_empty());
        assert!(suggest_names("   ", &candidates).is_empty());
    }

    #[test]
    fn only_the_read_side_tools_may_be_retried() {
        assert!(is_read_only("doc_inspect"));
        assert!(is_read_only("render_preview"));
        assert!(!is_read_only("doc_save"), "写类不重试");
        assert!(!is_read_only("some_new_upstream_tool"), "未知按写处理");
    }

    #[test]
    fn local_capabilities_are_the_six_declared_ones() {
        assert_eq!(
            LOCAL_CAPABILITIES,
            &["ping", "state", "bootstrap", "tools", "call", "batch"]
        );
        assert_eq!(BATCH_MAX_ITEMS, 256);
    }

    #[test]
    fn the_tools_payload_carries_the_count_and_the_list() {
        let listing = json!({ "tools": [ { "name": "doc_open" }, { "name": "page_list" } ] });
        let payload = tools_payload(&listing);
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["count"], json!(2));
        assert_eq!(tool_names(&listing), vec!["doc_open", "page_list"]);
    }
}
