use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::message::{ImageInput, Role};
use crate::store::StoredContent;
use crate::tool::ToolCall;

/// 消息的持久化形态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredMessage {
    pub role: Role,
    pub content: StoredContent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub reasoning_signature: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub images: Vec<ImageInput>,
    #[serde(default)] pub tool_references: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

