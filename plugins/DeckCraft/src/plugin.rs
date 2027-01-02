//! 插件本体：包装 `webxui-app-runtime` 的 `Runtime`，加上 DeckCraft 的 MCP 能力面。
//!
//! 模板自带的 `ping` / `state` / `bootstrap` 原样委托给 Runtime；业务持久化仍走
//! `state`（不引入全局状态桥）。能力面分三层：
//!
//! * `tools` —— 动态发现上游 MCP 工具面（`tools/list`）；
//! * `call` —— 通用透传：`{tool, arguments?, timeout_ms?}` → 上游 `tools/call`；
//! * `batch` —— 一次会话里串行转发多步，逐项返回，**非原子**。
//!
//! 三者共用同一套转发、路径解析与重试语义（见 `bridge.rs`），区别只在参数外形。
//! 返回体有两种交法：小的走 JSON 文本，图像内容块与超过内联上限的 JSON 走
//! `$blobPath`（写 `<temp>/incoming/`，见 `blob.rs`）。
//!
//! 与上游同名的薄封装由票 `7` 按无头实测裁定后追加（`WRAPPER_TOOLS`）。

use crate::blob::{png_from_reply, write_blob, MAX_INLINE_RESULT_BYTES};
use crate::bridge::{
    call_payload, is_plugin_answered, is_wrapper, tools_payload, Bridge, CliSearch, BATCH_MAX_ITEMS,
    LOCAL_CAPABILITIES,
};
use crate::config::Settings;
use crate::roots;
use crate::state;
use crate::state::RecentEntry;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use svcd_plugin::multiplex::{RawPlugin, Streams};
use svcd_plugin::CallCancel;
use webxui_app_runtime::{Context, Plugin, Runtime, ToolOutcome};

pub struct DeckCraft {
    runtime: Runtime,
    bridge: Bridge,
    /// 宿主 temp（`$SVCD_TEMP_DIR`）：blob 写到它的 `incoming/` 下。
    temp_dir: Option<PathBuf>,
}

/// 一次上游调用的结果：要么是一份 JSON，要么是一个要交给宿主的 blob 文件。
enum ToolOutput {
    Json(Value),
    Blob {
        path: PathBuf,
        name: String,
        mime_type: String,
    },
}

/// 会让「最近文稿」变动的上游工具。
const RECENT_TOOLS: &[&str] = &["open_presentation", "save_presentation", "new_presentation"];

/// 上游会回 PNG 内容块的工具（解码后走 `$blobPath`）。
const IMAGE_TOOLS: &[&str] = &["render_slide", "screenshot"];

impl DeckCraft {
    /// 生产入口：从宿主上下文读配置（落盘的配置副本）与 data 目录。
    pub fn new(context: &Context) -> Self {
        let settings = context
            .config_json()
            .map_err(|error| format!("读配置失败：{error}"))
            .and_then(|config| Settings::from_config(config.as_ref(), context.data_dir()));
        Self::build(context, settings, CliSearch::from_process())
    }

    /// 测试/嵌入用：配置与查找路径都由调用方给。
    pub fn with_settings(context: &Context, settings: Settings, search: CliSearch) -> Self {
        Self::build(context, Ok(settings), search)
    }

    /// 测试/嵌入用：配置本身可能已经被拒（`Err` 里是可读原因）。
    pub fn with_settings_result(
        context: &Context,
        settings: Result<Settings, String>,
        search: CliSearch,
    ) -> Self {
        Self::build(context, settings, search)
    }

    /// 显式指定宿主 temp（测试里不想改进程环境变量时用）。
    pub fn with_temp_dir(mut self, temp_dir: Option<PathBuf>) -> Self {
        self.temp_dir = temp_dir;
        self
    }

    fn build(context: &Context, settings: Result<Settings, String>, search: CliSearch) -> Self {
        DeckCraft {
            runtime: Runtime::new(context),
            bridge: Bridge::new(settings, search),
            temp_dir: context.temp_dir().map(|path| path.to_path_buf()),
        }
    }

