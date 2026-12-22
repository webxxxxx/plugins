//! openai 包配置：provider、模型元数据、推理档位映射与调用超时。
//!
//! 文件是 JSON。`headers` 接受对象或 JSON 对象字符串，因为宿主 config schema v2
//! 用单行文本框编辑它。每个 provider 的 `models` 是模型数组，可添加多个；每个
//! provider 必须恰好有一个模型标记 `default: true` 作为默认模型（调用未传
//! `model` 时和 Agent 新会话使用），`reasoning_efforts` 把会话可选档位映射成
//! 协议实际发送的参数值。

use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use svcd_llm::ApiFormat;

pub const ID: &str = "openai";
pub const DEFAULT_PROVIDER_ID: &str = "openai";
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_MODEL: &str = "gpt-4o-mini";
pub const DEFAULT_EMBEDDING_MODEL: &str = "text-embedding-3-small";
pub const DEFAULT_IMAGE_MODEL: &str = "gpt-image-1";
pub const DEFAULT_TIMEOUT_MS: u64 = 120_000;
pub const MAX_TIMEOUT_MS: u64 = 300_000;

const ALLOWED_KEYS: &[&str] = &["providers", "default_provider"];
const ALLOWED_PROVIDER_KEYS: &[&str] = &[
    "id",
    "name",
    "api_format",
    "base_url",
    "api_key",
    "organization",
    "project",
    "headers",
    "timeout_ms",
    "embedding_model",
    "image_model",
    "models",
];
const ALLOWED_MODEL_KEYS: &[&str] = &[
    "id",
    "default",
    "name",
    "context_window",
    "max_output_tokens",
    "input_modalities",
    "reasoning_efforts",
    "params",
    "api_capabilities",
];
const ALLOWED_EFFORT_KEYS: &[&str] = &["level", "value", "params"];
const MODALITIES: &[&str] = &["text", "image"];

/// provider id 的形状：小写字母数字开头，后面可以带 `_` `-`。
const ID_MAX: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub providers: Vec<Provider>,
    /// 没有传 `api` 时用哪个 provider；不设且只有一个 provider 时就用它。
    pub default_provider: Option<String>,
}

/// 一个模型档位与它在协议上发送的 API 参数值。`off` 的 `value` 可为空：
/// 空值表示不传推理参数；非 off 档位须给出非空参数值或非空 `params`。
#[derive(Debug, Clone, PartialEq)]
pub struct ReasoningEffort {
    pub level: String,
    pub value: String,
    /// 选中该档位时合并进请求体的额外顶层参数；键名任意。
    pub params: BTreeMap<String, Value>,
}

/// provider 配置的一个模型；`None` 字段沿用 `/models` 返回的元数据。
#[derive(Debug, Clone, PartialEq)]
pub struct ManualModel {
    pub id: String,
    /// 是否为该 provider 的默认模型；每个 provider 恰好一个模型为 true。
    pub default: bool,
    pub name: Option<String>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub input_modalities: Option<Vec<String>>,
    /// `None` 沿用 `/models` 的推理等级；`Some(vec![])` 显式关闭推理等级。
    pub reasoning_efforts: Option<Vec<ReasoningEffort>>,
    /// 始终合并进该模型请求体的额外顶层参数；键名任意。
    pub params: BTreeMap<String, Value>,
    pub api_capabilities: Option<Value>,
}

/// 一个 provider：连接信息与模型数组；`default_model` 为标记了 `default: true` 的模型 id。
#[derive(Debug, Clone, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: Option<String>,
    pub api_format: ApiFormat,
    pub base_url: String,
    pub api_key: String,
    pub organization: Option<String>,
    pub project: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub timeout_ms: u64,
    pub default_model: String,
    pub embedding_model: String,
    pub image_model: String,
    pub models: Vec<ManualModel>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            providers: vec![Provider::default_openai()],
            default_provider: Some(DEFAULT_PROVIDER_ID.to_string()),
        }
    }
}

impl Provider {
    fn default_openai() -> Self {
        Provider {
            id: DEFAULT_PROVIDER_ID.to_string(),
            name: None,
            api_format: ApiFormat::ChatCompletions,
            base_url: DEFAULT_BASE_URL.to_string(),
            api_key: String::new(),
            organization: None,
            project: None,
            headers: BTreeMap::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            default_model: DEFAULT_MODEL.to_string(),
            embedding_model: DEFAULT_EMBEDDING_MODEL.to_string(),
            image_model: DEFAULT_IMAGE_MODEL.to_string(),
            models: vec![ManualModel {
                id: DEFAULT_MODEL.to_string(),
                default: true,
                name: None,
                context_window: None,
                max_output_tokens: None,
                input_modalities: None,
                reasoning_efforts: None,
                params: BTreeMap::new(),
                api_capabilities: None,
            }],
        }
    }
}

