//! openai provider 配置快照解析。
//!
//! 配置形状以 openai core 的 configCheck 为准；这里读取 provider、模型与
//! 推理档位映射，供 Agent 的目录、路由与会话选择使用。

use agent_core::ApiFormat;
use serde_json::{Map, Value};

use super::providers::{
    ManualModel, ProviderProfile, ReasoningEffort, DEFAULT_OPENAI_TIMEOUT_MS,
};

#[derive(Debug, Clone)]
pub(super) struct ProviderSnapshot {
    pub profiles: Vec<ProviderProfile>,
    pub default_provider: Option<String>,
    pub listed_ids: Vec<String>,
}

pub(super) fn parse_snapshot(value: &Value) -> Result<ProviderSnapshot, String> {
    let root = value
        .as_object()
        .ok_or_else(|| "openai 配置根必须是 JSON 对象".to_string())?;
    let entries = match root.get("providers") {
        Some(Value::Array(items)) => items,
        Some(_) => return Err("openai 配置 providers 必须是数组".to_string()),
        None => return Err("openai 配置缺少 providers 数组".to_string()),
    };
    let mut profiles: Vec<ProviderProfile> = Vec::with_capacity(entries.len());
    for item in entries {
        let entry = item
            .as_object()
            .ok_or_else(|| "openai 配置 providers 项必须是对象".to_string())?;
        let profile = parse_profile_fields(entry)?;
        if profiles.iter().any(|existing| existing.id == profile.id) {
            return Err(format!("openai 配置 provider id 重复：{}", profile.id));
        }
        profiles.push(profile);
    }
    let default_provider = match root.get("default_provider") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => {
            let id = id.trim();
            if id.is_empty() {
                None
            } else if profiles.iter().any(|profile| profile.id == id) {
                Some(id.to_string())
            } else {
                return Err(format!(
                    "openai 配置 default_provider 指向不存在的 provider：{id}"
                ));
            }
        }
        Some(_) => return Err("openai 配置 default_provider 必须是字符串".to_string()),
    };
    let listed_ids: Vec<String> = profiles
        .iter()
        .filter(|profile| {
            profile.resolved_api_key().is_some()
                || !profile.models.is_empty()
                || profiles.len() == 1
                || default_provider.as_deref() == Some(profile.id.as_str())
        })
        .map(|profile| profile.id.clone())
        .collect();
    Ok(ProviderSnapshot {
        profiles,
        default_provider,
        listed_ids,
    })
}

