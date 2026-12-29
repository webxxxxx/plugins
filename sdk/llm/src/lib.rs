//! svcd 插件共享的模型 provider 协议层。
//!
//! 本 crate 只负责模型协议本身：消息/工具/事件类型、provider 配置与生成选项、
//! 模型元数据，以及具体 API 格式的请求构造、SSE 解析、重试与错误归一化。
//! 不依赖 svcd 宿主、插件 SDK 或 `agent-core`。

#![forbid(unsafe_code)]

mod cancel;
mod error;
mod event;
mod http;
mod message;
mod models;
mod provider;
mod sse;
mod tool;

pub use cancel::CancelToken;
pub use error::ModelError;
pub use event::ModelEvent;
pub use http::{JsonClient, JsonClientConfig};
pub use message::{FinishReason, ImageAttachment, ImageInput, Message, Role, Usage};
pub use models::parse_model_list;
pub use provider::{
    AnthropicMessagesProvider, ApiFormat, ChatCompletionsProvider, GenerationOptions, ModelCatalog,
    ModelEffort, ModelInfo, ModelProvider, ModelRequest, ModelResponse, ModelSelection, ModelStream,
    ProviderConfig, REASONING_LEVELS, ResponsesProvider, StreamMetrics, build_responses_json_body,
};
pub use sse::SseParser;
pub use tool::{ToolCall, ToolChoice, ToolSpec};
