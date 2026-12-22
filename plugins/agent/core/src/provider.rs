pub use svcd_llm::{
    ApiFormat, ChatCompletionsProvider, GenerationOptions, ModelCatalog, ModelEffort, ModelInfo,
    ModelProvider, ModelRequest, ModelResponse, ModelStream, ProviderConfig, StreamMetrics,
};

/// Agent 旧公开名称：底层实现已迁到共享 crate `svcd-llm`。
pub type OpenAiProvider = ChatCompletionsProvider;
/// Agent 旧公开名称：provider 配置类型。
pub type OpenAiProviderConfig = ProviderConfig;
