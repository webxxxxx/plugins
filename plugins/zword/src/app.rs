//! 能力层：`ping`/`state`/`bootstrap` 走 runtime，`zword_call` 与 4 个精选逆向
//! 能力走引擎桥。
//!
//! 精选能力（`find_function`、`decompile`、`callers`、`find_string`）映射上游同名
//! MCP 工具，参数名与上游 schema 一致、不新增语义；`zword_call {tool, arguments}`
//! 把任意上游 MCP 工具转发给内置引擎：参数校验与错误由上游负责，插件只挡黑名单
//! （`patch_write`、`debug_*`、`show_in_gui`、`set_session_focus`），并原样透传
//! 上游 JSON 文本；超过 1 MiB 的结果走宿主 blob 通道（`$blobPath`），不静默截断；
//! 上游工具级 `isError` 映射为能力错误结果并保留原始文本。
//! `zword_tools` 实时向运行中的子进程要权威目录（不落快照）。
//! `list_store` 映射上游同名工具（只读列库，结果原样透传）；`store_clear` 由插件
//! 自己在配置解析出的 store 目录里清理（默认只清 sweep 中间产物，`force` 才删整库，
//! 删前停掉常驻子进程）。

use std::path::Path;
use std::sync::Mutex;

use serde_json::{json, Value};
use svcd_plugin::blob::BlobWriter;
use svcd_plugin::{CallCancel, Context, ParallelPlugin, Plugin, ToolOutcome};
use webxui_app_runtime::Runtime;

use crate::bridge::{CallSubject, EngineBridge, Stopped, ENGINE_STDERR_MARKER};
use crate::config::{self, ZwordConfig};
use crate::lock;
use crate::store::{self, ClearMode, ClearOutcome};

/// 内联结果的字节上限（宿主控制帧 1 MiB，留出 JSON-RPC / content 信封余量）。
pub const MAX_INLINE_BYTES: usize = 1024 * 1024 - 4096;

/// 黑名单的单一文案来源（拒绝说明与测试都引用它）。
pub const BLACKLIST_NOTE: &str = "patch_write、debug_*、show_in_gui、set_session_focus";

/// 实时目录能力的名字（错误文案与契约测试都引用它）。
pub const CAPABILITY_TOOLS: &str = "zword_tools";

/// 只读列库能力的名字（映射上游同名工具）。
pub const CAPABILITY_LIST_STORE: &str = "list_store";

/// 清理分析库能力的名字（插件自己实现，不是上游工具）。
pub const CAPABILITY_STORE_CLEAR: &str = "store_clear";

/// 4 个精选逆向能力：每个都映射上游同名 MCP 工具（参数名与上游 schema 一致）。
pub const CURATED_CAPABILITIES: [&str; 4] =
    ["find_function", "decompile", "callers", "find_string"];

/// 引擎因为 store 目录 ACL 校验失败而拒绝时附的提示（原样保留上游说明，不自动搬目录）。
pub const STORE_ACL_HINT: &str = "提示：这是引擎对 store 目录的 ACL 校验失败。请在插件配置里把 store_dir 改到你自己有控制权的短路径目录（例如 %LOCALAPPDATA%\\zword\\store 或 ~/.local/share/zword/store），保存后重试；插件不会自动搬动或修改已有 store 目录。";

/// 插件后端：标准 runtime 能力 + zword 能力。
pub struct ZwordApp {
    runtime: Mutex<Runtime>,
    bridge: EngineBridge,
    /// 运行期读到非法配置时的明确错误（不静默改用默认值）；引擎类能力原样回报它。
    config_error: Option<String>,
    temp_dir: Option<std::path::PathBuf>,
}

impl ZwordApp {
    /// 宿主入口：读插件配置（`SVCD_CONFIG` 或安装目录的 `config`），没配置按默认值。
    pub fn new(context: &Context) -> Self {
        Self::from_config_result(context, config::load_runtime_config(context))
    }

    /// 配置解析结果可能是错误：引擎类能力返回那句错误，runtime 能力不受影响。
    pub fn from_config_result(context: &Context, config: Result<ZwordConfig, String>) -> Self {
        match config {
            Ok(config) => Self::with_config(context, config),
            Err(error) => {
                let mut app = Self::with_config(context, ZwordConfig::from_context(context));
                app.config_error = Some(error);
                app
            }
        }
    }

