//! 模型目录：把 provider 的 `/models` 元数据与手动模型合并为页面可用的模型列表。

use std::time::Duration;

use agent_core::{parse_model_list, JsonClient, JsonClientConfig, ModelInfo};
use serde::Serialize;
use serde_json::Value;

use super::providers::{ManualModel, ProviderProfile};

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Default)]
pub(super) struct CachedModels {
    pub(super) models: Vec<ModelOption>,
    pub(super) warning: Option<String>,
}

pub(super) async fn load_provider_models(profile: &ProviderProfile) -> CachedModels {
    let manual = manual_models_as_options(profile);
    if profile.api_key.trim().is_empty() {
        return CachedModels {
            models: manual,
            warning: Some(format!(
                "provider {} 未配置 API Key，只显示手动模型",
                profile.id
            )),
        };
    }
    let client = match JsonClient::new(JsonClientConfig {
        base_url: profile.base_url.clone(),
        api_key: profile.api_key.clone(),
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
