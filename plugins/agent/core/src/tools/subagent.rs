use std::path::PathBuf;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::core::SessionAccess;
use crate::error::CoreError;
use crate::event::{AgentEvent, ModelEvent};
use crate::spill::spill_preview;
use crate::subagent::SubagentSpec;
use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};

/// 父会话内联子代理最终输出的最大字符数；超出时写入 spill 文件。
const SUBAGENT_OUTPUT_MAX_CHARS: usize = 8_000;

/// 模型可见的 `subagent` 工具：启动只读或独立写子代理，并把有界结果与统计回传。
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
    #[serde(default)]
    name: Option<String>,
}

#[async_trait]
impl Tool for SubagentTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "subagent",
            "启动一个拥有独立上下文窗口的子代理。read 子代理默认共享父会话 workspace；write 子代理必须提供独立 worktree/workspace，并取得自己的 workspace 写租约。子代理继承父会话的审批策略（模式/自动审批/已记住工具），写与执行权限由父会话策略决定。调用时请用 name 提供简短清晰的任务名（如“Standards 审查 #965-#966”），用于子会话与后台任务列表显示。返回有界最终输出、session_id、workspace、usage、状态统计与 spill 路径；完整工具事件只保留在子会话中，不重复回传父上下文。",
            json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "maxLength": 80,
                        "description": "可选的简短任务名（如“Standards 审查 #965-#966”），用作子会话与后台任务标题；省略时从 prompt 生成短标题"
                    },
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

    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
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
        let name = args
            .name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(name) = &name {
            if name.chars().count() > 80 {
                return Err(ToolError::InvalidArguments(
                    "name 不能超过 80 个字符".to_string(),
                ));
            }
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
                    name,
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
        let terminal_error = result.events.iter().rev().find_map(|event| match event {
            AgentEvent::Error { error, .. } => Some(error.to_string()),
            AgentEvent::Model(ModelEvent::Error(error)) => {
                Some(CoreError::Model(error.clone()).to_string())
            }
            AgentEvent::Cancelled { .. } => Some(CoreError::Cancelled.to_string()),
            _ => None,
        });
        if let Some(error) = terminal_error {
            return Err(ToolError::Failed(format!(
                "子代理执行失败（会话 {}）：{error}",
                result.session_id
            )));
        }
        let stats = json!({
            "events": result.events.len(),
            "tool_calls": result
                .events
                .iter()
                .filter(|event| matches!(event, AgentEvent::ToolCallCompleted { .. }))
                .count(),
            "tool_failures": result
                .events
                .iter()
                .filter(|event| matches!(
                    event,
                    AgentEvent::ToolCallCompleted { success: false, .. }
                ))
                .count(),
            "compactions": result
                .events
                .iter()
                .filter(|event| matches!(event, AgentEvent::Compaction { .. }))
                .count(),
            "errors": result
                .events
                .iter()
                .filter(|event| matches!(
                    event,
                    AgentEvent::Error { .. } | AgentEvent::Model(ModelEvent::Error(_))
                ))
                .count(),
            "steered": result
                .events
                .iter()
                .filter(|event| matches!(event, AgentEvent::Steered { .. }))
                .count(),
            "subagents_started": result
                .events
                .iter()
                .filter(|event| matches!(event, AgentEvent::SubagentStarted { .. }))
                .count(),
            "turn_finished": result
                .events
                .iter()
                .any(|event| matches!(event, AgentEvent::TurnFinished { .. })),
        });
        let output_chars = result.output.chars().count();
        let mut output = result.output;
        let mut output_truncated = false;
        let mut output_spill_path: Option<String> = None;
        if output_chars > SUBAGENT_OUTPUT_MAX_CHARS {
            output_truncated = true;
            if let Some(spill) = &context.spill {
                match spill
                    .write_text(&format!("subagent-{}", result.session_id), &output)
                    .await
                {
                    Ok(file) => {
                        output_spill_path = Some(file.path.display().to_string());
                        output = spill_preview(
                            &output,
                            &file.path,
                            context.spill_preview_head_chars,
                            context.spill_preview_tail_chars,
                            file.truncated,
                        );
                    }
                    Err(_) => {
                        output = format!(
                            "{}…\n\n[子代理最终输出已截断：原文 {output_chars} 字符；spill 写入失败，未保存全文]",
                            output.chars().take(SUBAGENT_OUTPUT_MAX_CHARS).collect::<String>()
                        );
                    }
                }
            } else {
                output = format!(
                    "{}…\n\n[子代理最终输出已截断：原文 {output_chars} 字符；当前未配置 spill 存储，未保存全文]",
                    output.chars().take(SUBAGENT_OUTPUT_MAX_CHARS).collect::<String>()
                );
            }
        }
        let payload = json!({
            "session_id": result.session_id.to_string(),
            "workspace": result.workspace.display().to_string(),
            "access": access,
            "status": "completed",
            "output": output,
            "output_truncated": output_truncated,
            "output_spill_path": output_spill_path,
            "usage": {
                "input_tokens": result.usage.input_tokens,
                "output_tokens": result.usage.output_tokens,
                "total_tokens": result.usage.total_tokens,
            },
            "stats": stats,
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
