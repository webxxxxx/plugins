//! The package config: credentials, endpoint, models and call timeout.
//!
//! The file is JSON. `headers` is either an object or a JSON object string,
//! because the host's config schema v2 renders it as one text field.

use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const ID: &str = "openai";
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_MODEL: &str = "gpt-4o-mini";
pub const DEFAULT_EMBEDDING_MODEL: &str = "text-embedding-3-small";
pub const DEFAULT_IMAGE_MODEL: &str = "gpt-image-1";
pub const DEFAULT_TIMEOUT_MS: u64 = 120_000;
pub const MAX_TIMEOUT_MS: u64 = 300_000;

const ALLOWED_KEYS: &[&str] = &[
    "api_key",
    "base_url",
    "organization",
    "project",
    "default_model",
    "embedding_model",
    "image_model",
    "timeout_ms",
    "headers",
    "apis",
    "default_api",
];

/// `apis[].id` 的形状：小写字母数字开头，后面可以带 `_` `-`。
const ID_MAX: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Empty means "fall back to `OPENAI_API_KEY` at call time".
    pub api_key: String,
    pub base_url: String,
    pub organization: Option<String>,
    pub project: Option<String>,
    pub default_model: String,
    pub embedding_model: String,
    pub image_model: String,
    pub timeout_ms: u64,
    pub headers: BTreeMap<String, String>,
    /// 多套 API：每项一个 `id`，调用时用 `api` 参数选。
    pub apis: Vec<ApiEntry>,
    /// 没有传 `api` 时用哪个入口；不设且只有一个入口时就用它。
    pub default_api: Option<String>,
}

/// 一套 API 的设置。没写的字段回退到顶层默认值，所以只需要 id + base_url + api_key。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiEntry {
    pub id: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub organization: Option<String>,
    pub project: Option<String>,
    pub default_model: Option<String>,
    pub embedding_model: Option<String>,
    pub image_model: Option<String>,
    pub headers: Option<BTreeMap<String, String>>,
}

/// 一次调用真正生效的设置：入口字段覆盖顶层默认值之后的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// 入口 id；`None` 表示用的是顶层那套（没有 `apis` 时的老配置）。
    pub id: Option<String>,
    pub base_url: String,
    pub api_key: String,
    pub organization: Option<String>,
    pub project: Option<String>,
    pub default_model: String,
    pub embedding_model: String,
    pub image_model: String,
    pub timeout_ms: u64,
    pub headers: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            api_key: String::new(),
            base_url: DEFAULT_BASE_URL.to_string(),
            organization: None,
            project: None,
            default_model: DEFAULT_MODEL.to_string(),
            embedding_model: DEFAULT_EMBEDDING_MODEL.to_string(),
            image_model: DEFAULT_IMAGE_MODEL.to_string(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            headers: BTreeMap::new(),
            apis: Vec::new(),
            default_api: None,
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

    /// The key is either the config value or `OPENAI_API_KEY`. The error never
    /// echoes either value.
    pub fn resolved_api_key(&self) -> Result<String, String> {
        let from_config = self.api_key.trim();
        if !from_config.is_empty() {
            return Ok(from_config.to_string());
        }
        match env::var("OPENAI_API_KEY") {
            Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_string()),
            _ => Err(
                "no API key: set config.api_key or the OPENAI_API_KEY environment variable"
                    .to_string(),
            ),
        }
    }

    pub fn summary(&self) -> String {
        let key = if !self.api_key.trim().is_empty() {
            "config"
        } else if env::var("OPENAI_API_KEY")
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
        {
            "env"
        } else {
            "missing"
        };
        format!(
            "base_url={}; chat_model={}; embedding_model={}; image_model={}; key={}; timeout_ms={}; apis={}",
            self.base_url,
            self.default_model,
            self.embedding_model,
            self.image_model,
            key,
            self.timeout_ms,
            match (&self.default_api, self.apis.len()) {
                (Some(id), _) => format!("{}（default_api={id}）", self.apis.len()),
                (None, count) => count.to_string(),
            }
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

    let api_key = optional_string(root, "api_key")?.unwrap_or_default();
    let base_url = base_url(root.get("base_url"))?;
    let organization = non_empty(optional_string(root, "organization")?);
    let project = non_empty(optional_string(root, "project")?);
    let default_model = model_name(root, "default_model", DEFAULT_MODEL)?;
    let embedding_model = model_name(root, "embedding_model", DEFAULT_EMBEDDING_MODEL)?;
    let image_model = model_name(root, "image_model", DEFAULT_IMAGE_MODEL)?;
    let timeout_ms = timeout(root.get("timeout_ms"))?;
    let headers = match root.get("headers") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(value) => parse_headers(value, "headers")?,
    };
    let apis = parse_apis(root.get("apis"))?;
    let default_api = non_empty(optional_string(root, "default_api")?);
    if let Some(id) = default_api.as_deref() {
        if !apis.iter().any(|entry| entry.id == id) {
            let known: Vec<&str> = apis.iter().map(|entry| entry.id.as_str()).collect();
            return Err(format!(
                "default_api {id:?} is not one of apis: {}",
                if known.is_empty() {
                    "(apis 是空的)".to_string()
                } else {
                    known.join(", ")
                }
            ));
        }
    }

    Ok(Config {
        api_key,
        base_url,
        organization,
        project,
        default_model,
        embedding_model,
        image_model,
        timeout_ms,
        headers,
        apis,
        default_api,
    })
}

