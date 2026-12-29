//! 批量工具占位：模型可见的 `batch` spec；实际展开执行在会话层
//! `SessionInner::run_batch_tool_call`，以便子调用逐个走现有权限、审批与并发规则。

use async_trait::async_trait;
use serde_json::json;

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolSpec};

pub struct BatchTool;

#[async_trait]
impl Tool for BatchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "batch",
            "一次调用执行多个子工具并合并结果；最多 10 个，禁止嵌套 batch。子调用逐个遵循当前权限/审批/并发规则，单个失败不影响其它（取消中止整批）；结果超限时写入会话 spill 并标记 truncated/spill_path。",
            json!({
                "type": "object",
                "properties": {
                    "calls": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 10,
                        "description": "按顺序执行的子调用；arguments 缺省 {}",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": {"type": "string", "description": "工具名（不能是 batch）"},
                                "arguments": {"description": "工具参数（JSON 对象/值），缺省 {}"}
                            },
                            "required": ["name"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["calls"],
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolOutput, ToolError> {
        Err(ToolError::Failed(
            "batch 由会话层展开执行，不应直接调用 execute".to_string(),
        ))
    }
}
