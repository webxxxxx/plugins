//! 模型目录：把 provider 的 `/models` 元数据与手动模型合并为页面可用的模型列表。

use std::sync::Arc;
use std::time::Duration;

use agent_core::{
    parse_model_list, ApiFormat, ChatCompletionsProvider, JsonClient, JsonClientConfig, ModelError,
    ModelInfo, ModelProvider, ModelRequest, ModelStream, OpenAiProviderConfig,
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
    let mut models: Vec<ModelOption> = catalog
        .models
        .into_iter()
        .map(model_option_from_api)
        .collect();
    for entry in &profile.models {
        if let Some(model) = models.iter_mut().find(|model| model.id == entry.id) {
            apply_manual_option(model, entry);
            model.source = "merged".to_string();
        } else {
            let mut model = model_option_from_manual(entry);
            model.source = "manual".to_string();
            models.push(model);
        }
    }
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
    ModelOption {
        id: entry.id.clone(),
        name: entry.name.clone(),
        context_window: entry.context_window,
        max_output_tokens: entry.max_output_tokens,
        input_modalities: entry.input_modalities.clone().unwrap_or_default(),
        output_modalities: entry.output_modalities.clone().unwrap_or_default(),
        effort_levels: entry.effort_levels.clone().unwrap_or_default(),
        default_effort: entry.default_effort.clone(),
        api_capabilities: entry.api_capabilities.clone(),
        source: "manual".to_string(),
    }
}

fn manual_models_as_options(profile: &ProviderProfile) -> Vec<ModelOption> {
    let mut options = Vec::new();
    for entry in &profile.models {
        options.push(model_option_from_manual(entry));
    }
    options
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
    if let Some(modalities) = &entry.output_modalities {
        model.output_modalities = modalities.clone();
    }
    if entry.effort_levels.is_some() || entry.default_effort.is_some() {
        if let Some(levels) = &entry.effort_levels {
            model.effort_levels = levels.clone();
        }
        if let Some(default) = &entry.default_effort {
            model.default_effort = Some(default.clone());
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
        if profile.api_format != ApiFormat::ChatCompletions {
            return Err(ModelError::Provider(format!(
                "provider {} 的 api_format={} 尚未支持流式调用",
                profile.id, profile.api_format
            )));
        }
        request.model = Some(profile.model(request.model.as_deref()));
        let api_key = profile.resolved_api_key().unwrap_or_default();
        let config = OpenAiProviderConfig {
            api_format: ApiFormat::ChatCompletions,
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
        let provider = ChatCompletionsProvider::new(config)
            .map_err(|error| ModelError::Provider(error.to_string()))?;
        provider.stream(request).await
    }
}