    fn tools_capability(&mut self, cancel: &CallCancel) -> ToolOutcome {
        let cancelled = || cancel.is_cancelled();
        match self.bridge.list_tools(&cancelled) {
            Ok(result) => self.json_outcome("tools", &tools_payload(&result), false),
            Err(error) => ToolOutcome::error(error.message()),
        }
    }

    /// `call`：`{tool, arguments?, timeout_ms?}`。
    fn call_capability(&mut self, arguments: &Value, cancel: &CallCancel) -> ToolOutcome {
        let Some(tool) = arguments
            .get("tool")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            return ToolOutcome::error(
                "call 需要 tool：传上游 MCP 工具名（先用 tools 看清单，例如 new_presentation / add_slide / save_presentation）",
            );
        };
        let tool = tool.to_string();

        let call_arguments = match arguments.get("arguments") {
            None | Some(Value::Null) => Value::Object(Default::default()),
            Some(Value::Object(map)) => Value::Object(map.clone()),
            Some(other) => {
                return ToolOutcome::error(format!(
                    "call 的 arguments 必须是对象（上游工具的参数），实际是：{other}"
                ));
            }
        };

        let timeout_override = match arguments.get("timeout_ms") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_u64() {
                Some(ms) if (1..=300_000).contains(&ms) => Some(ms),
                _ => {
                    return ToolOutcome::error(format!(
                        "call 的 timeout_ms 必须是 1..300000 的整数毫秒，实际是：{value}"
                    ));
                }
            },
        };

        self.forward(&tool, &call_arguments, timeout_override, cancel)
    }

    /// 薄封装：参数直接就是上游工具的参数。
    fn wrapper_capability(
        &mut self,
        name: &str,
        arguments: &Value,
        cancel: &CallCancel,
    ) -> ToolOutcome {
        let arguments = match arguments {
            Value::Null => Value::Object(Default::default()),
            Value::Object(_) => arguments.clone(),
            other => {
                return ToolOutcome::error(format!(
                    "{name} 的参数必须是一个 JSON 对象（就是上游同名工具的参数），实际是：{other}"
                ));
            }
        };
        self.forward(name, &arguments, None, cancel)
    }

    /// `batch`：一次会话里串行转发多步，逐项返回，非原子。
    ///
    /// 上限 256 项（含）；超过就先报错，**不静默截断**。请求本身不合法（缺 `calls`、
    /// 项形状不对、项指向插件侧能力）时在开跑之前就报错，不会跑一半。
    ///
    /// 注意：上游自己也有一个 `batch`，它的语义是「遇到第一个错误就停」，与这里的
    /// `continueOnError` 不同义；两者不可混用——上游那个只经 `call` 调用。
    fn batch_capability(&mut self, arguments: &Value, cancel: &CallCancel) -> ToolOutcome {
        let Some(calls) = arguments.get("calls").and_then(Value::as_array) else {
            return ToolOutcome::error(
                "batch 需要 calls：一个步骤数组，每项形如 {\"tool\": \"add_slide\", \"arguments\": {...}}（上游 MCP 工具名先用 tools 看清单）",
            );
        };
        if calls.is_empty() {
            return ToolOutcome::error(
                "batch 的 calls 是空的：没有可执行的步骤；至少给一项 {\"tool\": ..., \"arguments\": {...}}",
            );
        }
        if calls.len() > BATCH_MAX_ITEMS {
            return ToolOutcome::error(format!(
                "batch 的 calls 最多 {BATCH_MAX_ITEMS} 项，这次给了 {} 项；没有静默截断，也没有执行任何一项。请拆成几次 batch 调用。",
                calls.len()
            ));
        }
        let continue_on_error = match arguments.get("continueOnError") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(flag)) => *flag,
            Some(other) => {
                return ToolOutcome::error(format!(
                    "batch 的 continueOnError 必须是布尔值，实际是：{other}"
                ));
            }
        };

        // 先把每一项的形状看清楚：请求本身不合法就别开始执行。
        let mut steps: Vec<(String, Value)> = Vec::with_capacity(calls.len());
        for (index, item) in calls.iter().enumerate() {
            let Some(object) = item.as_object() else {
                return ToolOutcome::error(format!(
                    "batch 的第 {index} 项必须是对象 {{\"tool\": ..., \"arguments\": {{...}}}}，实际是：{item}"
                ));
            };
            let name = object
                .get("tool")
                .or_else(|| object.get("capability"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let Some(name) = name else {
                return ToolOutcome::error(format!(
                    "batch 的第 {index} 项缺 tool（上游 MCP 工具名，例如 add_slide）；每项形如 {{\"tool\": \"add_slide\", \"arguments\": {{...}}}}"
                ));
            };
            if LOCAL_CAPABILITIES.contains(&name) {
                return ToolOutcome::error(format!(
                    "batch 的第 {index} 项是插件侧能力 `{name}`：batch 只转发上游 MCP 工具（先用 tools 看清单），不能嵌套调用 call / batch / tools 或模板能力。"
                ));
            }
            let step_arguments = match object.get("arguments") {
                None | Some(Value::Null) => Value::Object(Default::default()),
                Some(Value::Object(map)) => Value::Object(map.clone()),
                Some(other) => {
                    return ToolOutcome::error(format!(
                        "batch 的第 {index} 项（{name}）的 arguments 必须是对象，实际是：{other}"
                    ));
                }
            };
            steps.push((name.to_string(), step_arguments));
        }

        let total = steps.len();
        let mut results: Vec<Value> = Vec::with_capacity(total);
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut stopped_at = Value::Null;

        for (index, (name, step_arguments)) in steps.iter().enumerate() {
            match self.dispatch_tool(name, step_arguments, None, cancel) {
                Ok(ToolOutput::Json(payload)) => {
                    succeeded += 1;
                    results.push(json!({
                        "index": index,
                        "tool": name,
                        "ok": true,
                        "result": payload,
                    }));
                }
                Ok(ToolOutput::Blob {
                    path,
                    name: blob_name,
                    mime_type,
                }) => {
                    succeeded += 1;
                    // 批里的 blob 也在 incoming/ 里，把路径按 $blobPath 的形状带上
                    results.push(json!({
                        "index": index,
                        "tool": name,
                        "ok": true,
                        "blob": {
                            "$blobPath": path.display().to_string(),
                            "name": blob_name,
                            "mimeType": mime_type,
                        },
                    }));
                }
                Err(message) => {
                    failed += 1;
                    results.push(json!({
                        "index": index,
                        "tool": name,
                        "ok": false,
                        "error": message,
                    }));
                    if !continue_on_error {
                        stopped_at = json!({ "index": index, "tool": name, "error": message });
                        break;
                    }
                }
            }
        }

        let executed = results.len();
        let payload = json!({
            "ok": failed == 0,
            "atomic": false,
            "note": "本次 batch 非原子：按顺序串行执行（同一个 MCP 会话），已成功的项不回滚——后面失败也不会撤销它们。",
            "continueOnError": continue_on_error,
            "total": total,
            "executed": executed,
            "succeeded": succeeded,
            "failed": failed,
            "stoppedAt": stopped_at,
            "results": results,
        });
        self.json_outcome("batch", &payload, failed > 0)
    }

    /// 转发一次上游调用（`call`、薄封装、`batch` 的每一项都走这里）。
    fn forward(
        &mut self,
        tool: &str,
        arguments: &Value,
        timeout_override: Option<u64>,
        cancel: &CallCancel,
    ) -> ToolOutcome {
        match self.dispatch_tool(tool, arguments, timeout_override, cancel) {
            Ok(ToolOutput::Json(payload)) => self.json_outcome(tool, &payload, false),
            Ok(ToolOutput::Blob {
                path,
                name,
                mime_type,
            }) => ToolOutcome::Blob {
                path,
                name,
                mime_type,
            },
            Err(message) => ToolOutcome::error(message),
        }
    }

    /// 查工具名（未知名字给候选）→ 交给 Bridge 转发 → 图像工具解 PNG 走 blob。
    fn dispatch_tool(
        &mut self,
        tool: &str,
        arguments: &Value,
        timeout_override: Option<u64>,
        cancel: &CallCancel,
    ) -> Result<ToolOutput, String> {
        let cancelled = || cancel.is_cancelled();

        if is_plugin_answered(tool) {
            return Ok(ToolOutput::Json(json!({ "ok": true, "tool": tool })));
        }

        match self.bridge.call_tool(tool, arguments, timeout_override, &cancelled) {
            Ok(reply) => {
                let mut payload = call_payload(tool, &reply);
                if reply.is_error {
                    return Err(payload.to_string());
                }
                if IMAGE_TOOLS.contains(&tool) {
                    return self.image_blob(tool, &reply);
                }
                self.note_presentation(tool, arguments, &mut payload);
                Ok(ToolOutput::Json(payload))
            }
            Err(error) => Err(error.message()),
        }
    }

    /// 文稿被打开 / 保存 / 新建之后，把「最近文稿」记进后端 `state`（`/recent`）。
    ///
    /// 写不进去也**不让主能力失败**：只打日志，并在返回体里带 `stateWarning`。
    fn note_presentation(&mut self, tool: &str, arguments: &Value, payload: &mut Value) {
        if !RECENT_TOOLS.contains(&tool) {
            return;
        }
        let Some(entry) = self.presentation_entry(tool, arguments, payload) else {
            return;
        };
        if let Err(warning) = self.record_recent(&entry) {
            eprintln!("[deckcraft] {warning}");
            if let Some(object) = payload.as_object_mut() {
                object.insert("stateWarning".to_string(), Value::String(warning));
            }
        }
    }

    /// 从参数 / 上游结果里拿出一条可以记的最近文稿。
    ///
    /// 路径取「参数里的 path」优先，没给就看上游回的结果里的 `path`；两者都没有时，
    /// `new_presentation` 记一条 `path` 为空的未命名条目。
    fn presentation_entry(&self, tool: &str, arguments: &Value, payload: &Value) -> Option<RecentEntry> {
        let settings = self.bridge.settings().ok()?;
        let from_arguments = arguments
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|raw| !raw.is_empty());
        let raw = match from_arguments {
            Some(raw) => raw.to_string(),
            None => upstream_result_path(payload).unwrap_or_default(),
        };
        if raw.is_empty() && tool != "new_presentation" {
            return None;
        }
        let path = if raw.is_empty() {
            String::new()
        } else {
            // 与桥把参数发给上游时用的是同一套解析（读类按第一个读根、写类按写根）。
            let access = roots::access_for(tool).unwrap_or(roots::Access::Write);
            roots::absolutize(&settings, access, &raw)
                .to_string_lossy()
                .to_string()
        };
        let root = if path.is_empty() {
            settings.write_root.clone()
        } else {
            roots::root_of(&settings, Path::new(&path))
        };
        Some(RecentEntry::new(
            path,
            now_secs(),
            root.to_string_lossy().to_string(),
        ))
    }

    /// 读一次后端 state → upsert → 写回去；失败时交回一句可读的警告。
    fn record_recent(&mut self, entry: &RecentEntry) -> Result<Vec<RecentEntry>, String> {
        let state_hint = self
            .runtime
            .data_dir()
            .map(|dir| state::state_path(dir).display().to_string())
            .unwrap_or_else(|| "<插件 data>/state/state.json".to_string());

        let current = match Plugin::call(&mut self.runtime, "state", &json!({ "op": "load" })) {
            ToolOutcome::Text(text) => serde_json::from_str::<Value>(&text)
                .map(|value| value["state"].clone())
                .unwrap_or(Value::Null),
            ToolOutcome::Error(message) => {
                return Err(state_warning(&state_hint, &format!("读不出当前 state：{message}")))
            }
            ToolOutcome::Blob { path, .. } => {
                return Err(state_warning(
                    &state_hint,
                    &format!("state load 回了意料之外的 blob：{}", path.display()),
                ))
            }
        };

        let entries = state::upsert_recent(state::recent_from_state(&current), entry.clone());
        let patch = state::recent_patch(&entries);
        match Plugin::call(
            &mut self.runtime,
            "state",
            &json!({ "op": "patch", "patch": patch }),
        ) {
            ToolOutcome::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if value["persisted"] == json!(true) {
                    Ok(entries)
                } else {
                    Err(state_warning(&state_hint, "state 写没落盘（persisted:false）"))
                }
            }
            ToolOutcome::Error(message) => Err(state_warning(&state_hint, &message)),
            ToolOutcome::Blob { path, .. } => Err(state_warning(
                &state_hint,
                &format!("state patch 回了意料之外的 blob：{}", path.display()),
            )),
        }
    }

    /// 图像工具（`render_slide` / `screenshot`）的 PNG：解码后写 `<temp>/incoming/`，
    /// 按 `$blobPath` 交回。
    ///
    /// 若上游把它写进了写根而不是回内容块（`render_slide` 可能同时写文件），这里也
    /// 认：回复里带 `path` 的文本块会被读回来交 blob，写根里的文件保持原样。
    fn image_blob(&self, tool: &str, reply: &crate::session::ToolReply) -> Result<ToolOutput, String> {
        let incoming = crate::temp::incoming_dir(self.temp_dir.as_deref());
        let png = match png_from_reply(tool, &reply.result) {
            Ok(png) => png,
            Err(reason) => {
                return Err(match &incoming {
                    Ok(dir) => format!(
                        "{tool} 的 PNG 内容块解码失败：{reason}（解出来的字节本该写到 {}）",
                        dir.display()
                    ),
                    Err(temp_error) => format!("{tool} 的 PNG 内容块解码失败：{reason}；另外{temp_error}"),
                });
            }
        };

        let outcome = write_blob(
            self.temp_dir.as_deref(),
            &png.name,
            &png.mime_type,
            &png.bytes,
        )
        .map_err(|message| {
            format!(
                "{tool} 的 PNG 已从内容块解码（{} 字节），但{message}",
                png.bytes.len()
            )
        })?;

        match outcome {
            ToolOutcome::Blob {
                path,
                name,
                mime_type,
            } => Ok(ToolOutput::Blob {
                path,
                name,
                mime_type,
            }),
            ToolOutcome::Error(text) => Err(format!(
                "{tool} 的 PNG 已从内容块解码（{} 字节），但写 blob 收尾失败：{text}",
                png.bytes.len()
            )),
            ToolOutcome::Text(text) => Err(format!(
                "{tool} 的 PNG blob 写入返回了意料之外的文本：{text}"
            )),
        }
    }

    /// 把 JSON 返回体交回：小的内联，超过上限的改走 blob（写 `incoming/`）。
    fn json_outcome(&self, tool: &str, payload: &Value, failed: bool) -> ToolOutcome {
        let text = payload.to_string();
        if text.len() > MAX_INLINE_RESULT_BYTES {
            let name = format!("{tool}-result.json");
            return match write_blob(
                self.temp_dir.as_deref(),
                &name,
                "application/json",
                text.as_bytes(),
            ) {
                Ok(outcome) => outcome,
                Err(message) => ToolOutcome::error(format!(
                    "`{tool}` 的结果有 {} 字节，超过一次内联交回的上限（{MAX_INLINE_RESULT_BYTES} 字节；宿主控制帧 1 MiB），本该改成 blob 走 incoming/，但{message}",
                    text.len()
                )),
            };
        }
        if failed {
            ToolOutcome::error(text)
        } else {
            ToolOutcome::text(text)
        }
    }
}