    /// 显式配置构造（测试用）。
    pub fn with_config(context: &Context, config: ZwordConfig) -> Self {
        let runtime = Runtime::new(context);
        let temp_dir = config.temp_dir.clone();
        ZwordApp {
            runtime: Mutex::new(runtime),
            bridge: EngineBridge::new(config),
            config_error: None,
            temp_dir,
        }
    }
}

impl ParallelPlugin for ZwordApp {
    const CAPABILITIES: &'static [&'static str] = &[
        "ping",
        "state",
        "bootstrap",
        "find_function",
        "decompile",
        "callers",
        "find_string",
        "zword_tools",
        "zword_call",
        "list_store",
        "store_clear",
    ];

    fn call(&self, name: &str, arguments: &Value) -> ToolOutcome {
        self.call_cancellable(&CallCancel::never(), name, arguments)
    }

    fn call_cancellable(&self, cancel: &CallCancel, name: &str, arguments: &Value) -> ToolOutcome {
        if !is_engine_capability(name) {
            let mut runtime = lock(&self.runtime);
            return Plugin::call_cancellable(&mut *runtime, cancel, name, arguments);
        }
        // 运行期读到非法配置时，引擎类能力原样回报那条错误（不静默改用默认值；
        // store_clear 尤其不能拿默认目录顶替，否则会删错地方）。
        if let Some(error) = &self.config_error {
            return ToolOutcome::error(error.clone());
        }
        match name {
            "zword_call" => zword_call(&self.bridge, self.temp_dir.as_deref(), cancel, arguments),
            CAPABILITY_STORE_CLEAR => store_clear(&self.bridge, cancel, arguments),
            CAPABILITY_LIST_STORE => same_name_tool(
                &self.bridge,
                self.temp_dir.as_deref(),
                cancel,
                name,
                arguments,
            ),
            CAPABILITY_TOOLS => {
                zword_tools(&self.bridge, self.temp_dir.as_deref(), cancel, arguments)
            }
            capability => same_name_tool(
                &self.bridge,
                self.temp_dir.as_deref(),
                cancel,
                capability,
                arguments,
            ),
        }
    }

    fn status(&self) -> Option<String> {
        Some(match &self.config_error {
            Some(error) => format!("zword 插件配置非法：{error}"),
            None => self.bridge.status_text(),
        })
    }
}

/// 这个能力名是不是 4 个精选逆向能力之一（与上游工具同名）。
pub fn is_curated(capability: &str) -> bool {
    CURATED_CAPABILITIES.contains(&capability)
}

/// 这个能力走不走引擎桥（`zword_call`、`zword_tools`、4 个精选能力，以及
/// `list_store` / `store_clear`）。
fn is_engine_capability(capability: &str) -> bool {
    capability == "zword_call"
        || capability == CAPABILITY_TOOLS
        || capability == CAPABILITY_LIST_STORE
        || capability == CAPABILITY_STORE_CLEAR
        || is_curated(capability)
}

/// 把同名上游工具原样转发一次（4 个精选能力与 `list_store` 共用）：arguments
/// 不改写、不增删（`null` 视为空对象，与 `zword_call` 缺省 `arguments` 的语义一致）。
fn same_name_tool(
    bridge: &EngineBridge,
    temp_dir: Option<&Path>,
    cancel: &CallCancel,
    capability: &str,
    arguments: &Value,
) -> ToolOutcome {
    let tool_arguments = match arguments {
        Value::Object(map) => Value::Object(map.clone()),
        Value::Null => json!({}),
        _ => {
            return ToolOutcome::error(format!(
                "{capability} 的输入必须是 JSON 对象，参数名与上游 zword 工具 {capability} 的 inputSchema 一致（可用 zword_tools {{\"name\":\"{capability}\"}} 查看）"
            ));
        }
    };
    forward_tool(
        bridge,
        temp_dir,
        cancel,
        &CallSubject::same_name_tool(capability),
        &tool_arguments,
    )
}

/// 把一次上游工具调用交回宿主：结果原样透传，桥接与上游错误原样成为能力错误。
fn forward_tool(
    bridge: &EngineBridge,
    temp_dir: Option<&Path>,
    cancel: &CallCancel,
    subject: &CallSubject,
    tool_arguments: &Value,
) -> ToolOutcome {
    match bridge.call(cancel, subject, tool_arguments) {
        Ok(response) => render_response(subject.capability(), &response, temp_dir),
        Err(error) => ToolOutcome::error(with_store_hint(error.message)),
    }
}