impl Config {
    /// Read the active config. A missing file is not an error: the package is
    /// installed with a template, and a hand-run binary may not have one.
    pub fn load(path: Option<&Path>) -> Result<Config, String> {
        let Some(path) = path else {
            return Ok(Config::default());
        };
        match std::fs::read_to_string(path) {
            Ok(text) => {
                // 配置里可以写 `${secret:组.项}`：这里先换成明文，再按形状解析。
                let value = svcd_secret::expand_document(&text)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                parse_value(&value).map_err(|error| format!("{}: {error}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    pub fn summary(&self) -> String {
        let default = self
            .default_provider
            .as_deref()
            .unwrap_or("(single/implicit)");
        let providers: Vec<String> = self
            .providers
            .iter()
            .map(|provider| format!("{}:{}", provider.id, provider.models.len()))
            .collect();
        format!(
            "default_provider={default}; providers=[{}]",
            providers.join(", ")
        )
    }
}

/// Parse and shape-check a config document. The error names the key so
/// `--check-config` can hand the host one actionable line.
pub fn parse(text: &str) -> Result<Config, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    parse_value(&value)
}

pub fn parse_value(value: &Value) -> Result<Config, String> {
    let root = value
        .as_object()
        .ok_or_else(|| "the config root must be a JSON object".to_string())?;
    for key in root.keys() {
        if !ALLOWED_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "unknown key {key}; allowed keys: {}",
                ALLOWED_KEYS.join(", ")
            ));
        }
    }
    let providers = parse_providers(root.get("providers"))?;
    let default_provider = non_empty(optional_string(root, "default_provider")?);
    if let Some(id) = default_provider.as_deref() {
        if !providers.iter().any(|provider| provider.id == id) {
            let known: Vec<&str> = providers
                .iter()
                .map(|provider| provider.id.as_str())
                .collect();
            return Err(format!(
                "default_provider {id:?} is not one of providers: {}",
                if known.is_empty() {
                    "(providers 是空的)".to_string()
                } else {
                    known.join(", ")
                }
            ));
        }
    }
    Ok(Config {
        providers,
        default_provider,
    })
}

fn parse_providers(value: Option<&Value>) -> Result<Vec<Provider>, String> {
    let items = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err("providers must be an array".to_string()),
    };
    let mut providers = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let path = format!("providers[{index}]");
        let root = item
            .as_object()
            .ok_or_else(|| format!("{path} must be an object"))?;
        for key in root.keys() {
            if !ALLOWED_PROVIDER_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "{path}: unknown key {key}; allowed keys: {}",
                    ALLOWED_PROVIDER_KEYS.join(", ")
                ));
            }
        }
        let id = root
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if !valid_id(&id) {
            return Err(format!(
                "{path}.id must match [a-z0-9][a-z0-9_-]{{0,{}}}",
                ID_MAX - 1
            ));
        }
        if providers.iter().any(|entry: &Provider| entry.id == id) {
            return Err(format!("{path}.id {id:?} is duplicated"));
        }
        let base_url = required_base_url(root.get("base_url"), &format!("{path}.base_url"))?;
        let api_format =
            optional_api_format(root, "api_format", &path)?.unwrap_or(ApiFormat::ChatCompletions);
        let headers = match root.get("headers") {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(value) => parse_headers(value, &format!("{path}.headers"))?,
        };
        let models = parse_manual_models(root.get("models"), &format!("{path}.models"))?
            .unwrap_or_default();
        if models.is_empty() {
            return Err(format!(
                "{path}.models 至少包含一个模型，并恰好有一个模型设置 default: true"
            ));
        }
        let default_models: Vec<&str> = models
            .iter()
            .filter(|model| model.default)
            .map(|model| model.id.as_str())
            .collect();
        if default_models.len() != 1 {
            return Err(format!(
                "{path}.models 必须恰好有一个模型设置 default: true；当前 {} 个（{}）",
                default_models.len(),
                if default_models.is_empty() {
                    "没有默认模型".to_string()
                } else {
                    default_models.join(", ")
                }
            ));
        }
        let default_model = default_models[0].to_string();
        providers.push(Provider {
            id,
            name: non_empty(optional_string(root, "name")?),
            api_format,
            base_url,
            api_key: optional_string(root, "api_key")?.unwrap_or_default(),
            organization: non_empty(optional_string(root, "organization")?),
            project: non_empty(optional_string(root, "project")?),
            headers,
            timeout_ms: timeout(root.get("timeout_ms"), &format!("{path}.timeout_ms"))?,
            default_model,
            embedding_model: model_name(root, "embedding_model", DEFAULT_EMBEDDING_MODEL, &path)?,
            image_model: model_name(root, "image_model", DEFAULT_IMAGE_MODEL, &path)?,
            models,
        });
    }
    Ok(providers)
}

