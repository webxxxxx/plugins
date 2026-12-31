//! 插件本体：包装 `webxui-app-runtime` 的 `Runtime`，加上 GridCraft 的 MCP 能力面。
//!
//! 模板自带的 `ping` / `state` / `bootstrap` 原样委托给 Runtime；业务持久化仍走
//! `state`（不引入全局状态桥）。能力面分四层：
//!
//! * `tools` —— 动态发现上游 MCP 工具面（`tools/list`）；
//! * `call` —— 通用透传：`{tool, arguments?, timeout_ms?}` → 上游 `tools/call`；
//! * 23 个与上游同名的薄封装 —— 参数直接是那个工具的参数，不用再套一层；
//! * `batch` —— 一次会话里串行转发多步，逐项返回，**非原子**。
//!
//! 四者共用同一套转发、文件边界与重试语义（见 `bridge.rs`），区别只在参数外形。

use crate::bridge::{
    call_payload, folders_payload, is_plugin_answered, is_wrapper, oversized_result_message,
    tools_payload, Bridge, CliSearch, BATCH_MAX_ITEMS, LOCAL_CAPABILITIES, MAX_RESULT_TEXT_BYTES,
};
use crate::config::Settings;
use serde_json::{json, Value};
use svcd_plugin::CallCancel;
use webxui_app_runtime::{Context, Plugin, Runtime, ToolOutcome};

pub struct GridCraft {
    runtime: Runtime,
    bridge: Bridge,
}

impl GridCraft {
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

    fn build(context: &Context, settings: Result<Settings, String>, search: CliSearch) -> Self {
        GridCraft {
            runtime: Runtime::new(context),
            bridge: Bridge::new(settings, search),
        }
    }

    fn tools_capability(&mut self, cancel: &CallCancel) -> ToolOutcome {
        let cancelled = || cancel.is_cancelled();
        match self.bridge.list_tools(&cancelled) {
            Ok(result) => json_outcome("tools", &tools_payload(&result), false),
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
                "call 需要 tool：传上游 MCP 工具名（先用 tools 看清单，例如 read_range / set_cell / save_workbook）",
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
    fn batch_capability(&mut self, arguments: &Value, cancel: &CallCancel) -> ToolOutcome {
        let Some(calls) = arguments.get("calls").and_then(Value::as_array) else {
            return ToolOutcome::error(
                "batch 需要 calls：一个步骤数组，每项形如 {\"tool\": \"set_cell\", \"arguments\": {...}}（上游 MCP 工具名先用 tools 看清单）",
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
                    "batch 的第 {index} 项缺 tool（上游 MCP 工具名，例如 set_cell）；每项形如 {{\"tool\": \"set_cell\", \"arguments\": {{...}}}}"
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
                Ok(payload) => {
                    succeeded += 1;
                    results.push(json!({
                        "index": index,
                        "tool": name,
                        "ok": true,
                        "result": payload,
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
        json_outcome("batch", &payload, failed > 0)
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
            Ok(payload) => json_outcome(tool, &payload, false),
            Err(message) => ToolOutcome::error(message),
        }
    }

    /// 查工具名（未知名字给候选）→ 交给 Bridge 转发。
    fn dispatch_tool(
        &mut self,
        tool: &str,
        arguments: &Value,
        timeout_override: Option<u64>,
        cancel: &CallCancel,
    ) -> Result<Value, String> {
        let cancelled = || cancel.is_cancelled();

        if is_plugin_answered(tool) {
            return self.bridge.settings().map(|settings| folders_payload(&settings)).map_err(|error| error.message());
        }

        // 未知工具名不发给上游：回显名字 + 近似候选 + 可用工具清单
        if !is_wrapper(tool) {
            match self.bridge.knows_tool(tool, &cancelled) {
                Ok(true) => {}
                Ok(false) => {
                    let error = self.bridge.unknown_tool(tool, &cancelled);
                    return Err(error.message());
                }
                Err(error) => return Err(error.message()),
            }
        }

        match self.bridge.call_tool(tool, arguments, timeout_override, &cancelled) {
            Ok(reply) => {
                let payload = call_payload(tool, &reply);
                if reply.is_error {
                    Err(payload.to_string())
                } else {
                    Ok(payload)
                }
            }
            Err(error) => Err(error.message()),
        }
    }
}

/// 把 JSON 返回体交回：超出宿主控制帧上限就换成可读错误（不把大结果原样倒出去，
/// 也不让宿主拿一个超限帧糊一脸）。
fn json_outcome(tool: &str, payload: &Value, failed: bool) -> ToolOutcome {
    let text = payload.to_string();
    if text.len() > MAX_RESULT_TEXT_BYTES {
        return ToolOutcome::error(oversized_result_message(tool, text.len()));
    }
    if failed {
        ToolOutcome::error(text)
    } else {
        ToolOutcome::text(text)
    }
}

/// 能力清单：3 个模板能力 + `tools` / `call` / `batch` + 23 个同名薄封装。
/// 必须与 `package/manifest.json` 的 capabilities 逐项一致（有 drift 测试盯着）。
const CAPABILITIES: &[&str] = &[
    "ping",
    "state",
    "bootstrap",
    "tools",
    "call",
    "batch",
    // 23 个上游同名薄封装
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

impl Plugin for GridCraft {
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