/// 黑名单：这些工具不会转发给上游，命中时返回明确的"为什么不执行"。
fn deny_reason(tool: &str) -> Option<&'static str> {
    match tool {
        "patch_write" => {
            Some("写补丁需要引擎的 --patch-output-dir，本插件不开放该能力面（上游默认关闭）")
        }
        "show_in_gui" => Some("桌面预览（zword-gui）不在本插件范围内：插件只内置 zword-mcp 引擎，不新增页面或前端改动"),
        "set_session_focus" => {
            Some("本插件以 --no-local-session 常驻单会话运行，没有可切换的本地 UI 会话")
        }
        _ if tool.starts_with("debug_") => {
            Some("调试器能力需要引擎的 --enable-debugger，本插件不开放该能力面（上游默认关闭）")
        }
        _ => None,
    }
}

fn zword_call(
    bridge: &EngineBridge,
    temp_dir: Option<&Path>,
    cancel: &CallCancel,
    arguments: &Value,
) -> ToolOutcome {
    let Some(tool) = arguments
        .get("tool")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|tool| !tool.is_empty())
    else {
        return ToolOutcome::error(
            "zword_call 需要 tool（上游 zword MCP 工具名字符串），例如 {\"tool\":\"find_function\",\"arguments\":{...}}",
        );
    };
    // 黑名单优先于参数校验：命中就必须给出"为什么不执行"，与 arguments 合法性无关。
    if let Some(reason) = deny_reason(tool) {
        return ToolOutcome::error(format!(
            "zword_call 已拒绝执行上游工具 \"{tool}\"：{reason}。该工具属于插件黑名单（{BLACKLIST_NOTE}），插件没有向 zword 引擎发起任何调用，重试也不会执行。"
        ));
    }
    if let Some(object) = arguments.as_object() {
        if let Some(unknown) = object
            .keys()
            .find(|key| *key != "tool" && *key != "arguments")
        {
            return ToolOutcome::error(format!(
                "zword_call 不接受未知参数 \"{unknown}\"（只接受 tool 与 arguments）"
            ));
        }
    }
    let tool_arguments = match arguments.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(_) => {
            return ToolOutcome::error(format!(
                "zword_call 的 arguments 必须是 JSON 对象（转发给上游工具 \"{tool}\" 前已拒绝）"
            ));
        }
    };
    match bridge.call(
        cancel,
        &CallSubject::tool("zword_call", tool),
        &tool_arguments,
    ) {
        Ok(response) => render_response(tool, &response, temp_dir),
        Err(error) => ToolOutcome::error(with_store_hint(error.message)),
    }
}

/// `store_clear {force?}`：插件自己在解析出的 store 目录里删。
///
/// 顺序固定：先校验目标（只允许配置解析出的那个 store 目录）→ 在持有桥的串行化
/// 闸门期间停掉常驻子进程并删除（默认只清 sweep 中间产物，`force` 才删整库）→
/// 不自动重启子进程（下次能力调用会重新拉起）。删除失败（占用/ACL/不可写）返回
/// 明确错误，不谎报成功。
fn store_clear(bridge: &EngineBridge, cancel: &CallCancel, arguments: &Value) -> ToolOutcome {
    let mode = match parse_store_clear_arguments(arguments) {
        Ok(mode) => mode,
        Err(error) => return ToolOutcome::error(error),
    };
    let config = bridge.config();
    let store = config.store_dir.clone();
    if let Err(error) =
        store::check_clear_target(&store, &config.engine, config.temp_dir.as_deref())
    {
        return ToolOutcome::error(format!("store_clear 未执行：{error}；没有删除任何文件"));
    }
    let cleared = bridge.with_engine_stopped(cancel, || store::clear(&store, mode, cancel));
    let (stopped, outcome) = match cleared {
        Ok(pair) => pair,
        Err(error) => {
            return ToolOutcome::error(format!(
                "store_clear 未执行：无法停止常驻 zword 引擎子进程（{}）；没有删除任何文件，可稍后重试",
                error.message
            ));
        }
    };
    render_clear(&store, stopped, &outcome)
}

