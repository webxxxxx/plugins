use crate::error::ModelError;
use crate::message::{FinishReason, Message, Usage};

/// 规范化后的模型事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelEvent {
    /// 模型流开始。
    Started,
    /// 文本增量。
    TextDelta(String),
    /// 推理内容增量。
    ReasoningDelta(String),
    /// tool-call 开始。
    ToolCallStarted {
        index: usize,
        id: String,
        name: String,
    },
    /// tool-call 参数分片。
    ToolCallDelta { index: usize, delta: String },
    /// tool-call 组装完成。
    ToolCallFinished {
        index: usize,
        id: String,
        name: String,
        arguments: String,
    },
    /// 模型报告 usage。
    Usage(Usage),
    /// 模型回合完成，携带完整 assistant 消息与 usage（若有）。
    Done {
        finish_reason: FinishReason,
        message: Message,
        usage: Option<Usage>,
    },
    /// 模型拒绝响应。
    Refusal(String),
    /// 模型流中的错误。
    Error(ModelError),
}
