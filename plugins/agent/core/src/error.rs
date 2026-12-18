use thiserror::Error;

/// 模型提供方或模型响应相关错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModelError {
    /// provider 返回了错误。
    #[error("模型提供方错误：{0}")]
    Provider(String),
    /// provider 的响应或事件流不符合协议。
    #[error("模型提供方协议错误：{0}")]
    Protocol(String),
}

/// `agent-core` 公共 API 返回的错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CoreError {
    /// 模型提供方错误。
    #[error(transparent)]
    Model(#[from] ModelError),
}