fn valid_id(id: &str) -> bool {
    if id.is_empty() || id.len() > ID_MAX {
        return false;
    }
    let mut chars = id.chars();
    let first = chars.next().unwrap_or(' ');
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
}

impl Config {
    /// 选出这次调用使用的 provider：`api` 指到哪个就用哪个；没给就按
    /// `default_provider`，没有默认但只有一个 provider 时用它，否则报错并列出可选 id。
    pub fn provider(&self, id: Option<&str>) -> Result<Provider, String> {
        let wanted = match id.map(str::trim).filter(|value| !value.is_empty()) {
            Some(id) => id.to_string(),
            None => match self.default_provider.as_deref() {
                Some(id) => id.to_string(),
                None if self.providers.len() == 1 => self.providers[0].id.clone(),
                None if self.providers.is_empty() => {
                    return Err("还没有配置 provider：请在配置的 providers 里添加一个".to_string())
                }
                None => {
                    let ids: Vec<&str> = self
                        .providers
                        .iter()
                        .map(|provider| provider.id.as_str())
                        .collect();
                    return Err(format!(
                        "配置了多个 provider，调用时要指定 api：{}；或者在配置里设 default_provider",
                        ids.join(", ")
                    ));
                }
            },
        };
        match self.providers.iter().find(|provider| provider.id == wanted) {
            Some(provider) => Ok(provider.clone()),
            None => {
                let ids: Vec<&str> = self
                    .providers
                    .iter()
                    .map(|provider| provider.id.as_str())
                    .collect();
                Err(format!(
                    "unknown api {wanted:?}; configured providers: {}",
                    if ids.is_empty() {
                        "(none)".to_string()
                    } else {
                        ids.join(", ")
                    }
                ))
            }
        }
    }
}

impl Provider {
    /// provider 的 key 优先；空时回退 `OPENAI_API_KEY`。错误里不回显任何 key。
    pub fn resolved_api_key(&self) -> Result<String, String> {
        let from_config = self.api_key.trim();
        if !from_config.is_empty() {
            return Ok(from_config.to_string());
        }
        match env::var("OPENAI_API_KEY") {
            Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_string()),
            _ => Err(
                "no API key: set providers[].api_key (or config.api_key) or the OPENAI_API_KEY environment variable"
                    .to_string(),
            ),
        }
    }
}

fn optional_string(root: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn optional_api_format(
    root: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<ApiFormat>, String> {
    match optional_string(root, key)? {
        None => Ok(None),
        Some(value) if value.trim().is_empty() => Ok(None),
        Some(value) => value
            .parse::<ApiFormat>()
            .map(Some)
            .map_err(|error| format!("{path}.{key}: {error}")),
    }
}

fn optional_string_list(value: Option<&Value>, path: &str) -> Result<Option<Vec<String>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let items = value
        .as_array()
        .ok_or_else(|| format!("{path} must be an array of strings"))?;
    let mut out = Vec::new();
    for item in items {
        let item = item
            .as_str()
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .ok_or_else(|| format!("{path} must contain non-empty strings"))?;
        if !out.iter().any(|existing| existing == item) {
            out.push(item.to_string());
        }
    }
    Ok(Some(out))
}

fn parse_manual_models(
    value: Option<&Value>,
    path: &str,
) -> Result<Option<Vec<ManualModel>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let items = value
        .as_array()
        .ok_or_else(|| format!("{path} must be an array"))?;
    let mut models: Vec<ManualModel> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{path}[{index}]");
        let root = item
            .as_object()
            .ok_or_else(|| format!("{item_path} must be an object"))?;
        for key in root.keys() {
            if !ALLOWED_MODEL_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "{item_path}: unknown key {key}; allowed keys: {}",
                    ALLOWED_MODEL_KEYS.join(", ")
                ));
            }
        }
        let id = root
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| format!("{item_path}.id must be a non-empty string"))?
            .to_string();
        if models.iter().any(|model| model.id == id) {
            return Err(format!("{item_path}.id {id:?} is duplicated"));
        }
        let modalities = optional_string_list(
            root.get("input_modalities"),
            &format!("{item_path}.input_modalities"),
        )?;
        if let Some(modalities) = &modalities {
            if modalities.is_empty() {
                return Err(format!("{item_path}.input_modalities must not be empty"));
            }
            for modality in modalities {
                if !MODALITIES.contains(&modality.as_str()) {
                    return Err(format!(
                        "{item_path}.input_modalities 只接受 {}：收到 {modality:?}",
                        MODALITIES.join(", ")
                    ));
                }
            }
        }
        let is_default = match root.get("default") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err(format!("{item_path}.default must be a boolean")),
        };
        models.push(ManualModel {
            id,
            default: is_default,
            name: non_empty(optional_string(root, "name")?),
            context_window: optional_u64_field(root, "context_window", &item_path)?,
            max_output_tokens: optional_u64_field(root, "max_output_tokens", &item_path)?,
            input_modalities: modalities,
            reasoning_efforts: parse_reasoning_efforts(
                root.get("reasoning_efforts"),
                &format!("{item_path}.reasoning_efforts"),
            )?,
            params: parse_params(root.get("params"), &format!("{item_path}.params"))?,
            api_capabilities: parse_api_capabilities(
                root.get("api_capabilities"),
                &format!("{item_path}.api_capabilities"),
            )?,
        });
    }
    Ok(Some(models))
}

