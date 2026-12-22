//! Provider 配置与模型路由：配置来自宿主托管的 `openai` core 组件。
//!
//! `openai` core 的配置文件是 provider 的唯一配置来源；测试或未安装 openai core 的独立
//! 运行环境在找不到该文件时回退到 Agent 旧配置（`base_url` / `api_key` / `model`）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use agent_core::{
    ApiFormat, ChatCompletionsProvider, ModelError, ModelProvider, ModelRequest, ModelStream,
    OpenAiProviderConfig,
};
use async_trait::async_trait;
use serde_json::{json, Map, Value};

use super::provider_models::{load_provider_models, CachedModels};
use super::{AgentPlugin, Config};

const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
const DEFAULT_OPENAI_MODEL: &str = "gpt-4o-mini";
const DEFAULT_OPENAI_TIMEOUT_MS: u64 = 120_000;

#[derive(Debug, Clone, Default)]
pub(super) struct ManualModel {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub input_modalities: Option<Vec<String>>,
    pub output_modalities: Option<Vec<String>>,
    pub effort_levels: Option<Vec<String>>,
    pub default_effort: Option<String>,
    pub api_capabilities: Option<Value>,
}

#[derive(Debug, Clone)]
pub(super) struct ProviderProfile {
    pub id: String,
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
    fn model(&self, model: Option<&str>) -> String {
        model
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .unwrap_or(self.default_model.as_str())
            .to_string()
    }
}

#[derive(Debug, Clone)]
struct ProviderSnapshot {
    profiles: Vec<ProviderProfile>,
    default_provider: Option<String>,
    listed_ids: Vec<String>,
}

#[derive(Debug, Clone)]
struct FallbackConfig {
    base_url: String,
    api_key: String,
    model: String,
}

pub(super) struct ProviderRegistry {
    data_dir: PathBuf,
    fallback: FallbackConfig,
    model_cache: StdMutex<HashMap<String, CachedModels>>,
}

impl ProviderRegistry {
    pub(super) fn new(config: &Config, data_dir: &Path) -> Arc<Self> {
        Arc::new(Self {
            data_dir: data_dir.to_path_buf(),
            fallback: FallbackConfig {
                base_url: config.base_url.trim().to_string(),
                api_key: config.resolved_api_key(),
                model: config.model.trim().to_string(),
            },
            model_cache: StdMutex::new(HashMap::new()),
        })
    }

    fn config_path(&self) -> Option<PathBuf> {
        find_openai_config(&self.data_dir)
    }

    fn fallback_profile(&self) -> ProviderProfile {
        ProviderProfile {
            id: "default".to_string(),
            api_format: ApiFormat::ChatCompletions,
            base_url: self.fallback.base_url.trim_end_matches('/').to_string(),
            api_key: self.fallback.api_key.clone(),
            organization: None,
            project: None,
            headers: Vec::new(),
            default_model: self.fallback.model.clone(),
            timeout_ms: DEFAULT_OPENAI_TIMEOUT_MS,
            models: Vec::new(),
        }
    }