/// 解析并校验 `apis`：每项一个 id，id 不重复、形状合法；未知键点名。
fn parse_apis(value: Option<&Value>) -> Result<Vec<ApiEntry>, String> {
    let items = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err("apis must be an array".to_string()),
    };
    let mut apis = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let path = format!("apis[{index}]");
        let root = item
            .as_object()
            .ok_or_else(|| format!("{path} must be an object"))?;
        for key in root.keys() {
            if !ALLOWED_ENTRY_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "{path}: unknown key {key}; allowed keys: {}",
                    ALLOWED_ENTRY_KEYS.join(", ")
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
        if apis.iter().any(|entry: &ApiEntry| entry.id == id) {
            return Err(format!("{path}.id {id:?} is duplicated"));
        }
        let headers = match root.get("headers") {
            None | Some(Value::Null) => None,
            Some(value) => Some(parse_headers(value, &format!("{path}.headers"))?),
        };
        apis.push(ApiEntry {
            id,
            base_url: non_empty(optional_string(root, "base_url")?),
            api_key: non_empty(optional_string(root, "api_key")?),
            organization: non_empty(optional_string(root, "organization")?),
            project: non_empty(optional_string(root, "project")?),
            default_model: non_empty(optional_string(root, "default_model")?),
            embedding_model: non_empty(optional_string(root, "embedding_model")?),
            image_model: non_empty(optional_string(root, "image_model")?),
            headers,
        });
    }
    Ok(apis)
}

const ALLOWED_ENTRY_KEYS: &[&str] = &[
    "id",
    "base_url",
    "api_key",
    "organization",
    "project",
    "default_model",
    "embedding_model",
    "image_model",
    "headers",
];

