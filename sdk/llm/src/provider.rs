use std::fmt;
use std::pin::Pin;
use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use futures::Stream;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::cancel::CancelToken;
use crate::error::ModelError;
use crate::event::ModelEvent;
use crate::message::{FinishReason, Message, Usage};
use crate::tool::{ToolChoice, ToolSpec};

mod anthropic;
mod chat;
mod responses;
mod responses_request;
mod responses_stream;

pub use anthropic::AnthropicMessagesProvider;
pub use chat::ChatCompletionsProvider;
pub use responses::{build_responses_json_body, ResponsesProvider};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_MAX_RETRIES: u32 = 2;
const DEFAULT_RETRY_DELAY: Duration = Duration::from_millis(100);
const DEFAULT_STREAM_BUFFER: usize = 64;
const DEFAULT_COALESCE_MAX_CHARS: usize = 256;

/// 会话可选推理档位，按升级顺序排列；具体协议值由 provider/模型配置映射。
pub const REASONING_LEVELS: &[&str] = &[
    "off", "minimal", "low", "medium", "high", "xhigh", "max",
];

/// 模型 API 协议格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiFormat {
    /// OpenAI-compatible Chat Completions。
    #[default]
    ChatCompletions,
    /// Anthropic Messages API（DeepSeek 兼容路径）。
    AnthropicMessages,
    /// OpenAI-compatible Responses API。
    Responses,
}

impl ApiFormat {
    /// 配置/日志中使用的稳定名称。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chat_completions",
            Self::AnthropicMessages => "anthropic_messages",
            Self::Responses => "responses",
        }
    }
}

impl fmt::Display for ApiFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ApiFormat {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "chat_completions" => Ok(Self::ChatCompletions),
            "anthropic_messages" => Ok(Self::AnthropicMessages),
            "responses" => Ok(Self::Responses),
            other => Err(format!(
                "api_format 必须是 chat_completions、anthropic_messages 或 responses，收到：{other}"
            )),
        }
    }
}

/// 单次模型生成的可选参数。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GenerationOptions {
    /// 推理强度；`None` 表示使用服务端默认。具体合法值和映射由 provider/模型决定。
    pub reasoning_effort: Option<String>,
    /// 输出 token 上限。
    pub max_output_tokens: Option<u32>,
    /// 采样温度。
    pub temperature: Option<f64>,
    /// 核采样。
    pub top_p: Option<f64>,
    /// provider 特有的额外顶层参数，不能被协议关键字段覆盖。
    pub extra: Map<String, Value>,
}

impl GenerationOptions {
    /// 创建空选项（全部使用服务端默认）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置推理强度。
    pub fn with_reasoning_effort(mut self, effort: impl Into<String>) -> Self {
        self.reasoning_effort = Some(effort.into());
        self
    }
}

/// 模型元数据（来自 `/models` 或手动补充）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default)]
    pub input_modalities: Vec<String>,
    #[serde(default)]
    pub output_modalities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<ModelEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_capabilities: Option<Value>,
}

impl ModelInfo {
    /// 以模型 id 创建最小元数据。
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: None,
            context_window: None,
            max_output_tokens: None,
            input_modalities: Vec::new(),
            output_modalities: Vec::new(),
            effort: None,
            api_capabilities: None,
        }
    }
}

/// 模型支持的推理等级。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEffort {
    pub supported_levels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_level: Option<String>,
}

/// 归一化的模型目录。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelCatalog {
    #[serde(default)]
    pub models: Vec<ModelInfo>,
}

/// 一个 provider 的连接与模型默认配置。
#[derive(Clone)]
pub struct ProviderConfig {
    /// API 协议格式；对应具体 provider 实现。
    pub api_format: ApiFormat,
    pub base_url: String,
    pub api_key: String,
    pub organization: Option<String>,
    pub project: Option<String>,
    pub extra_headers: Vec<(String, String)>,
    pub default_model: String,
    pub timeout: Duration,
    pub max_retries: u32,
    pub retry_delay: Duration,
    pub stream_buffer: usize,
    pub coalesce_deltas: bool,
    pub coalesce_max_chars: usize,
    pub coalesce_window: Option<Duration>,
}

