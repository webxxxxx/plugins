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
            "一次模型调用执行多个子工具调用并合并结果：子调用逐个按当前会话权限/审批/并发规则执行，只读子调用可并行、读写/exec 串行；最多 10 个，禁止嵌套 batch；单个子调用失败不影响其它子调用（取消仍中止整批）；每个子结果约 16 KiB、总输出约 64 KiB 截断。",
            json!({
                "type": "object",
                "properties": {
                    "calls": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 10,
                        "description": "按顺序执行的子调用；arguments 缺省为 {}",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": {"type": "string", "description": "要调用的工具名（不能是 batch）"},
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