fn valid_id(id: &str) -> bool {
    if id.is_empty() || id.len() > ID_MAX {
        return false;
    }
    let mut chars = id.chars();
    let first = chars.next().unwrap_or(' ');
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

impl Config {
    /// 选出生效的设置：`api` 指到哪个入口就用哪个，没给就看 `default_api`，
    /// 再不行就只有一套入口时用它，最后回退到顶层那套（老配置）。
    pub fn provider(&self, api: Option<&str>) -> Result<Provider, String> {
        let wanted = match api.map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => Some(id),
            None => match self.default_api.as_deref() {
                Some(id) => Some(id),
                // 顶层那套已经配好了 key：它就是默认。往 `apis` 里加入口不会悄悄
                // 抢走默认，老 flow 继续走原来那家。
                None if !self.api_key.trim().is_empty() => None,
                None if self.apis.len() == 1 => Some(self.apis[0].id.as_str()),
                None if self.apis.len() > 1 => {
                    let ids: Vec<&str> = self.apis.iter().map(|entry| entry.id.as_str()).collect();
                    return Err(format!(
                        "有多套 API，调用时要指定 api：{}；或者在配置里设 default_api",
                        ids.join(", ")
                    ));
                }
                None => None,
            },
        };
        let entry = match wanted {
            None => None,
            Some(id) => match self.apis.iter().find(|entry| entry.id == id) {
                Some(entry) => Some(entry),
                None => {
                    let ids: Vec<&str> = self.apis.iter().map(|entry| entry.id.as_str()).collect();
                    return Err(format!(
                        "unknown api {id:?}; configured apis: {}",
                        if ids.is_empty() {
                            "(none)".to_string()
                        } else {
                            ids.join(", ")
                        }
                    ));
                }
            },
        };
        let pick =
            |entry: &Option<&ApiEntry>, field: fn(&ApiEntry) -> &Option<String>, base: &str| {
                entry
                    .and_then(|entry| field(entry).clone())
                    .unwrap_or_else(|| base.to_string())
            };
        let base_url = match entry.and_then(|entry| entry.base_url.clone()) {
            Some(url) => normalize_base_url(&url)?,
            None => self.base_url.clone(),
        };
        let api_key = entry
            .and_then(|entry| entry.api_key.clone())
            .unwrap_or_else(|| self.api_key.clone());
        let organization = entry
            .and_then(|entry| entry.organization.clone())
            .or_else(|| self.organization.clone());
        let project = entry
            .and_then(|entry| entry.project.clone())
            .or_else(|| self.project.clone());
        let headers = match entry.and_then(|entry| entry.headers.clone()) {
            Some(headers) if !headers.is_empty() => headers,
            _ => self.headers.clone(),
        };
        Ok(Provider {
            id: entry.map(|entry| entry.id.clone()),
            base_url,
            api_key,
            organization,
            project,
            default_model: pick(&entry, |entry| &entry.default_model, &self.default_model),
            embedding_model: pick(
                &entry,
                |entry| &entry.embedding_model,
                &self.embedding_model,
            ),
            image_model: pick(&entry, |entry| &entry.image_model, &self.image_model),
            timeout_ms: self.timeout_ms,
            headers,
        })
    }
}

impl Provider {
    /// 入口的 key 优先；空时回退 `OPENAI_API_KEY`。错误里不回显任何 key。
    pub fn resolved_api_key(&self) -> Result<String, String> {
        let from_config = self.api_key.trim();
        if !from_config.is_empty() {
            return Ok(from_config.to_string());
        }
        match env::var("OPENAI_API_KEY") {
            Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_string()),
            _ => Err(
                "no API key: set config.api_key (或 apis[].api_key) or the OPENAI_API_KEY environment variable"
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

fn non_empty(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let value = value.trim();
        if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        }
    })
}

fn base_url(value: Option<&Value>) -> Result<String, String> {
    let raw = match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(value)) => value.trim().to_string(),
        Some(_) => return Err("base_url must be a string".to_string()),
    };
    let raw = if raw.is_empty() {
        env::var("OPENAI_BASE_URL")
            .unwrap_or_default()
            .trim()
            .to_string()
    } else {
        raw
    };
    let raw = if raw.is_empty() {
        DEFAULT_BASE_URL.to_string()
    } else {
        raw
    };
    normalize_base_url(&raw)
}

/// 校验并规范化一个 base_url（不做环境变量回退）。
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

