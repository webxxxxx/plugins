//! 插件本体：包装 `webxui-app-runtime` 的 `Runtime`，加上 GridCraft 的 MCP 能力面。
//!
//! 模板自带的 `ping` / `state` / `bootstrap` 原样委托给 Runtime；业务持久化仍走
//! `state`（不引入全局状态桥）。本票新增两个能力：
//!
//! * `tools` —— 动态发现上游 MCP 工具面（`tools/list`）；
//! * `call` —— 通用透传：`{tool, arguments?, timeout_ms?}` → 上游 `tools/call`。

use crate::bridge::{call_payload, tools_payload, Bridge, CliSearch};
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

    fn call_capability(&mut self, arguments: &Value, cancel: &CallCancel) -> ToolOutcome {
        let Some(tool) = arguments.get("tool").and_then(Value::as_str).filter(|name| !name.trim().is_empty())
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

        let cancelled = || cancel.is_cancelled();
        match self
            .bridge
            .call_tool(&tool, &call_arguments, timeout_override, &cancelled)
        {
            Ok(reply) => {
                let payload = call_payload(&tool, &reply);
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

impl Plugin for GridCraft {
    const CAPABILITIES: &'static [&'static str] = &["ping", "state", "bootstrap", "tools", "call"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        self.call_cancellable(&CallCancel::never(), name, arguments)
    }

    fn call_cancellable(
        &mut self,
        cancel: &CallCancel,
        name: &str,
        arguments: &Value,
    ) -> ToolOutcome {
        match name {
            "ping" | "state" | "bootstrap" => Plugin::call(&mut self.runtime, name, arguments),
            "tools" => self.tools_capability(cancel),
            "call" => self.call_capability(arguments, cancel),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        Some(self.bridge.describe())
    }
}
