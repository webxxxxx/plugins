//! Provider 配置与模型路由：配置来自宿主托管的 `openai` core 组件。
//!
//! `openai` core 的配置文件是 provider 的唯一配置来源；测试或未安装 openai core 的独立
//! 运行环境在找不到该文件时回退到 Agent 旧配置（`base_url` / `api_key` / `model`）。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_core::ApiFormat;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::provider_config::{parse_snapshot, ProviderSnapshot};
use super::provider_models::load_provider_models;
use super::Config;
pub(super) const DEFAULT_OPENAI_TIMEOUT_MS: u64 = 120_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct ReasoningEffort {
    pub level: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub params: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct ManualModel {
    pub id: String,
    /// 是否为该 provider 的默认模型；每个 provider 恰好一个模型为 true。
    pub default: bool,
    pub name: Option<String>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub input_modalities: Option<Vec<String>>,
    /// `None` 或 `Some(vec![])` 表示该模型不提供推理等级；只有配置的档位可选。
    pub reasoning_efforts: Option<Vec<ReasoningEffort>>,
    /// 该模型每次请求都要合并的额外顶层参数，键名任意。
    #[serde(default)]
    pub params: Map<String, Value>,
    pub api_capabilities: Option<Value>,
}

#[derive(Debug, Clone)]
pub(super) struct ProviderProfile {
    pub id: String,
    pub name: Option<String>,
    pub api_format: ApiFormat,
    pub base_url: String,
    pub api_key: String,
    pub organization: Option<String>,
    pub project: Option<String>,
    pub headers: Vec<(String, String)>,
    pub default_model: String,
    pub timeout_ms: u64,
    pub models: Vec<ManualModel>,
}

impl ProviderProfile {
    pub(super) fn model(&self, model: Option<&str>) -> String {
        model
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .unwrap_or(self.default_model.as_str())
            .to_string()
    }

    /// 与 openai core 一致：provider 配置里的 key 优先，空时回退 `OPENAI_API_KEY`。
    pub(super) fn resolved_api_key(&self) -> Option<String> {
        let configured = self.api_key.trim();
        if !configured.is_empty() {
            return Some(configured.to_string());
        }
        std::env::var("OPENAI_API_KEY")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

}

#[cfg(test)]
#[derive(Debug, Clone)]
struct FallbackConfig {
    base_url: String,
    api_key: String,
    model: String,
}

pub(super) struct ProviderRegistry {
    data_dir: PathBuf,
    #[cfg(test)]
    fallback: FallbackConfig,
}

impl ProviderRegistry {
    pub(super) fn new(_config: &Config, data_dir: &Path) -> Arc<Self> {
        Arc::new(Self {
            data_dir: data_dir.to_path_buf(),
            #[cfg(test)]
            fallback: FallbackConfig {
                base_url: _config.base_url.trim().to_string(),
                api_key: _config.resolved_api_key(),
                model: _config.model.trim().to_string(),
            },
        })
    }

    fn config_path(&self) -> Option<PathBuf> {
        find_openai_config(&self.data_dir)
    }

    #[cfg(test)]
    fn fallback_profile(&self) -> ProviderProfile {
        ProviderProfile {
            id: "default".to_string(),
            name: None,
            api_format: ApiFormat::ChatCompletions,
            base_url: self.fallback.base_url.trim_end_matches('/').to_string(),
            api_key: self.fallback.api_key.clone(),
            organization: None,
            project: None,
            headers: Vec::new(),
            default_model: self.fallback.model.clone(),
            timeout_ms: DEFAULT_OPENAI_TIMEOUT_MS,
            models: vec![ManualModel {
                id: self.fallback.model.clone(),
                default: true,
                name: None,
                context_window: None,
                max_output_tokens: None,
                input_modalities: None,
                reasoning_efforts: None,
                params: Map::new(),
                api_capabilities: None,
            }],
        }
    }

    fn load_snapshot(&self) -> Result<ProviderSnapshot, String> {
        let Some(path) = self.config_path() else {
            #[cfg(test)]
            {
                let profile = self.fallback_profile();
                return Ok(ProviderSnapshot {
                    profiles: vec![profile],
                    default_provider: Some("default".to_string()),
                    listed_ids: vec!["default".to_string()],
                });
            }
            #[cfg(not(test))]
            return Err("未找到 openai core provider 配置：请先安装并配置 openai 组件".to_string());
        };
        let text = std::fs::read_to_string(&path).map_err(|error| {
            format!("读取 openai provider 配置失败 {}：{error}", path.display())
        })?;
        let expanded = svcd_secret::expand_document(&text).map_err(|error| {
            format!("解析 openai provider 配置失败 {}：{error}", path.display())
        })?;
        parse_snapshot(&expanded)
    }

    pub(super) fn resolve(&self, provider: Option<&str>) -> Result<ProviderProfile, String> {
        let snapshot = self.load_snapshot()?;
        let wanted = match provider.map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => id.to_string(),
            None => match snapshot.default_provider.clone() {
                Some(id) => id,
                None if snapshot.profiles.len() == 1 => snapshot.profiles[0].id.clone(),
                None if snapshot.profiles.is_empty() => {
                    return Err("openai 配置还没有 provider：请在 providers 里添加一个".to_string())
                }
                None => {
                    let ids: Vec<&str> = snapshot
                        .profiles
                        .iter()
                        .map(|profile| profile.id.as_str())
                        .collect();
                    return Err(format!(
                        "openai 配置有多个 provider，请在会话里选择 provider，或设置 default_provider：{}",
                        ids.join("、")
                    ));
                }
            },
        };
        if let Some(profile) = snapshot
            .profiles
            .iter()
            .find(|profile| profile.id == wanted)
        {
            return Ok(profile.clone());
        }
        Err(format!(
            "未知 provider：{wanted}；可选：{}",
            snapshot
                .profiles
                .iter()
                .map(|profile| profile.id.as_str())
                .collect::<Vec<_>>()
                .join("、")
        ))
    }

    pub(super) fn secrets(&self) -> Vec<String> {
        let mut secrets = Vec::new();
        if let Ok(snapshot) = self.load_snapshot() {
            for profile in snapshot.profiles {
                if let Some(key) = profile.resolved_api_key() {
                    if !secrets.contains(&key) {
                        secrets.push(key);
                    }
                }
            }
        }
        secrets
    }

    pub(super) fn model_context_window(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Option<u64> {
        let profile = self.resolve(provider).ok()?;
        let model_id = profile.model(model);
        profile
            .models
            .iter()
            .find(|model| model.id == model_id)
            .and_then(|model| model.context_window)
    }

    pub(super) fn model_max_output_tokens(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Option<u64> {
        let profile = self.resolve(provider).ok()?;
        let model_id = profile.model(model);
        profile
            .models
            .iter()
            .find(|model| model.id == model_id)
            .and_then(|model| model.max_output_tokens)
    }

    /// 模型可用的推理档位完全来自 openai 配置；未配置或空数组表示不提供推理等级。
    pub(super) fn model_effort_levels(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Option<Vec<String>> {
        let profile = self.resolve(provider).ok()?;
        let model_id = profile.model(model);
        let entry = profile.models.iter().find(|model| model.id == model_id)?;
        Some(
            entry
                .reasoning_efforts
                .as_ref()
                .map(|efforts| efforts.iter().map(|effort| effort.level.clone()).collect())
                .unwrap_or_default(),
        )
    }

    /// 把会话选择解析成协议推理参数值与要合并进请求体的额外参数。
    ///
    /// - 模型 `params` 始终生效；只有配置了声明的档位被选中时才应用协议参数和档位 `params`；
    /// - 模型显式声明 `reasoning_efforts` 时按其中的 value 映射，空值不发送协议推理参数；
    /// - 未声明 `reasoning_efforts` 时不发送推理参数，也不回退 `/models` 的等级。
    pub(super) fn generation_params(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
        selected: Option<&str>,
    ) -> (Option<String>, Map<String, Value>) {
        let Some(profile) = self.resolve(provider).ok() else {
            return (None, Map::new());
        };
        let model_id = profile.model(model);
        let entry = profile.models.iter().find(|entry| entry.id == model_id);
        let mut params = Map::new();
        if let Some(entry) = entry {
            params.extend(entry.params.clone());
        }
        let selected = selected
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let (Some(entry), Some(tier)) = (entry, selected) else {
            return (None, params);
        };
        let Some(efforts) = &entry.reasoning_efforts else {
            return (None, params);
        };
        let Some(effort) = efforts.iter().find(|effort| effort.level == tier) else {
            return (None, params);
        };
        params.extend(effort.params.clone());
        let value = effort.value.trim();
        ((!value.is_empty()).then(|| value.to_string()), params)
    }

    pub(super) fn reasoning_wire_value(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
        selected: Option<&str>,
    ) -> Option<String> {
        self.generation_params(provider, model, selected).0
    }

    pub(super) fn catalog_json(&self) -> Result<Value, String> {
        let snapshot = self.load_snapshot()?;
        let mut providers = Vec::new();
        for id in &snapshot.listed_ids {
            let Some(profile) = snapshot.profiles.iter().find(|profile| &profile.id == id) else {
                continue;
            };
            let models = load_provider_models(profile);
            let mut object = Map::new();
            object.insert("id".to_string(), Value::String(profile.id.clone()));
            object.insert(
                "name".to_string(),
                profile
                    .name
                    .clone()
                    .map(Value::String)
                    .unwrap_or_else(|| Value::String(profile.id.clone())),
            );
            object.insert(
                "api_format".to_string(),
                Value::String(profile.api_format.as_str().to_string()),
            );
            object.insert(
                "base_url".to_string(),
                Value::String(profile.base_url.clone()),
            );
            object.insert(
                "default_model".to_string(),
                Value::String(profile.default_model.clone()),
            );
            object.insert(
                "has_api_key".to_string(),
                Value::Bool(profile.resolved_api_key().is_some()),
            );
            object.insert(
                "models".to_string(),
                serde_json::to_value(&models).unwrap_or(Value::Array(Vec::new())),
            );
            providers.push(Value::Object(object));
        }
        let default_provider = match snapshot.default_provider.clone() {
            Some(id) => Some(id),
            None if snapshot.profiles.len() == 1 => Some(snapshot.profiles[0].id.clone()),
            None => None,
        };
        let default_model = match default_provider.as_deref() {
            Some(id) => snapshot
                .profiles
                .iter()
                .find(|profile| profile.id == id)
                .map(|profile| profile.default_model.clone()),
            None => None,
        };
        Ok(json!({
            "ok": true,
            "default_provider": default_provider,
            "default_model": default_model,
            "providers": providers,
        }))
    }
}

fn find_openai_config(data_dir: &Path) -> Option<PathBuf> {
    if let Ok(data_root) = std::env::var("SVCD_DATA_DIR") {
        let data_root = PathBuf::from(data_root);
        let candidate = data_root.join("cores").join("openai").join("config");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let absolute = if data_dir.is_absolute() {
        data_dir.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(data_dir)
    };
    for ancestor in absolute.ancestors() {
        let candidate = ancestor.join("cores").join("openai").join("config");
        if candidate.is_file() {
            return Some(candidate);
        }
        if ancestor
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == "plugins")
        {
            if let Some(data_root) = ancestor.parent() {
                let candidate = data_root.join("cores").join("openai").join("config");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}