/// 当前时间的秒数（`opened_at`）。
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or(0)
}

/// 上游结果里的 `path`（`save_presentation` / `new_presentation` 会把真正落盘的位置
/// 回在结果里）。
fn upstream_result_path(payload: &Value) -> Option<String> {
    let content = payload.get("content")?.as_array()?;
    for block in content {
        let Some(text) = block.get("text").and_then(Value::as_str) else {
            continue;
        };
        if let Ok(inner) = serde_json::from_str::<Value>(text) {
            if let Some(path) = inner
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
            {
                return Some(path.to_string());
            }
        }
    }
    None
}

/// state 写失败时的警告：讲清是哪个文件、什么原因、主能力仍然成功。
fn state_warning(state_hint: &str, reason: &str) -> String {
    format!(
        "最近文稿没能写进后端 state（{state_hint}）：{reason}。本次调用仍然成功，recent 列表没有更新；检查插件 data 目录是否可写。"
    )
}

/// 能力清单：3 个模板能力 + `tools` / `call` / `batch` + 24 个上游同名薄封装。
/// 必须与 `package/manifest.json` 的 capabilities 逐项一致（有 drift 测试盯着）。
///
/// 上限 32 项（3 模板 + 3 桥 + 26 候选薄封装）；这里的 30 项是 26 候选去掉无头实测
/// 跑不通的 `screenshot` 与 `call_app` 之后的结果。
const CAPABILITIES: &[&str] = &[
    "ping",
    "state",
    "bootstrap",
    "tools",
    "call",
    "batch",
    "list_commands",
    "run_command",
    "new_presentation",
    "open_presentation",
    "save_presentation",
    "export",
    "inspect_document",
    "inspect_slide",
    "list_presentations",
    "render_slide",
    "add_slide",
    "go_to_slide",
    "add_shape",
    "add_text_box",
    "set_text",
    "insert_picture",
    "insert_table",
    "insert_chart",
    "select",
    "pointer",
    "select_tool",
    "key",
    "type_text",
    "agent_folders",
];

