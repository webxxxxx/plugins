//! 模型目录：直接来自 openai core 配置中的模型数组，不请求 `/models`。

use std::sync::Arc;
use std::time::Duration;

use agent_core::{
    AnthropicMessagesProvider, ApiFormat, ChatCompletionsProvider, ModelError, ModelProvider,
    ModelRequest, ModelStream, OpenAiProviderConfig, ResponsesProvider,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::providers::{ManualModel, ProviderProfile, ProviderRegistry};
use super::AgentPlugin;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ModelOption {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    pub input_modalities: Vec<String>,
    pub output_modalities: Vec<String>,
    pub effort_levels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_capabilities: Option<Value>,
    pub source: String,
}

/// 直接按配置生成可选模型；模型数量和顺序都以 openai 配置的 models 数组为准。
pub(super) fn load_provider_models(profile: &ProviderProfile) -> Vec<ModelOption> {
    profile.models.iter().map(model_option_from_manual).collect()
}

fn model_option_from_manual(entry: &ManualModel) -> ModelOption {
    ModelOption {
        id: entry.id.clone(),
        name: entry.name.clone(),
        context_window: entry.context_window,
        max_output_tokens: entry.max_output_tokens,
        input_modalities: entry.input_modalities.clone().unwrap_or_default(),
        output_modalities: Vec::new(),
        effort_levels: entry
            .reasoning_efforts
            .as_ref()
            .map(|efforts| efforts.iter().map(|effort| effort.level.clone()).collect())
            .unwrap_or_default(),
        default_effort: None,
        api_capabilities: entry.api_capabilities.clone(),
        source: "config".to_string(),
    }
}

/// 按会话选择路由到 openai core 配置的 provider，再用共享 `svcd-llm` 发起流式请求。
#[derive(Clone)]
pub(super) struct AgentModelProvider {
    registry: Arc<ProviderRegistry>,
}

impl AgentModelProvider {
    pub(super) fn new(registry: Arc<ProviderRegistry>) -> Self {
        Self { registry }
    }
}

impl AgentPlugin {
    /// 返回 provider 列表与模型/推理等级目录；并刷新当前会话的模型上下文策略。
    pub(super) fn provider_catalog(&self, _arguments: &Value) -> Result<String, String> {
        let catalog = self.providers.catalog_json()?;
        let session = self.runtime.block_on(async {
            let state = self.state.lock().await;
            state
                .active
                .as_ref()
                .map(|active| Arc::clone(&active.session))
        });
        if let Some(session) = session {
            self.apply_session_model(&session, session.id());
        }
        Ok(catalog.to_string())
    }
}

#[async_trait]
impl ModelProvider for AgentModelProvider {
    fn prune_stale_reasoning(&self) -> bool {
        // Chat Completions / Anthropic Messages / Responses 三种受支持协议都允许
        // 不重放旧用户轮次的 reasoning；当前用户轮次由核心完整保留。
        true
    }

    async fn stream(&self, mut request: ModelRequest) -> Result<ModelStream, ModelError> {
        let profile = self
            .registry
            .resolve(request.provider.as_deref())
            .map_err(ModelError::Provider)?;
        request.model = Some(profile.model(request.model.as_deref()));
        let api_format = profile.api_format;
        let api_key = profile.resolved_api_key().unwrap_or_default();
        let config = OpenAiProviderConfig {
            api_format,
            base_url: profile.base_url,
            api_key,
            organization: profile.organization,
            project: profile.project,
            extra_headers: profile.headers,
            default_model: profile.default_model,
            timeout: Duration::from_millis(profile.timeout_ms),
            max_retries: 2,
            retry_delay: Duration::from_millis(100),
            stream_buffer: 64,
            coalesce_deltas: false,
            coalesce_max_chars: 256,
            coalesce_window: None,
        };
        match api_format {
            ApiFormat::ChatCompletions => {
                let provider = ChatCompletionsProvider::new(config)
                    .map_err(|error| ModelError::Provider(error.to_string()))?;
                provider.stream(request).await
            }
            ApiFormat::AnthropicMessages => {
                let provider = AnthropicMessagesProvider::new(config)
                    .map_err(|error| ModelError::Provider(error.to_string()))?;
                provider.stream(request).await
            }
            ApiFormat::Responses => {
                let provider = ResponsesProvider::new(config)
                    .map_err(|error| ModelError::Provider(error.to_string()))?;
                provider.stream(request).await
            }
        }
    }
}

impl ProviderRegistry {
    /// 判断当前 provider/模型是否支持原生延迟工具加载；v4-pro/未声明能力的模型回落 meta/upfront。
    pub(super) fn supports_native_deferred(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> bool {
        let Ok(profile) = self.resolve(provider) else {
            return false;
        };
        if !matches!(
            profile.api_format,
            ApiFormat::AnthropicMessages | ApiFormat::Responses
        ) {
            return false;
        }
        let model_id = profile.model(model);
        let normalized = model_id.to_ascii_lowercase();
        if normalized.contains("deepseek-v4-pro") || normalized.starts_with("claude-opus") {
            return false;
        }
        let capabilities = profile
            .models
            .iter()
            .find(|item| item.id == model_id)
            .and_then(|item| item.api_capabilities.clone());
        let key = match profile.api_format {
            ApiFormat::AnthropicMessages => "anthropic_messages",
            ApiFormat::Responses => "responses",
            ApiFormat::ChatCompletions => return false,
        };
        if let Some(value) = capabilities.as_ref().and_then(|caps| caps.get(key)) {
            if value == &Value::Bool(false) {
                return false;
            }
            if let Some(object) = value.as_object() {
                if object.get("deferred_tools") == Some(&Value::Bool(false))
                    || object.get("tool_search") == Some(&Value::Bool(false))
                {
                    return false;
                }
                if object
                    .get("deferred_tools")
                    .and_then(Value::as_bool)
                    == Some(true)
                    || object.get("tool_search").and_then(Value::as_bool) == Some(true)
                    || !object.is_empty()
                {
                    return true;
                }
            }
            if value.as_bool() == Some(true) {
                return true;
            }
        }
        normalized.contains("deepseek-flash")
            || (profile.api_format == ApiFormat::AnthropicMessages
                && (normalized.starts_with("claude-haiku")
                    || normalized.starts_with("claude-sonnet")))
    }
}