impl ProviderConfig {
    /// 创建配置；网络相关默认值可由调用方按需覆盖。
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        default_model: impl Into<String>,
    ) -> Self {
        Self {
            api_format: ApiFormat::ChatCompletions,
            base_url: base_url.into(),
            api_key: api_key.into(),
            organization: None,
            project: None,
            extra_headers: Vec::new(),
            default_model: default_model.into(),
            timeout: DEFAULT_TIMEOUT,
            max_retries: DEFAULT_MAX_RETRIES,
            retry_delay: DEFAULT_RETRY_DELAY,
            stream_buffer: DEFAULT_STREAM_BUFFER,
            coalesce_deltas: false,
            coalesce_max_chars: DEFAULT_COALESCE_MAX_CHARS,
            coalesce_window: None,
        }
    }

    /// 覆盖 API 协议格式。
    pub fn with_api_format(mut self, api_format: ApiFormat) -> Self {
        self.api_format = api_format;
        self
    }
}

/// 会话级模型选择：provider / 模型 / 推理等级及额外生成参数。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelSelection {
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    /// provider 特有的额外生成参数（合并进请求体，不能覆盖协议关键字段）。
    #[serde(default)]
    pub extra: Map<String, Value>,
}

impl ModelSelection {
    /// 全部字段都为空时表示跟随 provider/服务端默认。
    pub fn is_empty(&self) -> bool {
        self.provider.is_none()
            && self.model.is_none()
            && self.reasoning_effort.is_none()
            && self.extra.is_empty()
    }

    /// 转换成这次请求使用的生成选项。
    pub fn generation_options(&self) -> GenerationOptions {
        GenerationOptions {
            reasoning_effort: self.reasoning_effort.clone(),
            extra: self.extra.clone(),
            ..GenerationOptions::default()
        }
    }
}

/// 一次模型流的事件队列观测值，供基准与测试使用。
#[derive(Clone)]
pub struct StreamMetrics {
    inner: std::sync::Arc<StreamMetricsInner>,
}

struct StreamMetricsInner {
    capacity: usize,
    max_queue_depth: std::sync::atomic::AtomicUsize,
}

impl StreamMetrics {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            inner: std::sync::Arc::new(StreamMetricsInner {
                capacity,
                max_queue_depth: std::sync::atomic::AtomicUsize::new(0),
            }),
        }
    }

    /// 队列容量。
    pub fn queue_capacity(&self) -> usize {
        self.inner.capacity
    }

    /// 观测到的最大排队事件数。
    pub fn max_queue_depth(&self) -> usize {
        self.inner
            .max_queue_depth
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    fn observe(&self, depth: usize) {
        self.inner
            .max_queue_depth
            .fetch_max(depth, std::sync::atomic::Ordering::Relaxed);
    }
}

/// 模型请求。
#[derive(Debug, Clone)]
pub struct ModelRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub tool_choice: Option<ToolChoice>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub options: GenerationOptions,
    pub cancel: CancelToken,
}

impl ModelRequest {
    /// 创建模型请求。
    pub fn new(messages: Vec<Message>, cancel: CancelToken) -> Self {
        Self {
            messages,
            tools: Vec::new(),
            tool_choice: None,
            provider: None,
            model: None,
            options: GenerationOptions::default(),
            cancel,
        }
    }

    /// 指定 provider 路由键。
    pub fn with_provider(mut self, provider: impl Into<String>) -> Self {
        self.provider = Some(provider.into());
        self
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

    /// 指定本次生成的模型参数。
    pub fn with_options(mut self, options: GenerationOptions) -> Self {
        self.options = options;
        self
    }
}

/// 规范化模型事件流。
pub type ModelStream = Pin<Box<dyn Stream<Item = ModelEvent> + Send + 'static>>;

/// 非流式模型调用归一化后的完整响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelResponse {
    pub message: Message,
    pub finish_reason: FinishReason,
    pub usage: Option<Usage>,
}

/// 模型提供方抽象。
///
/// 实现应当 `Send + Sync`，并观察 [`ModelRequest::cancel`] 以便在取消时释放上游资源。
/// 成功启动流后，应以 [`ModelEvent::Done`]、[`ModelEvent::Error`] 或拒绝事件终止；
/// 事件流也可以在 `Done` 之前结束，由核心报告协议错误。
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// 是否允许在请求组装时丢弃最后一个 user 消息之前的旧 assistant reasoning/signature。
    fn prune_stale_reasoning(&self) -> bool {
        false
    }

    /// 启动一次模型调用并返回规范化事件流。
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError>;
}
