use thiserror::Error;

/// 模型提供方或模型响应相关错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModelError {
    /// provider 返回了错误。
    #[error("模型提供方错误：{0}")]
    Provider(String),
    /// provider 明确返回上下文窗口超限（已由适配层归一化）。
    #[error("模型上下文窗口超限：{0}")]
    ContextWindowExceeded(String),
    /// provider 的响应或事件流不符合协议。
    #[error("模型提供方协议错误：{0}")]
    Protocol(String),
    /// 连接、读取或超时等传输层错误。
    #[error("模型提供方传输错误：{0}")]
    Transport(String),
    /// 请求在建立响应之前被取消。
    #[error("模型请求已取消")]
    Cancelled,
}

impl ModelError {
    /// 是否为提供方明确的上下文窗口超限错误，可在压缩后重试。
    ///
    /// 提供方适配层把 HTTP/SSE 错误归一化为 [`ModelError::ContextWindowExceeded`]；
    /// 会话层只按错误类型判断，不做字符串猜测。
    pub fn is_context_window_exceeded(&self) -> bool {
        matches!(self, Self::ContextWindowExceeded(_))
    }
}

/// 判断提供方错误文本是否描述上下文窗口超限；调用方只在确认 4xx/错误事件时使用。
pub(crate) fn context_window_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("maximum context length")
        || lower.contains("context length")
        || lower.contains("context limit")
        || lower.contains("context_length_exceeded")
        || lower.contains("context window")
        || lower.contains("too many tokens")
        || lower.contains("prompt is too long")
        || lower.contains("input length")
}