fn parse_reasoning_efforts(
    value: Option<&Value>,
    path: &str,
) -> Result<Option<Vec<ReasoningEffort>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let items = value
        .as_array()
        .ok_or_else(|| format!("{path} must be an array"))?;
    let mut efforts: Vec<ReasoningEffort> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{path}[{index}]");
        let root = item
            .as_object()
            .ok_or_else(|| format!("{item_path} must be an object"))?;
        for key in root.keys() {
            if !ALLOWED_EFFORT_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "{item_path}: unknown key {key}; allowed keys: {}",
                    ALLOWED_EFFORT_KEYS.join(", ")
                ));
            }
        }
        let level = root
            .get("level")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|level| !level.is_empty())
            .ok_or_else(|| format!("{item_path}.level must be a non-empty string"))?;
        if efforts.iter().any(|entry| entry.level == level) {
            return Err(format!("{item_path}.level {level:?} is duplicated"));
        }
        let effort_value = match root.get("value") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.trim().to_string(),
            Some(_) => return Err(format!("{item_path}.value must be a string")),
        };
        let params = parse_params(root.get("params"), &format!("{item_path}.params"))?;
        if level != "off" && effort_value.is_empty() && params.is_empty() {
            return Err(format!(
                "{item_path}.value 不能为空：只有 off 可以留空；非 off 档位需填写 value 或 params"
            ));
        }
        efforts.push(ReasoningEffort {
            level: level.to_string(),
            value: effort_value,
            params,
        });
    }
    if !efforts.is_empty() && !efforts.iter().any(|entry| entry.level != "off") {
        return Err(format!(
            "{path} 至少要有一个 off 以外的档位；不需要推理请设为空数组"
        ));
    }
    Ok(Some(efforts))
}

fn parse_params(value: Option<&Value>, path: &str) -> Result<BTreeMap<String, Value>, String> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let object = match value {
        Value::Object(object) => object.clone(),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(object)) => object,
            Ok(_) => return Err(format!("{path}: must be a JSON object")),
            Err(error) => return Err(format!("{path}: invalid JSON object: {error}")),
        },
        _ => return Err(format!("{path}: must be an object or a JSON object string")),
    };
    let mut params = BTreeMap::new();
    for (key, value) in object {
        if key.trim().is_empty() {
            return Err(format!("{path}: parameter name must not be empty"));
        }
        params.insert(key, value);
    }
    Ok(params)
}

fn parse_api_capabilities(value: Option<&Value>, path: &str) -> Result<Option<Value>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let object = match value {
        Value::Object(object) => object.clone(),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(object)) => object,
            Ok(_) => return Err(format!("{path}: must be a JSON object")),
            Err(error) => return Err(format!("{path}: invalid JSON object: {error}")),
        },
        _ => return Err(format!("{path}: must be an object or a JSON object string")),
    };
    Ok(Some(Value::Object(object)))
}

fn optional_u64_field(
    root: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<u64>, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match value.as_u64() {
            Some(number) if number > 0 => Ok(Some(number)),
            _ => Err(format!("{path}.{key} must be a positive integer")),
        },
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn required_base_url(value: Option<&Value>, path: &str) -> Result<String, String> {
    let raw = value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{path} must be a non-empty string"))?;
    normalize_base_url(raw).map_err(|error| format!("{path}: {error}"))
}

fn normalize_base_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if !(raw.starts_with("http://") || raw.starts_with("https://")) {
        return Err(format!(
            "base_url must start with http:// or https://: {raw}"
        ));
    }
    let trimmed = raw.trim_end_matches('/');
    if trimmed == "http://" || trimmed == "https://" {
        return Err("base_url has no host".to_string());
    }
    Ok(trimmed.to_string())
}

fn model_name(
    root: &Map<String, Value>,
    key: &str,
    default: &str,
    path: &str,
) -> Result<String, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.trim().to_string()),
        Some(Value::String(_)) => Err(format!("{path}.{key} must not be empty")),
        Some(_) => Err(format!("{path}.{key} must be a string")),
    }
}

fn timeout(value: Option<&Value>, path: &str) -> Result<u64, String> {
    let Some(value) = value else {
        return Ok(DEFAULT_TIMEOUT_MS);
    };
    if value.is_null() {
        return Ok(DEFAULT_TIMEOUT_MS);
    }
    let ms = value
        .as_u64()
        .ok_or_else(|| format!("{path} must be a positive integer"))?;
    if !(1..=MAX_TIMEOUT_MS).contains(&ms) {
        return Err(format!("{path} must be between 1 and {MAX_TIMEOUT_MS}"));
    }
    Ok(ms)
}

