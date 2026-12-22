//! 模型目录：把 provider 的 `/models` 元数据与手动模型合并为页面可用的模型列表。

use std::sync::Arc;
use std::time::Duration;

use agent_core::{
    parse_model_list, AnthropicMessagesProvider, ApiFormat, ChatCompletionsProvider, JsonClient,
    JsonClientConfig, ModelError, ModelInfo, ModelProvider, ModelRequest, ModelStream,
    OpenAiProviderConfig, ResponsesProvider,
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct CachedModels {
    pub(super) models: Vec<ModelOption>,
    pub(super) warning: Option<String>,
}

pub(super) async fn load_provider_models(profile: &ProviderProfile) -> CachedModels {
    let manual = manual_models_as_options(profile);
    let Some(api_key) = profile.resolved_api_key() else {
        return CachedModels {
            models: manual,
            warning: Some(format!(
                "provider {} 未配置 API Key，只显示手动模型",
                profile.id
            )),
        };
    };
    let client = match JsonClient::new(JsonClientConfig {
        base_url: profile.base_url.clone(),
        api_key,
        organization: profile.organization.clone(),
        project: profile.project.clone(),
        extra_headers: profile.headers.clone(),
        timeout: Duration::from_millis(profile.timeout_ms),
    }) {
        Ok(client) => client,
        Err(error) => {
            return CachedModels {
                models: manual,
                warning: Some(error.to_string()),
            }
        }
    };
    let path = models_path(&profile.base_url);
    let raw = match client.get_json(&path).await {
        Ok(raw) => raw,
        Err(error) => {
            return CachedModels {
                models: manual,
                warning: Some(error.to_string()),
            }
        }
    };
    let catalog = match parse_model_list(&raw) {
        Ok(catalog) => catalog,
        Err(error) => {
            return CachedModels {
                models: manual,
                warning: Some(error.to_string()),
            }
        }
    };
    // 配置的模型数组是聊天框可选模型的唯一来源；`/models` 只用来补齐模型参数、
    // 推理等级等元数据，不把 API 返回的其它模型塞进选择器。
    let mut api_models = catalog.models;
    let mut models: Vec<ModelOption> = Vec::with_capacity(profile.models.len());
    for entry in &profile.models {
        if let Some(index) = api_models.iter().position(|model| model.id == entry.id) {
            let mut model = model_option_from_api(api_models.remove(index));
            apply_manual_option(&mut model, entry);
            model.source = "merged".to_string();
            models.push(model);
        } else {
            let mut model = model_option_from_manual(entry);
            model.source = "manual".to_string();
            models.push(model);
        }
    }
    apply_profile_reasoning(&mut models, profile);
    CachedModels {
        models,
        warning: None,
    }
}

fn model_option_from_api(model: ModelInfo) -> ModelOption {
    let (effort_levels, default_effort) = model
        .effort
        .map(|effort| (effort.supported_levels, effort.default_level))
        .unwrap_or_default();
    ModelOption {
        id: model.id,
        name: model.name,
        context_window: model.context_window,
        max_output_tokens: model.max_output_tokens,
        input_modalities: model.input_modalities,
        output_modalities: model.output_modalities,
        effort_levels,
        default_effort,
        api_capabilities: model.api_capabilities,
        source: "api".to_string(),
    }
}

fn model_option_from_manual(entry: &ManualModel) -> ModelOption {
    let effort_levels = entry
        .reasoning_efforts
        .as_ref()
        .map(|efforts| efforts.iter().map(|effort| effort.level.clone()).collect())
        .unwrap_or_default();
    ModelOption {
        id: entry.id.clone(),
        name: entry.name.clone(),
        context_window: entry.context_window,
        max_output_tokens: entry.max_output_tokens,
        input_modalities: entry.input_modalities.clone().unwrap_or_default(),
        output_modalities: Vec::new(),
        effort_levels,
        default_effort: None,
        api_capabilities: entry.api_capabilities.clone(),
        source: "manual".to_string(),
    }
}

fn manual_models_as_options(profile: &ProviderProfile) -> Vec<ModelOption> {
    let mut options = Vec::new();
    for entry in &profile.models {
        options.push(model_option_from_manual(entry));
    }
    apply_profile_reasoning(&mut options, profile);
    options
}

fn apply_profile_reasoning(models: &mut [ModelOption], profile: &ProviderProfile) {
    let Some(reasoning) = profile.reasoning.as_deref() else {
        return;
    };
    for model in models {
        if model.effort_levels.iter().any(|level| level == reasoning) {
            model.default_effort = Some(reasoning.to_string());
        }
    }
}

fn apply_manual_option(model: &mut ModelOption, entry: &ManualModel) {
    if entry.name.is_some() {
        model.name = entry.name.clone();
    }
    if entry.context_window.is_some() {
        model.context_window = entry.context_window;
    }
    if entry.max_output_tokens.is_some() {
        model.max_output_tokens = entry.max_output_tokens;
    }
    if let Some(modalities) = &entry.input_modalities {
        model.input_modalities = modalities.clone();
    }
    if let Some(efforts) = &entry.reasoning_efforts {
        model.effort_levels = efforts.iter().map(|effort| effort.level.clone()).collect();
        if !model
            .default_effort
            .as_ref()
            .is_some_and(|default| model.effort_levels.iter().any(|level| level == default))
        {
            model.default_effort = None;
        }
    }
    if entry.api_capabilities.is_some() {
        model.api_capabilities = entry.api_capabilities.clone();
    }
}

fn models_path(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/models") {
        return trimmed.to_string();
    }
    if trimmed
        .strip_prefix("https://api.deepseek.com")
        .or_else(|| trimmed.strip_prefix("http://api.deepseek.com"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    {
        return "https://api.deepseek.com/models".to_string();
    }
    "models".to_string()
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
    pub(super) fn provider_catalog(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        let refresh = match object.get("refresh") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("refresh must be a boolean".to_string()),
        };
        let catalog = self.runtime.block_on(async {
            let catalog = self.providers.catalog_json(refresh).await?;
            let session = {
                let state = self.state.lock().await;
                state
                    .active
                    .as_ref()
                    .map(|active| Arc::clone(&active.session))
            };
            if let Some(session) = session {
                self.apply_session_model(&session, session.id());
            }
            Ok::<Value, String>(catalog)
        })?;
        Ok(catalog.to_string())
    }
}

#[async_trait]
impl ModelProvider for AgentModelProvider {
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
        let capabilities = {
            let cache = self.model_cache.lock().expect("model cache lock poisoned");
            cache
                .get(&profile.cache_key())
                .and_then(|cached| cached.models.iter().find(|item| item.id == model_id))
                .and_then(|item| item.api_capabilities.clone())
        }
        .or_else(|| {
            profile
                .models
                .iter()
                .find(|item| item.id == model_id)
                .and_then(|item| item.api_capabilities.clone())
        });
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
