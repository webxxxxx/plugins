use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};

/// 会话级轻量笔记工具：把长任务进度、决策与未完成事项保存在会话上下文存储中，
/// 压缩后模型仍可按路径或工具读取。
pub struct SessionNoteTool;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteArgs {
    action: String,
    #[serde(default)]
    content: Option<String>,
}

fn note_path(context: &ToolContext) -> Result<&std::path::Path, ToolError> {
    context
        .notes_path
        .as_deref()
        .ok_or_else(|| ToolError::Failed("当前会话未配置上下文存储，无法使用会话笔记".to_string()))
}

fn validate_content(
    context: &ToolContext,
    existing: &str,
    content: &str,
    append: bool,
) -> Result<String, ToolError> {
    let mut next = existing.to_string();
    if append && !next.is_empty() && !next.ends_with('\n') && !content.is_empty() {
        next.push('\n');
    }
    if append {
        next.push_str(content);
    } else {
        next = content.to_string();
    }
    if next.chars().count() > context.notes_max_chars {
        return Err(ToolError::Failed(format!(
            "会话笔记超过上限 {} 字符（本次结果 {} 字符）",
            context.notes_max_chars,
            next.chars().count()
        )));
    }
    Ok(next)
}

#[async_trait]
impl Tool for SessionNoteTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "session_note",
            "读写当前会话的轻量笔记（read / append / replace）。适合记录长任务进度、关键决策、未完成事项；笔记保存在会话上下文存储中，上下文压缩后路径仍保留，也可用 read_file 只读访问。",
            json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["read", "append", "replace"],
                        "description": "read 读取；append 追加；replace 整篇替换"
                    },
                    "content": {
                        "type": "string",
                        "description": "append/replace 时的笔记正文"
                    }
                },
                "required": ["action"],
                "additionalProperties": false
            }),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::ReadOnly
    }

    fn permission_for(&self, arguments: &Value) -> ToolPermission {
        if arguments.get("action").and_then(Value::as_str) == Some("read") {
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
        let args: NoteArgs = serde_json::from_value(arguments)
            .map_err(|error| ToolError::InvalidArguments(error.to_string()))?;
        let path = note_path(context)?;
        match args.action.as_str() {
            "read" => {
                let content = match tokio::fs::read_to_string(path).await {
                    Ok(content) => content,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(error) => {
                        return Err(ToolError::Failed(format!("读取会话笔记失败：{error}")))
                    }
                };
                if content.trim().is_empty() {
                    Ok(ToolOutput::success("（会话笔记为空）"))
                } else {
                    Ok(ToolOutput::success(content))
                }
            }
            "append" | "replace" => {
                if context.read_only {
                    return Err(ToolError::Failed(
                        "只读会话不允许修改会话笔记".to_string(),
                    ));
                }
                let Some(content) = args.content.as_deref() else {
                    return Err(ToolError::InvalidArguments(
                        "append/replace 需要 content".to_string(),
                    ));
                };
                let existing = match tokio::fs::read_to_string(path).await {
                    Ok(content) => content,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(error) => {
                        return Err(ToolError::Failed(format!("读取会话笔记失败：{error}")))
                    }
                };
                let next = validate_content(
                    context,
                    &existing,
                    content,
                    args.action == "append",
                )?;
                if let Some(parent) = path.parent() {
                    tokio::fs::create_dir_all(parent).await.map_err(|error| {
                        ToolError::Failed(format!("创建会话笔记目录失败：{error}"))
                    })?;
                }
                tokio::fs::write(path, next.as_bytes())
                    .await
                    .map_err(|error| ToolError::Failed(format!("写入会话笔记失败：{error}")))?;
                Ok(ToolOutput::success(format!(
                    "会话笔记已{}：{} 字符，路径 {}",
                    if args.action == "append" { "追加" } else { "替换" },
                    next.chars().count(),
                    path.display()
                )))
            }
            other => Err(ToolError::InvalidArguments(format!(
                "action 必须是 read、append 或 replace，收到：{other}"
            ))),
        }
    }
}