fn parse_profile_fields(entry: &Map<String, Value>) -> Result<ProviderProfile, String> {
    let get_str = |key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let id = get_str("id").ok_or_else(|| "openai 配置 provider 缺少 id".to_string())?;
    let base_url = get_str("base_url")
        .ok_or_else(|| format!("openai provider {id} 缺少 base_url"))?
        .trim_end_matches('/')
        .to_string();
    if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
        return Err(format!(
            "openai provider {id} base_url 不是合法 HTTP 地址：{base_url}"
        ));
    }
    let api_format = match get_str("api_format") {
        Some(value) => value
            .parse::<ApiFormat>()
            .map_err(|error| format!("openai provider {id} api_format 无效：{error}"))?,
        None => ApiFormat::ChatCompletions,
    };
    let api_key = get_str("api_key").unwrap_or_default();
    let organization = get_str("organization");
    let project = get_str("project");
    let headers = match entry.get("headers") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => parse_headers(value)?,
    };
    let name = get_str("name");
    let timeout_ms = entry
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .filter(|timeout| (1..=300_000).contains(timeout))
        .unwrap_or(DEFAULT_OPENAI_TIMEOUT_MS);
    let models = match entry.get("models") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => parse_manual_models(items)?,
        Some(_) => return Err("openai provider models 必须是数组".to_string()),
    };
    if models.is_empty() {
        return Err(format!(
            "openai provider {id} 的 models 至少包含一个模型，并恰好有一个模型设置 default: true"
        ));
    }
    let default_models: Vec<&ManualModel> = models.iter().filter(|model| model.default).collect();
    if default_models.len() != 1 {
        return Err(format!(
            "openai provider {id} 的 models 必须恰好有一个模型设置 default: true；当前 {} 个（{}）",
            default_models.len(),
            if default_models.is_empty() {
                "没有默认模型".to_string()
            } else {
                default_models
                    .iter()
                    .map(|model| model.id.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            }
        ));
    }
    let default_model = default_models[0].id.clone();
    Ok(ProviderProfile {
        id,
        name,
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
    let mut models: Vec<ManualModel> = Vec::new();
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
        if models.iter().any(|model| model.id == id) {
            return Err(format!("openai models[{index}].id 重复：{id}"));
        }
        let input_modalities = match root.get("input_modalities") {
            None | Some(Value::Null) => None,
            Some(value) => Some(parse_string_list(
                value,
                &format!("models[{index}].input_modalities"),
            )?),
        };
        let reasoning_efforts = match root.get("reasoning_efforts") {
            None | Some(Value::Null) => None,
            Some(value) => Some(parse_reasoning_efforts(
                value,
                &format!("models[{index}].reasoning_efforts"),
            )?),
        };
        let api_capabilities = match root.get("api_capabilities") {
            None | Some(Value::Null) => None,
            Some(Value::Object(object)) => Some(Value::Object(object.clone())),
            Some(Value::String(text)) => match serde_json::from_str::<Value>(text) {
                Ok(Value::Object(object)) => Some(Value::Object(object)),
                _ => {
                    return Err(format!(
                        "openai models[{index}].api_capabilities 字符串必须是 JSON 对象"
                    ))
                }
            },
            Some(_) => {
                return Err(format!(
                    "openai models[{index}].api_capabilities 必须是对象或 JSON 字符串"
                ))
            }
        };
        let is_default = match root.get("default") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err(format!("openai models[{index}].default 必须是布尔值")),
        };
        models.push(ManualModel {
            id,
            default: is_default,
            name: root
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            context_window: positive_u64(root, "context_window", index)?,
            max_output_tokens: positive_u64(root, "max_output_tokens", index)?,
            input_modalities,
            reasoning_efforts,
            params: parse_params(root.get("params"), &format!("models[{index}].params"))?,
            api_capabilities,
        });
    }
    Ok(models)
}

fn parse_params(value: Option<&Value>, path: &str) -> Result<Map<String, Value>, String> {
    let Some(value) = value else {
        return Ok(Map::new());
    };
    if value.is_null() {
        return Ok(Map::new());
    }
    let object = match value {
        Value::Object(object) => object.clone(),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(object)) => object,
            Ok(_) => return Err(format!("openai {path} 必须是 JSON 对象")),
            Err(error) => return Err(format!("openai {path} 不是合法 JSON 对象：{error}")),
        },
        _ => return Err(format!("openai {path} 必须是对象或 JSON 字符串")),
    };
    if object.keys().any(|key| key.trim().is_empty()) {
        return Err(format!("openai {path} 的参数名不能为空"));
    }
    Ok(object)
}

fn parse_reasoning_efforts(value: &Value, path: &str) -> Result<Vec<ReasoningEffort>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| format!("openai {path} 必须是数组"))?;
    let mut efforts: Vec<ReasoningEffort> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let root = item
            .as_object()
            .ok_or_else(|| format!("openai {path}[{index}] 必须是对象"))?;
        let level = root
            .get("level")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|level| !level.is_empty())
            .ok_or_else(|| format!("openai {path}[{index}].level 必须是非空字符串"))?
            .to_string();
        if efforts.iter().any(|effort| effort.level == level) {
            return Err(format!("openai {path}[{index}].level 重复：{level}"));
        }
        let effort_value = match root.get("value") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.trim().to_string(),
            Some(_) => return Err(format!("openai {path}[{index}].value 必须是字符串")),
        };
        let params = parse_params(root.get("params"), &format!("{path}[{index}].params"))?;
        if level != "off" && effort_value.is_empty() && params.is_empty() {
            return Err(format!(
                "openai {path}[{index}].value 不能为空：只有 off 可以留空；非 off 档位需填写 value 或 params"
            ));
        }
        efforts.push(ReasoningEffort {
            level,
            value: effort_value,
            params,
        });
    }
    if !efforts.is_empty() && !efforts.iter().any(|effort| effort.level != "off") {
        return Err(format!(
            "openai {path} 至少要有一个 off 以外的档位；不提供推理请设为空数组"
        ));
    }
    Ok(efforts)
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
    for modality in &out {
        if !matches!(modality.as_str(), "text" | "image") {
            return Err(format!("openai {path} 只接受 text、image：收到 {modality}"));
        }
    }
    Ok(out)
}