/// `store_clear` 只认 `force`：删哪个目录由配置解析决定，不接受任何指定路径的参数。
fn parse_store_clear_arguments(arguments: &Value) -> Result<ClearMode, String> {
    let object = match arguments {
        Value::Null => return Ok(ClearMode::Sweep),
        Value::Object(map) => map,
        other => {
            return Err(format!(
                "store_clear 的 arguments 必须是 JSON 对象（收到 {other}）；留空 {{}} 只清 sweep 中间产物，{{\"force\":true}} 才删整个 store 目录"
            ));
        }
    };
    if let Some(unknown) = object.keys().find(|key| *key != "force") {
        return Err(format!(
            "store_clear 不接受参数 \"{unknown}\"：删除目标固定是插件配置解析出的那个 store 目录，不能用参数指定别的路径；只接受 force（布尔，true 才删整个 store 目录）"
        ));
    }
    match object.get("force") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(ClearMode::Sweep),
        Some(Value::Bool(true)) => Ok(ClearMode::Force),
        Some(other) => Err(format!(
            "store_clear 的 force 必须是布尔（是 {other}）；缺省 false 只清 sweep 中间产物，true 才删整个 store 目录"
        )),
    }
}

fn render_clear(store: &Path, stopped: Option<Stopped>, outcome: &ClearOutcome) -> ToolOutcome {
    if !outcome.ok() {
        return ToolOutcome::error(clear_failure_message(store, stopped.as_ref(), outcome));
    }
    let engine = match &stopped {
        Some(stopped) => json!({
            "stopped": true,
            "pid": stopped.pid,
            "forced_kill": stopped.forced_kill
        }),
        None => json!({"stopped": false, "pid": Value::Null, "forced_kill": false}),
    };
    // 这是插件自己的清理报告（不是引擎 JSON），所以用 `cleared` 而不是引擎那个 `status`。
    let payload = json!({
        "cleared": true,
        "mode": outcome.mode.label(),
        "store": store.display().to_string(),
        "store_existed": outcome.store_existed,
        "store_removed": outcome.store_removed,
        "engine": engine,
        "removed": outcome
            .removed
            .iter()
            .map(|removed| json!({"name": removed.name, "bytes": removed.bytes}))
            .collect::<Vec<_>>(),
        "freed_bytes": outcome.freed_bytes,
        "kept": outcome.kept,
        "note": clear_note(outcome),
    });
    ToolOutcome::Text(payload.to_string())
}

fn clear_note(outcome: &ClearOutcome) -> String {
    if !outcome.store_existed {
        return "store 目录不存在，没有可清理的内容；下次引擎调用会重新创建它".to_string();
    }
    const TAIL: &str = "引擎不会自动重启，下次能力调用会重新拉起子进程";
    match outcome.mode {
        ClearMode::Force => format!(
            "整个 store 目录已删除（含全部已分析二进制与索引，需要重新分析）；{TAIL}并重新创建 store"
        ),
        ClearMode::Sweep if outcome.removed.is_empty() => format!(
            "store 里没有 sweep 中间产物，什么都没删（其余分析产物保留）；{TAIL}。若上游把 sweep 产物放在别处，请用 {{\"force\":true}} 删整库"
        ),
        ClearMode::Sweep => format!(
            "只删了 sweep 中间产物，其余分析产物按上游布局保留（需要删整库请用 {{\"force\":true}}）；{TAIL}"
        ),
    }
}

/// 删不干净的报错文案：说清删了什么、剩下什么，不谎报成功。
fn clear_failure_message(
    store: &Path,
    stopped: Option<&Stopped>,
    outcome: &ClearOutcome,
) -> String {
    let mut message = format!(
        "store_clear 未完成（mode={}，store={}）：",
        outcome.mode.label(),
        store.display()
    );
    if outcome.cancelled {
        message.push_str("宿主取消了本次调用（cancelled），删到一半就停了；");
    }
    if !outcome.failures.is_empty() {
        let reasons: Vec<String> = outcome
            .failures
            .iter()
            .map(|failure| format!("{} 删除失败（{}）", failure.name, failure.reason))
            .collect();
        message.push_str(&reasons.join("；"));
        message.push('；');
    }
    if outcome.removed.is_empty() {
        message.push_str("已删除：无");
    } else {
        let removed: Vec<String> = outcome
            .removed
            .iter()
            .map(|removed| format!("{}（{} 字节）", removed.name, removed.bytes))
            .collect();
        message.push_str(&format!("已删除：{}", removed.join("、")));
    }
    message.push('；');
    if outcome.kept.is_empty() {
        message.push_str("仍保留：无");
    } else {
        message.push_str(&format!("仍保留：{}", outcome.kept.join("、")));
    }
    message.push_str(&format!(
        "；按文件大小估算释放了 {} 字节，磁盘没有完全回收，不报告成功",
        outcome.freed_bytes
    ));
    match stopped {
        Some(stopped) => message.push_str(&format!("；已停止引擎子进程 pid {}", stopped.pid)),
        None => message.push_str("；调用前引擎子进程未启动"),
    }
    message.push_str("；请关掉占用该目录的程序（或停插件的常驻引擎）后重试");
    message
}

