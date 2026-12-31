//! 插件本体：包装 `webxui-app-runtime` 的 `Runtime`，加上 GridCraft 的 MCP 能力面。
//!
//! 模板自带的 `ping` / `state` / `bootstrap` 原样委托给 Runtime；业务持久化仍走
//! `state`（不引入全局状态桥）。能力面分三层：
//!
//! * `tools` —— 动态发现上游 MCP 工具面（`tools/list`）；
//! * `call` —— 通用透传：`{tool, arguments?, timeout_ms?}` → 上游 `tools/call`；
//! * 23 个与上游同名的薄封装 —— 参数直接是那个工具的参数，不用再套一层。
//!
//! 薄封装与 `call` 共用同一套转发、文件边界与重试语义（见 `bridge.rs`），
//! 区别只在参数外形。`agent_folders` 上游 v0.20.0 还没实现，由插件自己回答。

use crate::bridge::{
    call_payload, folders_payload, is_plugin_answered, is_wrapper, tools_payload, Bridge,
    BridgeError, CliSearch,
};
use crate::config::Settings;
use serde_json::Value;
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

    fn build(context: &Context, settings: Result<Settings, String>, search: CliSearch) -> Self {
        GridCraft {
            runtime: Runtime::new(context),
            bridge: Bridge::new(settings, search),
        }
    }

    fn tools_capability(&mut self, cancel: &CallCancel) -> ToolOutcome {
        let cancelled = || cancel.is_cancelled();
        match self.bridge.list_tools(&cancelled) {
            Ok(result) => ToolOutcome::text(tools_payload(&result).to_string()),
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
    fn wrapper_capability(&mut self, name: &str, arguments: &Value, cancel: &CallCancel) -> ToolOutcome {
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

    /// 转发一次上游调用：先查工具名（未知名字给候选），再交给 Bridge。
    fn forward(
        &mut self,
        tool: &str,
        arguments: &Value,
        timeout_override: Option<u64>,
        cancel: &CallCancel,
    ) -> ToolOutcome {
        let cancelled = || cancel.is_cancelled();

        if is_plugin_answered(tool) {
            return match self.bridge.settings() {
                Ok(settings) => ToolOutcome::text(folders_payload(&settings).to_string()),
                Err(error) => ToolOutcome::error(error.message()),
            };
        }

        // 未知工具名不发给上游：回显名字 + 近似候选 + 可用工具清单
        if !is_wrapper(tool) {
            match self.bridge.knows_tool(tool, &cancelled) {
                Ok(true) => {}
                Ok(false) => {
                    let error = self.bridge.unknown_tool(tool, &cancelled);
                    return ToolOutcome::error(error.message());
                }
                Err(error @ BridgeError::Unavailable(_)) => {
                    return ToolOutcome::error(error.message());
                }
                Err(error) => return ToolOutcome::error(error.message()),
            }
        }

        match self
            .bridge
            .call_tool(tool, arguments, timeout_override, &cancelled)
        {
            Ok(reply) => {
                let payload = call_payload(tool, &reply);
                if reply.is_error {
                    ToolOutcome::error(payload.to_string())
                } else {
                    ToolOutcome::text(payload.to_string())
                }
            }
            Err(error) => ToolOutcome::error(error.message()),
        }
    }
}

/// 能力清单：3 个模板能力 + `tools` / `call` + 23 个同名薄封装。
/// 必须与 `package/manifest.json` 的 capabilities 逐项一致（有 drift 测试盯着）。
const CAPABILITIES: &[&str] = &[
    "ping",
    "state",
    "bootstrap",
    "tools",
    "call",
    // 23 个上游同名薄封装，顺序与 `WRAPPER_TOOLS` 一致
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
            other if is_wrapper(other) => self.wrapper_capability(other, arguments, cancel),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        Some(self.bridge.describe())
    }
}

