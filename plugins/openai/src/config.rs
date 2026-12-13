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
];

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
            Ok(text) => parse(&text).map_err(|error| format!("{}: {error}", path.display())),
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
            "base_url={}; chat_model={}; embedding_model={}; image_model={}; key={}; timeout_ms={}",
            self.base_url,
            self.default_model,
            self.embedding_model,
            self.image_model,
            key,
            self.timeout_ms
        )
    }
}

/// Parse and shape-check a config document. The error names the key so
/// `--check-config` can hand the host one actionable line.
pub fn parse(text: &str) -> Result<Config, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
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
    })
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
    if !(raw.starts_with("http://") || raw.starts_with("https://")) {
        return Err("base_url must start with http:// or https://".to_string());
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