fn model_name(root: &Map<String, Value>, key: &str, default: &str) -> Result<String, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.trim().to_string()),
        Some(Value::String(_)) => Err(format!("{key} must not be empty")),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn timeout(value: Option<&Value>) -> Result<u64, String> {
    let Some(value) = value else {
        return Ok(DEFAULT_TIMEOUT_MS);
    };
    if value.is_null() {
        return Ok(DEFAULT_TIMEOUT_MS);
    }
    let ms = value
        .as_u64()
        .ok_or_else(|| "timeout_ms must be a positive integer".to_string())?;
    if !(1..=MAX_TIMEOUT_MS).contains(&ms) {
        return Err(format!("timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"));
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
    if let Some(data) = env_path("SVCD_DATA_DIR") {
        return Some(data.join("cores").join(ID).join("config"));
    }
    None
}

fn env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn install_root() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let bin = exe.parent()?;
    let payload = bin.parent()?;
    let version = payload.parent()?;
    let name = exe.file_stem()?.to_string_lossy();
    if name != ID || bin.file_name()? != "bin" || payload.file_name()? != "payload" {
        return None;
    }
    version.parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(value: Value) -> Result<Config, String> {
        parse(&value.to_string())
    }

    #[test]
    fn the_template_parses() {
        let text = include_str!("../package/config/config.json");
        let config = parse(text).expect("template");
        assert_eq!(config.base_url, DEFAULT_BASE_URL);
        assert_eq!(config.default_model, DEFAULT_MODEL);
        assert_eq!(config.embedding_model, DEFAULT_EMBEDDING_MODEL);
        assert_eq!(config.timeout_ms, DEFAULT_TIMEOUT_MS);
        assert!(config.api_key.is_empty());
        assert!(config.apis.is_empty());
        assert!(config.default_api.is_none());
    }

    #[test]
    fn missing_keys_use_defaults() {
        let config = parsed(json!({})).expect("empty config");
        assert_eq!(config, Config::default());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let error = parsed(json!({"api_kye": "x"})).expect_err("typo");
        assert!(error.contains("unknown key api_kye"), "{error}");
        assert!(error.contains("api_key"), "{error}");
    }

    #[test]
    fn base_url_must_be_http_and_keeps_no_trailing_slash() {
        let config = parsed(json!({"base_url": "https://example.com/v1/"})).expect("url");
        assert_eq!(config.base_url, "https://example.com/v1");

        let error = parsed(json!({"base_url": "example.com"})).expect_err("scheme");
        assert!(error.contains("http://"), "{error}");
    }

    #[test]
    fn timeout_is_bounded() {
        assert_eq!(parsed(json!({"timeout_ms": 1})).expect("min").timeout_ms, 1);
        let error = parsed(json!({"timeout_ms": 0})).expect_err("zero");
        assert!(error.contains("between 1"), "{error}");
        let error = parsed(json!({"timeout_ms": MAX_TIMEOUT_MS + 1})).expect_err("max");
        assert!(error.contains("between 1"), "{error}");
    }

    fn two_apis() -> Config {
        parsed(json!({
            "base_url": "https://flat.example/v1",
            "default_model": "flat-model",
            "apis": [
                {"id": "ds", "base_url": "https://a.example/v1", "api_key": "sk-a", "default_model": "a-model"},
                {"id": "oai", "base_url": "https://b.example/v1/", "api_key": "sk-b", "image_model": "b-image"}
            ]
        }))
        .expect("config")
    }

    #[test]
    fn an_api_id_selects_that_entry() {
        let config = two_apis();
        let b = config.provider(Some("oai")).expect("b");
        assert_eq!(b.id.as_deref(), Some("oai"));
        assert_eq!(b.base_url, "https://b.example/v1", "trailing slash trimmed");
        assert_eq!(b.api_key, "sk-b");
        assert_eq!(b.image_model, "b-image");
        assert_eq!(b.default_model, "flat-model", "falls back to the top level");

        let a = config.provider(Some("ds")).expect("a");
        assert_eq!(a.base_url, "https://a.example/v1");
        assert_eq!(a.default_model, "a-model");
    }

    #[test]
    fn an_unknown_api_id_names_the_configured_ones() {
        let error = two_apis().provider(Some("nope")).expect_err("unknown");
        assert!(error.contains("unknown api"), "{error}");
        assert!(error.contains("ds, oai"), "{error}");
    }

    #[test]
    fn several_entries_without_default_api_ask_for_one() {
        let error = two_apis().provider(None).expect_err("ambiguous");
        assert!(error.contains("default_api"), "{error}");
        assert!(error.contains("ds, oai"), "{error}");
    }

    #[test]
    fn default_api_is_used_when_the_call_omits_it() {
        let config = parsed(json!({
            "default_api": "ds",
            "apis": [
                {"id": "ds", "base_url": "https://a.example/v1"},
                {"id": "oai", "base_url": "https://b.example/v1"}
            ]
        }))
        .expect("config");
        assert_eq!(
            config.provider(None).expect("default").id.as_deref(),
            Some("ds")
        );
    }

    #[test]
    fn a_single_entry_is_used_when_the_flat_config_has_no_key() {
        let config = parsed(json!({
            "api_key": "sk-flat",
            "apis": [{"id": "only", "base_url": "https://only.example/v1"}]
        }))
        .expect("config");
        // 顶层配了 key：它仍是默认，单入口不抢
        assert!(config.provider(None).expect("flat").id.is_none());

        let entry_only = parsed(json!({
            "apis": [{"id": "only", "base_url": "https://only.example/v1"}]
        }))
        .expect("config");
        let provider = entry_only.provider(None).expect("single");
        assert_eq!(provider.id.as_deref(), Some("only"));
        assert_eq!(provider.base_url, "https://only.example/v1");
    }

    #[test]
    fn no_entries_keeps_the_flat_config() {
        let provider = parsed(json!({"api_key": "sk-flat"}))
            .expect("config")
            .provider(None)
            .expect("flat");
        assert!(provider.id.is_none());
        assert_eq!(provider.base_url, DEFAULT_BASE_URL);
    }

    #[test]
    fn api_ids_must_be_unique_and_well_formed() {
        let duplicate = parsed(json!({"apis": [
            {"id": "a", "base_url": "https://x/v1"},
            {"id": "a", "base_url": "https://y/v1"}
        ]}))
        .expect_err("duplicate");
        assert!(duplicate.contains("duplicated"), "{duplicate}");

        let bad = parsed(json!({"apis": [{"id": "Bad Id", "base_url": "https://x/v1"}]}))
            .expect_err("bad id");
        assert!(bad.contains("must match"), "{bad}");

        let typo =
            parsed(json!({"apis": [{"id": "a", "base_urll": "https://x/v1"}]})).expect_err("typo");
        assert!(typo.contains("unknown key base_urll"), "{typo}");
    }

    #[test]
    fn default_api_must_point_at_an_entry() {
        let error = parsed(json!({
            "default_api": "missing",
            "apis": [{"id": "a", "base_url": "https://x/v1"}]
        }))
        .expect_err("dangling");
        assert!(error.contains("default_api"), "{error}");
        assert!(error.contains("missing"), "{error}");
    }

    #[test]
    fn headers_accept_an_object_or_the_form_text() {
        let object = parsed(json!({"headers": {"X-Test": "a"}})).expect("object");
        assert_eq!(object.headers.get("X-Test").map(String::as_str), Some("a"));

        let text = parsed(json!({"headers": "{\"X-Test\":\"b\"}"})).expect("text");
        assert_eq!(text.headers.get("X-Test").map(String::as_str), Some("b"));

        let error = parsed(json!({"headers": {"X-Test": 1}})).expect_err("value");
        assert!(error.contains("strings"), "{error}");
    }

    #[test]
    fn api_key_falls_back_to_the_environment_only_when_config_is_empty() {
        // Do not mutate the process environment here: tests run in parallel and
        // the resolution rule is a pure read of the config first.
        let config = Config {
            api_key: "config-key".to_string(),
            ..Config::default()
        };
        assert_eq!(config.resolved_api_key().expect("config"), "config-key");
    }
}