/// `zword_tools` 的目录分页规则（与上游 `discover_tools` 一致：1..=20，默认 10）。
pub const DEFAULT_TOOLS_LIMIT: u64 = 10;
pub const MAX_TOOLS_LIMIT: u64 = 20;
/// `name` 与 `query` 的字节上限（同上游 `discover_tools`）。
pub const MAX_TOOLS_QUERY_BYTES: usize = 128;
/// 目录行 `summary` 的字符上限（同上游 `discover_tools` 的截断长度）。
pub const TOOLS_SUMMARY_CHARS: usize = 180;

/// 目录（含无参路径与 query 检索）的一句下一步提示。
const CATALOG_NEXT: &str = "用 zword_tools {\"name\":\"<工具名>\"} 取该工具的完整描述与 inputSchema，再用 zword_call {\"tool\":\"<工具名>\",\"arguments\":{…}} 调用（4 个精选能力也可直接调用）；行的 read_only_hint 来自上游 readOnlyHint；按 next_offset 续页。";

/// `zword_tools`：实时向运行中的子进程要权威目录，插件按上游 `discover_tools`
/// 的规则检索与分页（上游那个工具只在 `--tools compact` 会话里注册，本插件按规格
/// 不给 `--tools`，所以拿不到它，只能自己按同一套规则整理 live `tools/list`）。
///
/// 返回字段名沿用上游真实回复：目录路径的 `status`/`total`/`offset`/`tools`/
/// `next_offset` 与行的 `name`/`summary`/`read_only_hint` 取自上游 `discover_tools`，
/// `instructions`/`serverInfo`/`_meta` 取自上游 `initialize` 结果（`_meta` 的键是
/// `zword/launch`），`name` 路径的 `tool` 是上游工具的完整定义。
fn zword_tools(
    bridge: &EngineBridge,
    temp_dir: Option<&Path>,
    cancel: &CallCancel,
    arguments: &Value,
) -> ToolOutcome {
    let empty = serde_json::Map::new();
    let fields = match arguments {
        Value::Object(map) => map,
        Value::Null => &empty,
        _ => {
            return ToolOutcome::error(
                "zword_tools 的输入必须是 JSON 对象（可接受 name、query、offset、limit）"
                    .to_string(),
            );
        }
    };
    let tools_input = match parse_tools_input(fields) {
        Ok(input) => input,
        Err(message) => return ToolOutcome::error(message),
    };

    // 目录只能实时向运行中的子进程要：不接受任何静态快照。
    let catalog = match bridge.tools_list(cancel, CAPABILITY_TOOLS) {
        Ok(catalog) => catalog,
        Err(error) => return ToolOutcome::error(error.message),
    };
    let tools = match catalog.tools() {
        Ok(tools) => tools,
        Err(error) => return ToolOutcome::error(error.message),
    };

    if let Some(name) = &tools_input.name {
        let Some(tool) = tools
            .iter()
            .find(|tool| tool.get("name").and_then(Value::as_str) == Some(name.as_str()))
        else {
            return ToolOutcome::error(format!(
                "{CAPABILITY_TOOLS} 未找到上游工具 \"{name}\"（上游 tools/list 当前共 {} 个工具）；可用 {{\"query\":\"关键词\"}} 检索，或不带参数看分页目录",
                tools.len()
            ));
        };
        let payload = json!({"status": "ok", "tool": tool});
        return deliver_json(CAPABILITY_TOOLS, &payload, temp_dir);
    }

    // 空或纯空白的 query 与"没给 query"同义（目录模式）。
    let normalized = tools_input
        .query
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let query = (!normalized.is_empty()).then_some(normalized.as_str());
    let words: Vec<String> = normalized.split_whitespace().map(str::to_string).collect();
    let mut matches: Vec<(MatchRank, &Value)> = tools
        .iter()
        .filter_map(|tool| catalog_rank(tool, &normalized, &words).map(|rank| (rank, tool)))
        .collect();
    matches.sort_by_key(|(rank, _)| *rank);
    let total = matches.len();
    let offset = tools_input.offset as usize;
    let rows: Vec<Value> = matches
        .iter()
        .skip(offset)
        .take(tools_input.limit as usize)
        .map(|(_, tool)| catalog_row(tool))
        .collect();
    let next_offset = (offset + rows.len() < total).then_some(offset + rows.len());
    let next_arguments = if let Some(query) = query {
        json!({"query": query, "offset": next_offset.unwrap_or(0), "limit": tools_input.limit})
    } else {
        json!({"offset": next_offset.unwrap_or(0), "limit": tools_input.limit})
    };

    let mut payload = serde_json::Map::new();
    payload.insert("status".to_string(), json!("ok"));
    if query.is_none() {
        // 无参（含接着翻页）时带上上游 initialize 的握手信息与 server instructions。
        if let Some(instructions) = catalog.meta.instructions.clone() {
            payload.insert("instructions".to_string(), json!(instructions));
        }
        payload.insert("serverInfo".to_string(), catalog.meta.server_info.clone());
        payload.insert("_meta".to_string(), catalog.meta.initialize_meta.clone());
    }
    payload.insert("total".to_string(), json!(total));
    payload.insert("offset".to_string(), json!(offset));
    payload.insert("limit".to_string(), json!(tools_input.limit));
    payload.insert("tools".to_string(), Value::Array(rows));
    payload.insert(
        "next_offset".to_string(),
        next_offset.map(Value::from).unwrap_or(Value::Null),
    );
    payload.insert(
        "next_call".to_string(),
        next_offset
            .map(|_| json!({"tool": CAPABILITY_TOOLS, "arguments": next_arguments}))
            .unwrap_or(Value::Null),
    );
    payload.insert(
        "next".to_string(),
        json!(if total == 0 {
            format!(
                "query \"{}\" 没有匹配上游 {} 个工具中的任何一个：换关键词，或不带参数用 {CAPABILITY_TOOLS} 看分页目录，或用 name 取具体工具的完整定义",
                query.unwrap_or_default(),
                tools.len()
            )
        } else {
            CATALOG_NEXT.to_string()
        }),
    );
    deliver_json(CAPABILITY_TOOLS, &Value::Object(payload), temp_dir)
}