impl Plugin for DeckCraft {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        self.call_cancellable(&CallCancel::never(), name, arguments)
    }

    fn call_cancellable(&mut self, cancel: &CallCancel, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "ping" | "state" | "bootstrap" => Plugin::call(&mut self.runtime, name, arguments),
            "tools" => self.tools_capability(cancel),
            "call" => self.call_capability(arguments, cancel),
            "batch" => self.batch_capability(arguments, cancel),
            other if is_wrapper(other) => self.wrapper_capability(other, arguments, cancel),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        Some(self.bridge.describe())
    }
}

/// 协议 3 的 raw 流（stream >= 1）：DeckCraft 不开 `/raw` 订阅，所以收到原始帧就
/// 把那条流干净关掉（宿主会以 1000 关掉对应的 WebSocket），不静默吞掉。
///
/// 这一条实现是「manifest 的 `protocol: 3`」落到实处的一半：另一半是 `main.rs` 用
/// `svcd_plugin::multiplex::serve` 收发二进制帧（`u32 len | u32 stream | payload`）。
/// 协议 3 的插件必须实现 `RawPlugin`，否则线上就没有宿主能解析的帧 —— 宿主按协议 3
/// 发 `svcd.ping`，插件却按行读，永远等不到换行，启动就卡在
/// `start timed out waiting for ready`（票 `9` 的实际故障）。有 `tests/protocol_contract.rs`
/// 盯着这两件事。
impl RawPlugin for DeckCraft {
    fn raw(&mut self, stream: u32, payload: &[u8], out: &Streams) {
        eprintln!(
            "[deckcraft] 收到 {} 字节的 raw 帧（stream {stream}）：本插件不开 /raw 订阅，关闭这条流",
            payload.len()
        );
        if let Err(error) = out.close(stream) {
            eprintln!("[deckcraft] 关闭 raw stream {stream} 失败：{error}");
        }
    }
}
