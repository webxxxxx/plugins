use std::pin::Pin;

use async_trait::async_trait;
use futures::Stream;

use crate::cancel::CancelToken;
use crate::error::ModelError;
use crate::event::ModelEvent;
use crate::message::Message;
use crate::tool::{ToolChoice, ToolSpec};

mod openai;

pub use openai::{OpenAiProvider, OpenAiProviderConfig, StreamMetrics};

/// 模型请求。
#[derive(Debug, Clone)]
pub struct ModelRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub tool_choice: Option<ToolChoice>,
    pub model: Option<String>,
    pub cancel: CancelToken,
}

impl ModelRequest {
    /// 创建模型请求。
    pub fn new(messages: Vec<Message>, cancel: CancelToken) -> Self {
        Self {
            messages,
            tools: Vec::new(),
            tool_choice: None,
            model: None,
            cancel,
        }
    }

    /// 附加可调用工具定义。
    pub fn with_tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
    }

    /// 覆盖 provider 的默认模型。
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// 指定工具选择策略。
    pub fn with_tool_choice(mut self, tool_choice: ToolChoice) -> Self {
        self.tool_choice = Some(tool_choice);
        self
    }
}

/// 规范化模型事件流。
pub type ModelStream = Pin<Box<dyn Stream<Item = ModelEvent> + Send + 'static>>;

/// 模型提供方抽象。
///
/// 实现应当 `Send + Sync`，并观察 [`ModelRequest::cancel`] 以便在取消时释放上游资源。
/// 成功启动流后，应以 [`ModelEvent::Done`]、[`ModelEvent::Error`] 或拒绝事件终止；
/// 事件流也可以在 `Done` 之前结束，由核心报告协议错误。
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// 启动一次模型调用并返回规范化事件流。
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError>;
}