/// `zword_tools` 校验并归一化后的输入。
struct ToolsInput {
    name: Option<String>,
    query: Option<String>,
    offset: u64,
    limit: u64,
}

/// 校验 `zword_tools` 的入参（只接受 `name`/`query`/`offset`/`limit`；`name` 不能
/// 与 `query`/`offset`/`limit` 同用；`name`/`query` ≤128 字节；`limit` 1..=20，
/// 默认 10 —— 这几条边界都跟上游 `discover_tools` 一致）。
fn parse_tools_input(fields: &serde_json::Map<String, Value>) -> Result<ToolsInput, String> {
    const ACCEPTED: &str = "name、query、offset、limit";
    if let Some(unknown) = fields
        .keys()
        .find(|key| !matches!(key.as_str(), "name" | "query" | "offset" | "limit"))
    {
        return Err(format!(
            "{CAPABILITY_TOOLS} 不接受未知参数 \"{unknown}\"（只接受 {ACCEPTED}）"
        ));
    }
    let name = text_field(fields, "name")?;
    let query = text_field(fields, "query")?;
    let offset = number_field(fields, "offset")?;
    let limit = number_field(fields, "limit")?;

    if let Some(name) = &name {
        if query.is_some() || offset.is_some() || limit.is_some() {
            return Err(format!(
                "{CAPABILITY_TOOLS} 的 name 不能与 query、offset、limit 同用：按 name 取单个工具的完整定义，或用 query/offset/limit 翻目录"
            ));
        }
        check_tools_text(name, "name")?;
    }
    if let Some(query) = &query {
        check_tools_text(query, "query")?;
    }
    let limit = limit.unwrap_or(DEFAULT_TOOLS_LIMIT);
    if !(1..=MAX_TOOLS_LIMIT).contains(&limit) {
        return Err(format!(
            "{CAPABILITY_TOOLS} 的 limit 必须是 1 到 {MAX_TOOLS_LIMIT}（与上游 discover_tools 一致），收到 {limit}"
        ));
    }
    Ok(ToolsInput {
        name,
        query,
        offset: offset.unwrap_or(0),
        limit,
    })
}