    fn load_snapshot(&self) -> Result<ProviderSnapshot, String> {
        let Some(path) = self.config_path() else {
            let profile = self.fallback_profile();
            return Ok(ProviderSnapshot {
                profiles: vec![profile],
                default_provider: Some("default".to_string()),
                listed_ids: vec!["default".to_string()],
            });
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
            None => snapshot
                .default_provider
                .clone()
                .ok_or_else(|| "未指定 provider，且 openai 配置没有默认启用项".to_string())?,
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
                if !profile.api_key.trim().is_empty() && !secrets.contains(&profile.api_key) {
                    secrets.push(profile.api_key);
                }
            }
        }
        if !self.fallback.api_key.trim().is_empty() && !secrets.contains(&self.fallback.api_key) {
            secrets.push(self.fallback.api_key.clone());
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
            cache.get(&profile.id).cloned()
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

    pub(super) fn model_default_effort(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Option<String> {
        let profile = self.resolve(provider).ok()?;
        let model_id = profile.model(model);
        if let Some(cached) = self
            .model_cache
            .lock()
            .expect("model cache lock poisoned")
            .get(&profile.id)
            .cloned()
        {
            if let Some(model) = cached.models.iter().find(|model| model.id == model_id) {
                return model.default_effort.clone();
            }
        }
        profile
            .models
            .iter()
            .find(|model| model.id == model_id)
            .and_then(|model| model.default_effort.clone())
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
        for id in &snapshot.listed_ids {
            let Some(profile) = snapshot.profiles.iter().find(|profile| &profile.id == id) else {
                continue;
            };
            let cached = {
                let cache = self.model_cache.lock().expect("model cache lock poisoned");
                cache.get(id).cloned()
            };
            let cached = match cached {
                Some(cached) => cached,
                None => {
                    let loaded = load_provider_models(profile).await;
                    self.model_cache
                        .lock()
                        .expect("model cache lock poisoned")
                        .insert(id.clone(), loaded.clone());
                    loaded
                }
            };
            let mut object = Map::new();
            object.insert("id".to_string(), Value::String(profile.id.clone()));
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
                Value::Bool(!profile.api_key.trim().is_empty()),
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
        let default_provider = snapshot.default_provider.clone();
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
            self.model_default_effort(Some(id), Some(profile.default_model.as_str()))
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

fn parse_snapshot(value: &Value) -> Result<ProviderSnapshot, String> {
    let root = value
        .as_object()
        .ok_or_else(|| "openai 配置根必须是 JSON 对象".to_string())?;
    let top = parse_profile_fields(root, None)?;
    let mut profiles: Vec<ProviderProfile> = Vec::new();
    let mut listed_ids: Vec<String> = Vec::new();
    let api_entries = match root.get("apis") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(_) => return Err("openai 配置 apis 必须是数组".to_string()),
    };
    let has_entry_default = api_entries
        .iter()
        .any(|entry| entry.get("id").and_then(Value::as_str).map(str::trim) == Some("default"));
    let include_top_level = api_entries.is_empty() || !top.api_key.trim().is_empty();
    if !has_entry_default {
        profiles.push(ProviderProfile {
            id: "default".to_string(),
            ..top.clone()
        });
        if include_top_level {
            listed_ids.push("default".to_string());
        }
    }
    for item in &api_entries {
        let entry = item
            .as_object()
            .ok_or_else(|| "openai 配置 apis 项必须是对象".to_string())?;
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "openai 配置 apis 项缺少 id".to_string())?
            .to_string();
        if profiles.iter().any(|profile| profile.id == id) {
            return Err(format!("openai 配置 provider id 重复：{id}"));
        }
        let fields = parse_profile_fields(entry, Some(&top))?;
        profiles.push(ProviderProfile {
            id: id.clone(),
            ..fields
        });
        listed_ids.push(id);
    }
    let default_provider = match root
        .get("default_api")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(id) => {
            if profiles.iter().any(|profile| profile.id == id) {
                Some(id.to_string())
            } else {
                return Err(format!(
                    "openai 配置 default_api 指向不存在的 provider：{id}"
                ));
            }
        }
        None if !top.api_key.trim().is_empty() && !has_entry_default => Some("default".to_string()),
        None if api_entries.is_empty() => Some("default".to_string()),
        None if api_entries.len() == 1 => api_entries[0]
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string),
        None => None,
    };
    Ok(ProviderSnapshot {
        profiles,
        default_provider,
        listed_ids,
    })
}

fn parse_profile_fields(
    entry: &Map<String, Value>,
    parent: Option<&ProviderProfile>,
) -> Result<ProviderProfile, String> {
    let get_str = |key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let base_url = get_str("base_url")
        .or_else(|| parent.map(|profile| profile.base_url.clone()))
        .unwrap_or_else(|| DEFAULT_OPENAI_BASE_URL.to_string());
    let base_url = base_url.trim_end_matches('/').to_string();
    if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
        return Err(format!(
            "openai provider base_url 不是合法 HTTP 地址：{base_url}"
        ));
    }
    let api_format = match get_str("api_format") {
        Some(value) => value
            .parse::<ApiFormat>()
            .map_err(|error| format!("openai provider api_format 无效：{error}"))?,
        None => parent
            .map(|profile| profile.api_format)
            .unwrap_or(ApiFormat::ChatCompletions),
    };
    let api_key = get_str("api_key")
        .or_else(|| parent.map(|profile| profile.api_key.clone()))
        .unwrap_or_default();
    let organization =
        get_str("organization").or_else(|| parent.and_then(|profile| profile.organization.clone()));
    let project = get_str("project").or_else(|| parent.and_then(|profile| profile.project.clone()));
    let headers = match entry.get("headers") {
        Some(value) => parse_headers(value)?,
        None => parent
            .map(|profile| profile.headers.clone())
            .unwrap_or_default(),
    };
    let default_model = get_str("default_model")
        .or_else(|| parent.map(|profile| profile.default_model.clone()))
        .unwrap_or_else(|| DEFAULT_OPENAI_MODEL.to_string());
    let timeout_ms = entry
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .filter(|timeout| (1..=300_000).contains(timeout))
        .unwrap_or(DEFAULT_OPENAI_TIMEOUT_MS);
    let models = match entry.get("models") {
        None | Some(Value::Null) => parent
            .map(|profile| profile.models.clone())
            .unwrap_or_default(),
        Some(Value::Array(items)) => parse_manual_models(items)?,
        Some(_) => return Err("openai provider models 必须是数组".to_string()),
    };
    Ok(ProviderProfile {
        id: parent
            .map(|profile| profile.id.clone())
            .unwrap_or_else(|| "default".to_string()),
        api_format,
        base_url,
        api_key,
        organization,
        project,
        headers,
        default_model,
        timeout_ms,
        models,
    })
}