fn parse_headers(value: &Value, path: &str) -> Result<BTreeMap<String, String>, String> {
    let object = match value {
        Value::Object(object) => object.clone(),
        // The config form stores the object as one text field.
        Value::String(text) => {
            let parsed: Value = serde_json::from_str(text)
                .map_err(|error| format!("{path}: invalid JSON object: {error}"))?;
            match parsed {
                Value::Object(object) => object,
                _ => return Err(format!("{path}: must be a JSON object")),
            }
        }
        _ => return Err(format!("{path}: must be an object or a JSON object string")),
    };
    let mut headers = BTreeMap::new();
    for (name, value) in object {
        let name = name.trim();
        if name.is_empty() {
            return Err(format!("{path}: header names must not be empty"));
        }
        if name.contains([' ', '\t', ':', '\r', '\n']) {
            return Err(format!("{path}: invalid header name {name:?}"));
        }
        let value = value
            .as_str()
            .ok_or_else(|| format!("{path}.{name}: header values must be strings"))?;
        if value.contains(['\r', '\n']) {
            return Err(format!(
                "{path}.{name}: header values must not contain newlines"
            ));
        }
        headers.insert(name.to_string(), value.to_string());
    }
    Ok(headers)
}

/// The active file for a normal (non-check) call.
///
/// `SVCD_CONFIG` wins when present. Otherwise a packaged binary lives at
/// `<install>/<version>/payload/bin/openai`, so `<install>` is three parents up
/// and its `config` is the active file; the host's `SVCD_PLUGIN_DIR` /
/// `SVCD_DATA_DIR` fallbacks keep a hand-run binary usable.
pub fn config_path() -> Option<PathBuf> {
    if let Some(path) = env_path("SVCD_CONFIG") {
        return Some(path);
    }
    if let Some(root) = install_root() {
        return Some(root.join("config"));
    }
    if let Some(dir) = env_path("SVCD_PLUGIN_DIR") {
        return Some(dir.join("config"));
    }
    if let Some(dir) = env_path("SVCD_DATA_DIR") {
        return Some(dir.join("cores").join(ID).join("config"));
    }
    Some(PathBuf::from("config"))
}