/// `name`/`query` 的字节上限（同上游 `discover_tools`：最多 128 字节）。
fn check_tools_text(value: &str, field: &str) -> Result<(), String> {
    if value.len() > MAX_TOOLS_QUERY_BYTES {
        return Err(format!(
            "{CAPABILITY_TOOLS} 的 {field} 最多 {MAX_TOOLS_QUERY_BYTES} 字节（当前 {} 字节）",
            value.len()
        ));
    }
    Ok(())
}

/// 目录行的检索排序档位：沿用上游 `discover_tools` 的 rank，越大越靠后。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum MatchRank {
    /// 工具名与 query 完全相同。
    ExactName,
    /// query 的词全是工具名按 `_` 分出来的整段。
    NameParts,
    /// 工具名包含所有词。
    NameContains,
    /// 工具名或描述包含所有词。
    NameOrDescription,
}

/// 目录行的检索档位；返回 `None` 表示这条不匹配。
fn catalog_rank(tool: &Value, normalized: &str, words: &[String]) -> Option<MatchRank> {
    let name = tool
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    if words.is_empty() {
        // 目录模式：不检索，保持上游 tools/list 的顺序。
        return Some(MatchRank::NameParts);
    }
    if name == normalized {
        return Some(MatchRank::ExactName);
    }
    if words
        .iter()
        .all(|word| name.split('_').any(|part| part == word))
    {
        return Some(MatchRank::NameParts);
    }
    if words.iter().all(|word| name.contains(word.as_str())) {
        return Some(MatchRank::NameContains);
    }
    let description = tool
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();
    if words
        .iter()
        .all(|word| name.contains(word.as_str()) || description.contains(word.as_str()))
    {
        return Some(MatchRank::NameOrDescription);
    }
    None
}

/// 目录行：`name`/`summary`/`read_only_hint`（同上游 `discover_tools` 的行形状）。
fn catalog_row(tool: &Value) -> Value {
    let summary: String = tool
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(TOOLS_SUMMARY_CHARS)
        .collect();
    let read_only_hint = tool
        .get("annotations")
        .and_then(|annotations| annotations.get("readOnlyHint"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    json!({
        "name": tool.get("name").cloned().unwrap_or(Value::Null),
        "summary": summary,
        "read_only_hint": read_only_hint
    })
}

/// 取一个字符串型参数：缺省或 null 视为没给，别的类型报明确错误。
fn text_field(
    fields: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, String> {
    match fields.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(other) => Err(format!(
            "{CAPABILITY_TOOLS} 的 {key} 必须是字符串，收到 {other}"
        )),
    }
}

/// 取一个非负整数参数：缺省或 null 视为没给，别的类型报明确错误。
fn number_field(fields: &serde_json::Map<String, Value>, key: &str) -> Result<Option<u64>, String> {
    match fields.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("{CAPABILITY_TOOLS} 的 {key} 必须是非负整数，收到 {value}")),
    }
}

/// 把构造出来的 JSON 结果作为能力文本交回（超过 1 MiB 的仍然走宿主 blob 通道）。
fn deliver_json(capability: &str, value: &Value, temp_dir: Option<&Path>) -> ToolOutcome {
    deliver_text(
        capability,
        serde_json::to_string(value).unwrap_or_else(|_| value.to_string()),
        temp_dir,
    )
}