fn parse_headers(value: &Value) -> Result<Vec<(String, String)>, String> {
    let object = match value {
        Value::Object(object) => object.clone(),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(object)) => object,
            _ => return Err("openai provider headers 字符串必须是 JSON 对象".to_string()),
        },
        _ => return Err("openai provider headers 必须是对象或 JSON 字符串".to_string()),
    };
    let mut headers = Vec::new();
    for (name, value) in object {
        let Some(value) = value.as_str() else {
            return Err(format!("openai provider header {name} 的值必须是字符串"));
        };
        headers.push((name, value.to_string()));
    }
    Ok(headers)
}

fn parse_manual_models(items: &[Value]) -> Result<Vec<ManualModel>, String> {
    let mut models = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let root = item
            .as_object()
            .ok_or_else(|| format!("openai models[{index}] 必须是对象"))?;
        let id = root
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| format!("openai models[{index}] 缺少 id"))?
            .to_string();
        let effort_levels = match root.get("effort_levels") {
            None | Some(Value::Null) => None,
            Some(value) => Some(parse_string_list(
                value,
                &format!("models[{index}].effort_levels"),
            )?),
        };
        let default_effort = root
            .get("default_effort")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(default) = default_effort.as_deref() {
            let Some(levels) = effort_levels.as_ref() else {
                return Err(format!(
                    "openai models[{index}].default_effort 需要 effort_levels"
                ));
            };
            if !levels.iter().any(|level| level == default) {
                return Err(format!(
                    "openai models[{index}].default_effort 不在 effort_levels 中"
                ));
            }
        }
        models.push(ManualModel {
            id,
            name: root
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            context_window: positive_u64(root, "context_window", index)?,
            max_output_tokens: positive_u64(root, "max_output_tokens", index)?,
            input_modalities: match root.get("input_modalities") {
                None | Some(Value::Null) => None,
                Some(value) => Some(parse_string_list(
                    value,
                    &format!("models[{index}].input_modalities"),
                )?),
            },
            output_modalities: match root.get("output_modalities") {
                None | Some(Value::Null) => None,
                Some(value) => Some(parse_string_list(
                    value,
                    &format!("models[{index}].output_modalities"),
                )?),
            },
            effort_levels,
            default_effort,
            api_capabilities: root
                .get("api_capabilities")
                .filter(|value| value.is_object())
                .cloned(),
        });
    }
    Ok(models)
}

fn positive_u64(root: &Map<String, Value>, key: &str, index: usize) -> Result<Option<u64>, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match value.as_u64() {
            Some(number) if number > 0 => Ok(Some(number)),
            _ => Err(format!("openai models[{index}].{key} 必须是正整数")),
        },
    }
}

fn parse_string_list(value: &Value, path: &str) -> Result<Vec<String>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("openai {path} 必须是字符串数组"))?;
    let mut out = Vec::new();
    for item in items {
        let text = item
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("openai {path} 必须只包含非空字符串"))?;
        if !out.iter().any(|existing| existing == text) {
            out.push(text.to_string());
        }
    }
    if out.is_empty() {
        return Err(format!("openai {path} 不能为空"));
    }
    Ok(out)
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
        let config = OpenAiProviderConfig {
            api_format: ApiFormat::ChatCompletions,
            base_url: profile.base_url,
            api_key: profile.api_key,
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