fn env_path(key: &str) -> Option<PathBuf> {
    env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn install_root() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let root = exe.parent()?.parent()?.parent()?.parent()?;
    root.join("config").is_file().then(|| root.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(value: Value) -> Result<Config, String> {
        parse(&value.to_string())
    }

    fn provider(id: &str) -> Value {
        json!({
            "id": id,
            "base_url": "https://example.com/v1",
            "models": [{"id": "gpt-4o-mini", "default": true}]
        })
    }

    #[test]
    fn the_template_parses() {
        let text = include_str!("../package/config/config.json");
        let config = parse(text).expect("template");
        assert_eq!(config.providers.len(), 1);
        let provider = &config.providers[0];
        assert_eq!(provider.id, DEFAULT_PROVIDER_ID);
        assert_eq!(provider.base_url, DEFAULT_BASE_URL);
        assert_eq!(provider.default_model, DEFAULT_MODEL);
        assert_eq!(provider.models[0].id, DEFAULT_MODEL);
        assert!(provider.models[0].default);
        assert_eq!(provider.models[0].context_window, Some(128_000));
        assert_eq!(provider.models[0].max_output_tokens, Some(16_384));
        assert_eq!(provider.embedding_model, DEFAULT_EMBEDDING_MODEL);
        assert_eq!(provider.timeout_ms, DEFAULT_TIMEOUT_MS);
        assert!(provider.api_key.is_empty());
        assert_eq!(
            config.default_provider.as_deref(),
            Some(DEFAULT_PROVIDER_ID)
        );
    }

    #[test]
    fn an_empty_document_has_no_providers() {
        let config = parsed(json!({})).expect("empty config");
        assert!(config.providers.is_empty());
        assert!(config.default_provider.is_none());
        assert!(config.provider(None).is_err());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let error = parsed(json!({"api_kye": "x"})).expect_err("typo");
        assert!(error.contains("unknown key api_kye"), "{error}");
        assert!(error.contains("providers"), "{error}");
        let error = parsed(
            json!({"providers": [{"id": "a", "base_url": "https://x/v1", "base_urll": "x"}]}),
        )
        .expect_err("provider typo");
        assert!(error.contains("unknown key base_urll"), "{error}");
    }

    #[test]
    fn provider_base_url_is_required_and_keeps_no_trailing_slash() {
        let config =
            parsed(json!({"providers": [{"id": "p", "base_url": "https://example.com/v1/",
                 "models": [{"id": "m", "default": true}]}]}))
                .expect("url");
        assert_eq!(
            config.provider(Some("p")).expect("p").base_url,
            "https://example.com/v1"
        );

        let missing = parsed(json!({"providers": [{"id": "p", "models": [{"id": "m", "default": true}]}]}))
            .expect_err("missing url");
        assert!(missing.contains("base_url"), "{missing}");
        let error = parsed(json!({"providers": [{"id": "p", "base_url": "example.com",
            "models": [{"id": "m", "default": true}]}]}))
        .expect_err("scheme");
        assert!(error.contains("http://"), "{error}");
    }

    #[test]
    fn timeout_is_bounded() {
        let provider = json!({"id": "p", "base_url": "https://example.com/v1",
            "models": [{"id": "m", "default": true}]});
        let mut min = provider.clone();
        min["timeout_ms"] = json!(1);
        let config = parsed(json!({"providers": [min]})).expect("min");
        assert_eq!(config.provider(Some("p")).expect("p").timeout_ms, 1);
        let mut zero = provider.clone();
        zero["timeout_ms"] = json!(0);
        let error = parsed(json!({"providers": [zero]})).expect_err("zero");
        assert!(error.contains("between 1"), "{error}");
        let mut too_large = provider;
        too_large["timeout_ms"] = json!(MAX_TIMEOUT_MS + 1);
        let error = parsed(json!({"providers": [too_large]})).expect_err("max");
        assert!(error.contains("between 1"), "{error}");
    }

    #[test]
    fn models_array_is_required_and_requires_exactly_one_default() {
        let error = parsed(json!({"providers": [{"id": "p", "base_url": "https://x/v1"}]}))
            .expect_err("missing models");
        assert!(error.contains("models"), "{error}");
        let error = parsed(json!({"providers": [{"id": "p", "base_url": "https://x/v1",
            "models": []}]}))
        .expect_err("empty models");
        assert!(error.contains("至少包含一个模型"), "{error}");
        let error = parsed(json!({"providers": [{"id": "p", "base_url": "https://x/v1",
            "default_model": "m", "models": [{"id": "m", "default": true}]}]}))
        .expect_err("old default_model key");
        assert!(error.contains("unknown key default_model"), "{error}");
        let error = parsed(json!({"providers": [{"id": "p", "base_url": "https://x/v1",
            "models": [{"id": "first"}, {"id": "second"}]}]}))
        .expect_err("no default");
        assert!(error.contains("恰好有一个模型设置 default: true"), "{error}");
        let error = parsed(json!({"providers": [{"id": "p", "base_url": "https://x/v1",
            "models": [{"id": "first", "default": true}, {"id": "second", "default": true}]}]}))
        .expect_err("two defaults");
        assert!(error.contains("恰好有一个模型设置 default: true"), "{error}");
        let error = parsed(json!({"providers": [{"id": "p", "base_url": "https://x/v1",
            "models": [{"id": "first", "default": "yes"}]}]}))
        .expect_err("default must be bool");
        assert!(error.contains("default must be a boolean"), "{error}");
        let config = parsed(json!({"providers": [{"id": "p", "base_url": "https://x/v1",
            "models": [{"id": "first"}, {"id": "second", "default": true}]}]}))
        .expect("models array");
        assert_eq!(config.providers[0].default_model, "second");
        assert_eq!(config.providers[0].models.len(), 2);
        assert!(!config.providers[0].models[0].default);
        assert!(config.providers[0].models[1].default);
    }

    fn two_providers() -> Config {
        parsed(json!({
            "providers": [
                {"id": "ds", "base_url": "https://a.example/v1", "api_key": "sk-a",
                 "api_format": "anthropic_messages",
                 "models": [{"id": "a-model", "default": true, "context_window": 131072}]},
                {"id": "oai", "base_url": "https://b.example/v1/", "api_key": "sk-b", "image_model": "b-image",
                 "models": [{"id": "b-model", "default": true}]}
            ]
        }))
        .expect("config")
    }

    #[test]
    fn a_provider_id_selects_that_entry() {
        let config = two_providers();
        let b = config.provider(Some("oai")).expect("b");
        assert_eq!(b.id, "oai");
        assert_eq!(b.base_url, "https://b.example/v1", "trailing slash trimmed");
        assert_eq!(b.api_key, "sk-b");
        assert_eq!(b.image_model, "b-image");
        assert_eq!(b.default_model, "b-model");

        let a = config.provider(Some("ds")).expect("a");
        assert_eq!(a.api_format, ApiFormat::AnthropicMessages);
        assert_eq!(a.default_model, "a-model");
        assert_eq!(a.models.len(), 1);
        assert_eq!(a.models[0].context_window, Some(131_072));
    }

    #[test]
    fn an_unknown_api_id_names_the_configured_ones() {
        let error = two_providers().provider(Some("nope")).expect_err("unknown");
        assert!(error.contains("unknown api"), "{error}");
        assert!(error.contains("ds, oai"), "{error}");
    }

    #[test]
    fn several_providers_without_default_provider_ask_for_one() {
        let error = two_providers().provider(None).expect_err("ambiguous");
        assert!(error.contains("default_provider"), "{error}");
        assert!(error.contains("ds, oai"), "{error}");
    }

    #[test]
    fn default_provider_is_used_when_the_call_omits_it() {
        let config = parsed(json!({
            "default_provider": "ds",
            "providers": [provider("ds"), provider("oai")]
        }))
        .expect("config");
        assert_eq!(config.provider(None).expect("default").id, "ds");
    }

    #[test]
    fn a_single_provider_is_used_when_no_default_is_set() {
        let config = parsed(json!({"providers": [provider("only")]})).expect("config");
        let provider = config.provider(None).expect("single");
        assert_eq!(provider.id, "only");
        assert_eq!(provider.base_url, "https://example.com/v1");
    }

    #[test]
    fn provider_ids_must_be_unique_and_well_formed() {
        let duplicate =
            parsed(json!({"providers": [provider("a"), provider("a")]})).expect_err("duplicate");
        assert!(duplicate.contains("duplicated"), "{duplicate}");

        let bad = parsed(json!({"providers": [provider("Bad Id")]})).expect_err("bad id");
        assert!(bad.contains("must match"), "{bad}");
    }

    #[test]
    fn default_provider_must_point_at_an_entry() {
        let error = parsed(json!({
            "default_provider": "missing",
            "providers": [provider("a")]
        }))
        .expect_err("dangling");
        assert!(error.contains("default_provider"), "{error}");
        assert!(error.contains("missing"), "{error}");
    }

    #[test]
    fn headers_accept_an_object_or_the_form_text() {
        let object = parsed(json!({"providers": [
            {"id": "p", "base_url": "https://x/v1", "headers": {"X-Test": "a"},
             "models": [{"id": "m", "default": true}]}
        ]}))
        .expect("object");
        assert_eq!(
            object.providers[0]
                .headers
                .get("X-Test")
                .map(String::as_str),
            Some("a")
        );

        let text = parsed(json!({"providers": [
            {"id": "p", "base_url": "https://x/v1", "headers": "{\"X-Test\":\"b\"}",
             "models": [{"id": "m", "default": true}]}
        ]}))
        .expect("text");
        assert_eq!(
            text.providers[0].headers.get("X-Test").map(String::as_str),
            Some("b")
        );

        let error = parsed(json!({"providers": [
            {"id": "p", "base_url": "https://x/v1", "headers": {"X-Test": 1},
             "models": [{"id": "m", "default": true}]}
        ]}))
        .expect_err("value");
        assert!(error.contains("strings"), "{error}");
    }

    #[test]
    fn provider_api_format_and_models_parse() {
        let config = parsed(json!({
            "providers": [
                {"id": "ds", "base_url": "https://api.deepseek.com/anthropic", "api_format": "anthropic_messages",
                 "models": [
                    {"id": "deepseek-flash", "default": true, "name": "Flash", "context_window": 1048576,
                     "max_output_tokens": 131072, "input_modalities": ["text", "image"],
                     "reasoning_efforts": [
                        {"level": "off", "value": ""},
                        {"level": "low", "value": "low"},
                        {"level": "high", "value": "high"},
                        {"level": "max", "value": "max"}
                     ]}
                 ]},
                {"id": "other", "base_url": "https://x.example/v1", "api_format": "responses",
                 "models": [{"id": "manual-model", "default": true, "reasoning_efforts": [{"level": "low", "value": "L"}]}]}
            ]
        }))
        .expect("config");
        let ds = config.provider(Some("ds")).expect("ds");
        assert_eq!(ds.api_format, ApiFormat::AnthropicMessages);
        let model = &ds.models[0];
        assert_eq!(model.context_window, Some(1_048_576));
        assert_eq!(model.max_output_tokens, Some(131_072));
        assert_eq!(
            model.input_modalities.as_deref(),
            Some(&["text".to_string(), "image".to_string()][..])
        );
        let efforts = model.reasoning_efforts.as_ref().expect("efforts");
        assert_eq!(efforts.len(), 4);
        assert_eq!(efforts[0].level, "off");
        assert_eq!(efforts[0].value, "");
        assert_eq!(efforts[3].value, "max");
        let other = config.provider(Some("other")).expect("other");
        assert_eq!(other.api_format, ApiFormat::Responses);
        assert_eq!(other.models[0].id, "manual-model");
    }

    #[test]
    fn reasoning_efforts_validate_levels_and_values() {
        let unknown_key = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "effrot_levels": ["low"]}]
        }]}))
        .expect_err("unknown");
        assert!(
            unknown_key.contains("unknown key effrot_levels"),
            "{unknown_key}"
        );

        let empty_level = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "reasoning_efforts": [{"level": "", "value": "x"}]}]
        }]}))
        .expect_err("empty level");
        assert!(empty_level.contains("non-empty string"), "{empty_level}");

        let custom = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "reasoning_efforts": [{"level": "turbo", "value": "x"}]}]
        }]}))
        .expect("custom level is editable");
        assert_eq!(
            custom.providers[0].models[0]
                .reasoning_efforts
                .as_ref()
                .expect("efforts")[0]
                .level,
            "turbo"
        );

        let empty_value = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "reasoning_efforts": [{"level": "high", "value": ""}]}]
        }]}))
        .expect_err("empty high");
        assert!(empty_value.contains("只有 off"), "{empty_value}");

        let duplicate = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "reasoning_efforts": [
                {"level": "low", "value": "low"}, {"level": "low", "value": "L"}
            ]}]
        }]}))
        .expect_err("duplicate level");
        assert!(duplicate.contains("duplicated"), "{duplicate}");

        let only_off = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "reasoning_efforts": [{"level": "off", "value": ""}]}]
        }]}))
        .expect_err("only off");
        assert!(only_off.contains("off 以外"), "{only_off}");

        let disabled = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "reasoning_efforts": []}]
        }]}))
        .expect("empty efforts disables reasoning");
        assert_eq!(
            disabled.providers[0].models[0].reasoning_efforts,
            Some(vec![])
        );
    }

    #[test]
    fn model_and_effort_params_accept_objects_or_json_text() {
        let config = parsed(json!({"providers": [{
            "id": "qwen", "base_url": "https://example.com/v1",
            "models": [{
                "id": "qwen-plus", "default": true,
                "params": {"enable_thinking": true, "thinking_budget": 4096},
                "reasoning_efforts": [
                    {"level": "off", "value": "", "params": {"enable_thinking": false}},
                    {"level": "high", "value": "", "params": "{\"enable_thinking\":true,\"thinking_budget\":8192}"}
                ]
            }]
        }]}))
        .expect("params config");
        let model = &config.providers[0].models[0];
        assert_eq!(model.params["enable_thinking"], true);
        assert_eq!(model.params["thinking_budget"], 4096);
        let efforts = model.reasoning_efforts.as_ref().expect("efforts");
        assert_eq!(efforts[1].value, "");
        assert_eq!(efforts[1].params["thinking_budget"], 8192);

        let bad = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "params": ["enable_thinking"]}]
        }]}))
        .expect_err("params array");
        assert!(bad.contains("params"), "{bad}");

        let empty = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "reasoning_efforts": [
                {"level": "high", "value": ""}
            ]}]
        }]}))
        .expect_err("empty value without params");
        assert!(empty.contains("params"), "{empty}");
    }

    #[test]
    fn manual_model_shape_is_validated() {
        let unknown = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "output_modalities": ["text"]}]
        }]}))
        .expect_err("unknown");
        assert!(
            unknown.contains("unknown key output_modalities"),
            "{unknown}"
        );

        let duplicate = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true}, {"id": "m"}]
        }]}))
        .expect_err("duplicate");
        assert!(duplicate.contains("duplicated"), "{duplicate}");

        let bad_format = parsed(json!({"providers": [
            {"id": "p", "base_url": "https://x/v1", "api_format": "unknown"}
        ]}))
        .expect_err("format");
        assert!(bad_format.contains("api_format"), "{bad_format}");

        let bad_modality = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "input_modalities": ["audio"]}]
        }]}))
        .expect_err("modality");
        assert!(bad_modality.contains("text, image"), "{bad_modality}");
    }

    #[test]
    fn api_key_falls_back_to_the_environment_only_when_config_is_empty() {
        // Do not mutate the process environment here: tests run in parallel and
        // the resolution rule is a pure read of the config first.
        let mut config = Config::default();
        config.providers[0].api_key = "config-key".to_string();
        assert_eq!(
            config.providers[0].resolved_api_key().expect("config"),
            "config-key"
        );
    }

    #[test]
    fn api_capabilities_accept_object_or_json_text() {
        let object = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "api_capabilities": {"responses": {"tool_search": true}}}]
        }]}))
        .expect("object");
        assert_eq!(
            object.providers[0].models[0]
                .api_capabilities
                .as_ref()
                .expect("caps")["responses"]["tool_search"],
            true
        );
        let text = parsed(json!({"providers": [{
            "id": "p", "base_url": "https://x/v1",
            "models": [{"id": "m", "default": true, "api_capabilities": "{\"responses\":{\"tool_search\":true}}"}]
        }]}))
        .expect("text");
        assert_eq!(
            text.providers[0].models[0]
                .api_capabilities
                .as_ref()
                .expect("caps")["responses"]["tool_search"],
            true
        );
    }
}