/// 上游因为 store 目录 ACL 校验失败而拒绝时，原样回传它的说明并附一句改
/// `store_dir` 的可操作提示；其它错误一个字都不加。插件不自动搬目录。
///
/// 判定只看**插件自己的说明 + 上游的工具级文本**：bridge 级失败（子进程崩溃、
/// 协议错位）会把引擎 stderr 尾部接在 [`ENGINE_STDERR_MARKER`] 之后，那不是「store
/// 被拒」的证据 —— 引擎对「父目录别的账户也能改、但仍在继续」只在 stderr 写提示，
/// 把这些字节算进关键词表会给崩溃类失败挂上「改 store_dir」的误导提示。
///
/// 关键词表全小写（用 `to_lowercase` 折叠），新增关键词也要写成小写；`access-control`
/// 与 `access list` 取自真机 v0.2.6 的拒绝原文（见 README「真机对齐结论」），其余是
/// 既有/v0.2.6 之前的措辞。
fn with_store_hint(message: String) -> String {
    if message.contains("store_dir") {
        return message;
    }
    let evidence = message
        .split(ENGINE_STDERR_MARKER)
        .next()
        .unwrap_or(&message);
    let lowered = evidence.to_lowercase();
    let acl_related = [
        "access-control",
        "access list",
        "acl",
        "icacls",
        "dacl",
        "access control",
        "私有化",
    ]
    .iter()
    .any(|needle| lowered.contains(needle));
    if !acl_related {
        return message;
    }
    format!("{message}\n{STORE_ACL_HINT}")
}

fn render_response(tool: &str, response: &Value, temp_dir: Option<&Path>) -> ToolOutcome {
    if let Some(error) = response.get("error") {
        let raw = serde_json::to_string(error).unwrap_or_else(|_| error.to_string());
        return ToolOutcome::error(with_store_hint(format!(
            "上游 zword 工具 \"{tool}\" 返回 JSON-RPC 错误：{raw}"
        )));
    }
    let Some(result) = response.get("result") else {
        let raw = serde_json::to_string(response).unwrap_or_default();
        return ToolOutcome::error(format!(
            "zword 引擎对工具 \"{tool}\" 的应答缺少 result：{raw}"
        ));
    };
    let is_error = result.get("isError").and_then(Value::as_bool) == Some(true);
    let text = extract_text(result);
    if is_error {
        let raw = if text.is_empty() {
            serde_json::to_string(result).unwrap_or_default()
        } else {
            text
        };
        return ToolOutcome::error(with_store_hint(format!(
            "上游 zword 工具 \"{tool}\" 返回错误（isError）：{raw}"
        )));
    }
    deliver_text(tool, text, temp_dir)
}

/// 上游 MCP 的文本结果（JSON 文本）原样取出；没有 text 块时退回
/// `structuredContent` 或整个 result 的序列化。
fn extract_text(result: &Value) -> String {
    if let Some(blocks) = result.get("content").and_then(Value::as_array) {
        let texts: Vec<&str> = blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect();
        if !texts.is_empty() {
            return texts.join("\n");
        }
    }
    if let Some(structured) = result
        .get("structuredContent")
        .filter(|value| !value.is_null())
    {
        return serde_json::to_string(structured).unwrap_or_default();
    }
    serde_json::to_string(result).unwrap_or_default()
}

/// 小结果内联为能力文本；超过 1 MiB 走宿主 blob 约定（`$blobPath`），不截断。
fn deliver_text(tool: &str, text: String, temp_dir: Option<&Path>) -> ToolOutcome {
    if text.len() <= MAX_INLINE_BYTES {
        return ToolOutcome::Text(text);
    }
    let bytes = text.len();
    let Some(temp) = temp_dir else {
        return ToolOutcome::error(format!(
            "上游 zword 工具 \"{tool}\" 的结果 {bytes} 字节，超过内联上限 {MAX_INLINE_BYTES} 字节，需要宿主 blob 通道，但 SVCD_TEMP_DIR 未设置"
        ));
    };
    let mut writer = match BlobWriter::create_in(
        temp,
        &format!("zword-{tool}.json"),
        "application/json",
    ) {
        Ok(writer) => writer,
        Err(error) => {
            return ToolOutcome::error(format!(
                    "上游 zword 工具 \"{tool}\" 的结果 {bytes} 字节，超过内联上限 {MAX_INLINE_BYTES} 字节，创建 blob 文件失败：{error}"
                ));
        }
    };
    if let Err(error) = writer.write_all(text.as_bytes()) {
        return ToolOutcome::error(format!(
            "上游 zword 工具 \"{tool}\" 的结果 {bytes} 字节，超过内联上限 {MAX_INLINE_BYTES} 字节，写入 blob 文件失败：{error}"
        ));
    }
    writer.finish()
}
