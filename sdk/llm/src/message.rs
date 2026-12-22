use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tool::ToolCall;

/// 用户消息中的图片内容（data URL，供 OpenAI-compatible image_url 使用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageInput {
    pub mime: String,
    pub data_url: String,
}

impl ImageInput {
    /// 创建图片内容。
    pub fn new(mime: impl Into<String>, data_url: impl Into<String>) -> Self {
        Self {
            mime: mime.into(),
            data_url: data_url.into(),
        }
    }
}

/// 会话消息角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

/// 会话中的一条消息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// thinking 模式返回的推理内容；`None` 表示未提供，`Some("")` 需原样回传。
    pub reasoning: Option<String>,
    /// Anthropic thinking block 的 signature；需与 reasoning 一起原样回传。
    pub reasoning_signature: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    pub images: Vec<ImageInput>,
    /// 延迟加载工具引用：tool result 或 system tool_addition 中加载的工具名。
    pub tool_references: Vec<String>,
    /// 持久化到用户消息的受控结构化元数据（如 interaction_responses）；模型请求不读它。
    pub metadata: Option<Value>,
}

impl Message {
    /// 创建一条消息。
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            reasoning: None,
            reasoning_signature: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            images: Vec::new(),
            tool_references: Vec::new(),
            metadata: None,
        }
    }

    /// 创建 system 消息。
    pub fn system(content: impl Into<String>) -> Self {
        Self::new(Role::System, content)
    }

    /// 创建 user 消息。
    pub fn user(content: impl Into<String>) -> Self {
        Self::new(Role::User, content)
    }

    /// 创建 assistant 消息。
    pub fn assistant(content: impl Into<String>) -> Self {
        Self::new(Role::Assistant, content)
    }

    /// 创建带工具调用的 assistant 消息。
    pub fn assistant_tool_calls(tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: Role::Assistant,
            content: String::new(),
            reasoning: None,
            reasoning_signature: None,
            tool_calls,
            tool_call_id: None,
            images: Vec::new(),
            tool_references: Vec::new(),
            metadata: None,
        }
    }

    /// 创建带图片内容的 user 消息。
    pub fn user_with_images(content: impl Into<String>, images: Vec<ImageInput>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
            reasoning: None,
            reasoning_signature: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            images,
            tool_references: Vec::new(),
            metadata: None,
        }
    }

    /// 创建 tool 结果消息。
    pub fn tool(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: Role::Tool,
            content: content.into(),
            reasoning: None,
            reasoning_signature: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
            images: Vec::new(),
            tool_references: Vec::new(),
            metadata: None,
        }
    }
}

/// 模型用量。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    /// 提供方报告的 prompt cache 命中 token 数（DeepSeek / OpenAI 等兼容字段）。
    #[serde(default)]
    pub cache_hit_tokens: u64,
    /// 提供方报告的 prompt cache 未命中 token 数；未提供时按 input - hit 推导。
    #[serde(default)]
    pub cache_miss_tokens: u64,
}

impl Usage {
    /// 按输入、输出 token 数创建用量并计算总量。
    pub fn new(input_tokens: u64, output_tokens: u64) -> Self {
        Self {
            input_tokens,
            output_tokens,
            total_tokens: input_tokens.saturating_add(output_tokens),
            cache_hit_tokens: 0,
            cache_miss_tokens: 0,
        }
    }

    /// 附加提供方报告的 prompt cache 命中/未命中 token 数。
    pub fn with_cache(mut self, cache_hit_tokens: u64, cache_miss_tokens: u64) -> Self {
        self.cache_hit_tokens = cache_hit_tokens;
        self.cache_miss_tokens = cache_miss_tokens;
        self
    }

    /// prompt cache 命中率（0..=1）；没有缓存计量时返回 None。
    pub fn cache_hit_ratio(&self) -> Option<f64> {
        let total = self.cache_hit_tokens.saturating_add(self.cache_miss_tokens);
        if total == 0 {
            None
        } else {
            Some(self.cache_hit_tokens as f64 / total as f64)
        }
    }
}

impl std::ops::Add for Usage {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            input_tokens: self.input_tokens.saturating_add(other.input_tokens),
            output_tokens: self.output_tokens.saturating_add(other.output_tokens),
            total_tokens: self.total_tokens.saturating_add(other.total_tokens),
            cache_hit_tokens: self.cache_hit_tokens.saturating_add(other.cache_hit_tokens),
            cache_miss_tokens: self
                .cache_miss_tokens
                .saturating_add(other.cache_miss_tokens),
        }
    }
}

/// 模型回合的结束原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinishReason {
    Stop,
    Length,
    ToolCalls,
    ContentFilter,
    Other(String),
}
