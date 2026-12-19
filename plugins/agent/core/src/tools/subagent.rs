use std::path::PathBuf;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::core::SessionAccess;
use crate::error::CoreError;
use crate::event::AgentEvent;
use crate::subagent::SubagentSpec;
use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};

/// 模型可见的 `subagent` 工具：启动只读或独立写子代理，并把结果与事件回传。
pub struct SubagentTool;

impl SubagentTool {
    /// 创建子代理工具。
    pub fn new() -> Self {
        Self
    }
}

impl Default for SubagentTool {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubagentArguments {
    prompt: String,
    access: String,
    #[serde(default)]
    workspace: Option<String>,
}

#[async_trait]
impl Tool for SubagentTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "subagent",
            "启动一个拥有独立上下文窗口的子代理。read 子代理默认共享父会话 workspace，但会话为只读（可读文件与使用网络工具，不能写文件或执行命令）；write 子代理必须提供独立 worktree/workspace，并取得自己的 workspace 写租约。子代理继承父会话的审批策略。返回子代理输出、usage 与规范化事件摘要。",
            json!({
                "type": "object",
                "properties": {
                    "prompt": {
                        "type": "string",
                        "minLength": 1,
                        "description": "交给子代理的完整任务说明"
                    },
                    "access": {
                        "type": "string",
                        "enum": ["read", "write"],
                        "description": "read 共享父 workspace；write 需要独立 workspace/worktree 并取得写租约"
                    },
                    "workspace": {
                        "type": "string",
                        "description": "可选；write 子代理必填。独立 worktree/workspace 路径，相对路径从父 workspace 解析"
                    }
                },
                "required": ["prompt", "access"],
                "additionalProperties": false
            }),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::Write
    }

    fn permission_for(&self, arguments: &Value) -> ToolPermission {
        if arguments.get("access").and_then(Value::as_str) == Some("read") {
            ToolPermission::ReadOnly
        } else {
            ToolPermission::Write
        }
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let args: SubagentArguments = serde_json::from_value(arguments)
            .map_err(|error| ToolError::InvalidArguments(error.to_string()))?;
        if args.prompt.trim().is_empty() {
            return Err(ToolError::InvalidArguments("prompt 不能为空".to_string()));
        }
        let access = match args.access.as_str() {
            "read" => SessionAccess::ReadOnly,
            "write" => SessionAccess::ReadWrite,
            _ => {
                return Err(ToolError::InvalidArguments(
                    "access 必须是 read 或 write".to_string(),
                ))
            }
        };
        let workspace = match args.workspace {
            Some(raw) => {
                let raw = raw.trim();
                if raw.is_empty() {
                    return Err(ToolError::InvalidArguments(
                        "workspace 不能为空".to_string(),
                    ));
                }
                let path = PathBuf::from(raw);
                Some(if path.is_absolute() {
                    path
                } else {
                    context.workspace.join(path)
                })
            }
            None => None,
        };
        if access == SessionAccess::ReadWrite && workspace.is_none() {
            return Err(ToolError::InvalidArguments(
                "write 子代理必须提供独立 workspace/worktree".to_string(),
            ));
        }
        let Some(spawner) = context.subagent_spawner.as_ref() else {
            return Err(ToolError::Failed("当前上下文未配置子代理能力".to_string()));
        };
        let prompt = args.prompt.clone();
        let handle = spawner
            .spawn(SubagentSpec {
                prompt: args.prompt,
                access,
                workspace,
            })
            .await
            .map_err(map_core_error)?;
        if let Some(event_tx) = &context.event_tx {
            let _ = event_tx
                .send(AgentEvent::SubagentStarted {
                    session_id: handle.session_id(),
                    prompt,
                })
                .await;
        }
        let result = tokio::select! {
            _ = context.cancel.cancelled() => return Err(ToolError::Cancelled),
            result = handle.wait() => result.map_err(map_core_error)?,
        };
        let access = match result.access {
            SessionAccess::ReadOnly => "read",
            SessionAccess::ReadWrite => "write",
        };
        let events: Vec<String> = result
            .events
            .iter()
            .map(|event| format!("{event:?}"))
            .collect();
        let payload = json!({
            "session_id": result.session_id.to_string(),
            "workspace": result.workspace.display().to_string(),
            "access": access,
            "output": result.output,
            "usage": {
                "input_tokens": result.usage.input_tokens,
                "output_tokens": result.usage.output_tokens,
                "total_tokens": result.usage.total_tokens,
            },
            "events": events,
        });
        serde_json::to_string_pretty(&payload)
            .map(ToolOutput::success)
            .map_err(|error| ToolError::Failed(format!("编码子代理结果失败：{error}")))
    }
}

fn map_core_error(error: CoreError) -> ToolError {
    match error {
        CoreError::Cancelled => ToolError::Cancelled,
        CoreError::SubagentWorkspaceRequired => {
            ToolError::InvalidArguments("write 子代理必须提供独立 workspace/worktree".to_string())
        }
        other => ToolError::Failed(format!("子代理失败：{other}")),
    }
}
