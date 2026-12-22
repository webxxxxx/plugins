//! Provider 配置与模型路由：配置来自宿主托管的 `openai` core 组件。
//!
//! `openai` core 的配置文件是 provider 的唯一配置来源；测试或未安装 openai core 的独立
//! 运行环境在找不到该文件时回退到 Agent 旧配置（`base_url` / `api_key` / `model`）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use agent_core::ApiFormat;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::provider_config::{parse_snapshot, ProviderSnapshot};
use super::provider_models::{load_provider_models, CachedModels};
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
    /// `None` 沿用 `/models` 的推理等级；`Some(vec![])` 显式关闭。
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

    /// 模型目录缓存键：配置中的地址、默认模型与模型数组变化时自动失效。
    pub(super) fn cache_key(&self) -> String {
        let models = serde_json::to_string(&self.models).unwrap_or_default();
        format!("{}|{}|{}", self.base_url, self.default_model, models)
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
    pub(super) model_cache: StdMutex<HashMap<String, CachedModels>>,
}

impl ProviderRegistry {
    pub(super) fn new(_config: &Config, data_dir: &Path) -> Arc<Self> {
        let model_cache = std::fs::read_to_string(data_dir.join("model-catalog.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Arc::new(Self {
            data_dir: data_dir.to_path_buf(),
            #[cfg(test)]
            fallback: FallbackConfig {
                base_url: _config.base_url.trim().to_string(),
                api_key: _config.resolved_api_key(),
                model: _config.model.trim().to_string(),
            },
            model_cache: StdMutex::new(model_cache),
        })
    }

    fn persist_model_cache(&self) {
        let cache = self
            .model_cache
            .lock()
            .expect("model cache lock poisoned")
            .clone();
        if let Ok(text) = serde_json::to_string(&cache) {
            let _ = std::fs::write(self.data_dir.join("model-catalog.json"), text);
        }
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
        let cached = {
            let cache = self.model_cache.lock().expect("model cache lock poisoned");
            cache.get(&profile.cache_key()).cloned()
        };
        if let Some(cached) = cached {
            if let Some(model) = cached.models.iter().find(|model| model.id == model_id) {
                if model.context_window.is_some() {
                    return model.context_window;
                }
            }
        }
        profile
            .models
            .iter()
            .find(|model| model.id == model_id)
            .and_then(|model| model.context_window)
    }

    fn cached_model(
        &self,
        profile: &ProviderProfile,
        model_id: &str,
    ) -> Option<super::provider_models::ModelOption> {
        let cache = self.model_cache.lock().expect("model cache lock poisoned");
        cache
            .get(&profile.cache_key())
            .and_then(|cached| cached.models.iter().find(|model| model.id == model_id))
            .cloned()
    }

    /// 模型可用的推理档位：手动声明优先，其次缓存里的 `/models` 元数据。
    pub(super) fn model_effort_levels(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Option<Vec<String>> {
        let profile = self.resolve(provider).ok()?;
        let model_id = profile.model(model);
        if let Some(entry) = profile.models.iter().find(|model| model.id == model_id) {
            if let Some(efforts) = &entry.reasoning_efforts {
                return Some(efforts.iter().map(|effort| effort.level.clone()).collect());
            }
        }
        self.cached_model(&profile, &model_id)
            .filter(|model| !model.effort_levels.is_empty())
            .map(|model| model.effort_levels)
    }

    fn default_reasoning_tier(&self, profile: &ProviderProfile, model_id: &str) -> Option<String> {
        let levels = self.model_effort_levels(Some(&profile.id), Some(model_id));
        let offered = |level: &str| {
            levels
                .as_ref()
                .map_or(true, |levels| levels.iter().any(|item| item == level))
        };
        self.cached_model(profile, model_id)
            .and_then(|model| model.default_effort)
            .filter(|level| offered(level))
    }

    fn draw_default_effort(&self, profile: &ProviderProfile, model: &str) -> Option<String> {
        let model_id = profile.model(Some(model));
        self.default_reasoning_tier(profile, &model_id)
    }

    pub(super) fn model_default_effort(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Option<String> {
        let profile = self.resolve(provider).ok()?;
        let model_id = profile.model(model);
        self.default_reasoning_tier(&profile, &model_id)
    }

    /// 把会话选择解析成协议推理参数值与要合并进请求体的额外参数。
    ///
    /// - 模型 `params` 始终生效；选中档位（或 `/models` 默认档位）的 `params` 覆盖模型参数；
    /// - 模型显式声明 `reasoning_efforts` 时按其中的 value 映射，空值不发送协议推理参数；
    /// - 未声明映射时按档位名原样发送，off 不发送。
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
        let tier = selected
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| self.default_reasoning_tier(&profile, &model_id));
        let Some(tier) = tier else {
            return (None, params);
        };
        if let Some(entry) = entry {
            if let Some(efforts) = &entry.reasoning_efforts {
                if efforts.is_empty() {
                    return (None, params);
                }
                let Some(effort) = efforts.iter().find(|effort| effort.level == tier) else {
                    return (None, params);
                };
                params.extend(effort.params.clone());
                let value = effort.value.trim();
                return ((!value.is_empty()).then(|| value.to_string()), params);
            }
        }
        if tier == "off" {
            (None, params)
        } else {
            (Some(tier), params)
        }
    }

    pub(super) fn reasoning_wire_value(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
        selected: Option<&str>,
    ) -> Option<String> {
        self.generation_params(provider, model, selected).0
    }

    pub(super) async fn catalog_json(&self, refresh: bool) -> Result<Value, String> {
        let snapshot = self.load_snapshot()?;
        if refresh {
            self.model_cache
                .lock()
                .expect("model cache lock poisoned")
                .clear();
        }
        let mut providers = Vec::new();
        let mut cache_changed = false;
        for id in &snapshot.listed_ids {
            let Some(profile) = snapshot.profiles.iter().find(|profile| &profile.id == id) else {
                continue;
            };
            let key = profile.cache_key();
            let cached = {
                let cache = self.model_cache.lock().expect("model cache lock poisoned");
                cache.get(&key).cloned()
            };
            let cached = match cached {
                Some(cached) => cached,
                None => {
                    let loaded = load_provider_models(profile).await;
                    self.model_cache
                        .lock()
                        .expect("model cache lock poisoned")
                        .insert(key, loaded.clone());
                    cache_changed = true;
                    loaded
                }
            };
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
                serde_json::to_value(&cached.models).unwrap_or(Value::Array(Vec::new())),
            );
            if let Some(warning) = &cached.warning {
                object.insert("warning".to_string(), Value::String(warning.clone()));
            }
            providers.push(Value::Object(object));
        }
        if cache_changed {
            self.persist_model_cache();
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
        let default_effort = default_provider.as_deref().and_then(|id| {
            let profile = snapshot.profiles.iter().find(|profile| profile.id == id)?;
            self.draw_default_effort(profile, &profile.default_model)
        });
        Ok(json!({
            "ok": true,
            "default_provider": default_provider,
            "default_model": default_model,
            "default_effort": default_effort,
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
