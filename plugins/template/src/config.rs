//! Configuration for the template core component.
//!
//! Tool-mode core plugins are one process per capability call, so every call
//! reads this file again; editing the config takes effect on the next call.
//! `--check-config` is deliberately stricter than the runtime parser and names
//! the offending key instead of silently falling back.

use std::fs;
use std::path::{Path, PathBuf};

use plugin_tools::{is_git_spec, LANGUAGES, PLATFORMS};
use serde_json::Value;

pub const CONFIG_NAME: &str = "config";
pub const DEFAULT_LANGUAGE: &str = "rust";
pub const DEFAULT_UI: &str = "headerless";
pub const DEFAULT_CACHE_MINUTES: u64 = 60;
pub const MAX_CACHE_MINUTES: u64 = 1440;
pub const DEFAULT_BUILD_TIMEOUT: u64 = 300;
pub const MIN_BUILD_TIMEOUT: u64 = 1;
pub const MAX_BUILD_TIMEOUT: u64 = 300;

const KNOWN_KEYS: [&str; 11] = [
    "allow_overwrite",
    "build_timeout_seconds",
    "cache_refresh_minutes",
    "default_language",
    "default_platforms",
    "default_ui",
    "host_plugin_bin",
    "projects_root",
    "template_cache_dir",
    "template_ref",
    "template_repo",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub template_repo: String,
    pub template_ref: String,
    pub template_cache_dir: String,
    pub cache_refresh_minutes: u64,
    pub projects_root: String,
    pub default_language: String,
    pub default_platforms: Vec<String>,
    pub default_ui: String,
    pub allow_overwrite: bool,
    pub host_plugin_bin: String,
    pub build_timeout_seconds: u64,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            template_repo: String::new(),
            template_ref: String::new(),
            template_cache_dir: String::new(),
            cache_refresh_minutes: DEFAULT_CACHE_MINUTES,
            projects_root: String::new(),
            default_language: DEFAULT_LANGUAGE.to_string(),
            default_platforms: Vec::new(),
            default_ui: DEFAULT_UI.to_string(),
            allow_overwrite: false,
            host_plugin_bin: String::new(),
            build_timeout_seconds: DEFAULT_BUILD_TIMEOUT,
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(Config::default());
        };
        match fs::read_to_string(path) {
            Ok(text) => parse_text(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    /// Check a candidate handed over by the host. The bundled repository root
    /// and data directory are explicit so this works in the installed package
    /// and in tests without touching process globals.
    pub fn check(path: &Path, bundled_root: &Path, data_dir: &Path) -> Result<String, String> {
        let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let config = parse_text(&text).map_err(|error| format!("{}: {error}", path.display()))?;

        let source = if config.template_repo.trim().is_empty() {
            plugin_tools::check_layout(bundled_root).map_err(|error| {
                format!("内置模板仓库不可用（{}）: {error}", bundled_root.display())
            })?;
            format!("bundled:{}", bundled_root.display())
        } else if is_git_spec(config.template_repo.trim()) {
            format!("git:{}@{}", config.template_repo.trim(), if config.template_ref.is_empty() { "default" } else { config.template_ref.as_str() })
        } else {
            let root = resolve_against(data_dir, config.template_repo.trim());
            plugin_tools::check_layout(&root).map_err(|error| {
                format!("template_repo 不是模板仓库（{}）: {error}", root.display())
            })?;
            format!("local:{}", root.display())
        };

        let cache_dir = if config.template_cache_dir.trim().is_empty() {
            data_dir.join("template-cache")
        } else {
            resolve_against(data_dir, config.template_cache_dir.trim())
        };
        if cache_dir.exists() && !cache_dir.is_dir() {
            return Err(format!("template_cache_dir 不是目录: {}", cache_dir.display()));
        }
        let projects_dir = if config.projects_root.trim().is_empty() {
            data_dir.join("projects")
        } else {
            resolve_against(data_dir, config.projects_root.trim())
        };
        if projects_dir.exists() && !projects_dir.is_dir() {
            return Err(format!("projects_root 不是目录: {}", projects_dir.display()));
        }
        if !config.host_plugin_bin.trim().is_empty() {
            let raw = config.host_plugin_bin.trim();
            if raw.contains(['/', '\\']) || raw.starts_with('.') {
                let bin = resolve_against(data_dir, raw);
                if !bin.is_file() {
                    return Err(format!("host_plugin_bin 指向的文件不存在: {}", bin.display()));
                }
            }
        }
        let platforms = if config.default_platforms.is_empty() {
            "(host)".to_string()
        } else {
            config.default_platforms.join(",")
        };
        Ok(format!(
            "source={} ref={} cache={}min projects_root={} language={} platforms={} ui={} overwrite={} host={} timeout={}s",
            source,
            if config.template_ref.is_empty() { "default" } else { config.template_ref.as_str() },
            config.cache_refresh_minutes,
            if config.projects_root.is_empty() { "(data/projects)" } else { config.projects_root.as_str() },
            config.default_language,
            platforms,
            config.default_ui,
            config.allow_overwrite,
            if config.host_plugin_bin.is_empty() { "auto" } else { config.host_plugin_bin.as_str() },
            config.build_timeout_seconds,
        ))
    }
}

fn parse_text(text: &str) -> Result<Config, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    parse_value(&value)
}

pub fn parse_value(value: &Value) -> Result<Config, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "config root must be a JSON object".to_string())?;
    for key in object.keys() {
        if !KNOWN_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "unknown key `{key}` (known: {})",
                KNOWN_KEYS.join(" / ")
            ));
        }
    }
    let string = |key: &str, max: usize| -> Result<Option<String>, String> {
        match object.get(key) {
            None => Ok(None),
            Some(Value::String(raw)) => {
                if raw.chars().count() > max || raw.chars().any(char::is_control) {
                    return Err(format!("{key} 最多 {max} 个字符且不能含控制字符"));
                }
                Ok(Some(raw.trim().to_string()))
            }
            Some(other) => Err(format!("{key} 必须是字符串（是 {other}）")),
        }
    };
    let integer = |key: &str, min: u64, max: u64, default: u64| -> Result<u64, String> {
        match object.get(key) {
            None => Ok(default),
            Some(Value::Number(number)) => {
                let Some(value) = number.as_u64() else {
                    return Err(format!("{key} 必须是整数（是 {number}）"));
                };
                if value < min || value > max {
                    return Err(format!("{key} 必须在 {min}..={max}（是 {value}）"));
                }
                Ok(value)
            }
            Some(other) => Err(format!("{key} 必须是整数（是 {other}）")),
        }
    };

    let template_repo = string("template_repo", 2048)?.unwrap_or_default();
    let template_ref = string("template_ref", 128)?.unwrap_or_default();
    if !template_ref.is_empty() {
        validate_ref(&template_ref)?;
    }
    let template_cache_dir = string("template_cache_dir", 2048)?.unwrap_or_default();
    let cache_refresh_minutes = integer(
        "cache_refresh_minutes",
        0,
        MAX_CACHE_MINUTES,
        DEFAULT_CACHE_MINUTES,
    )?;
    let projects_root = string("projects_root", 2048)?.unwrap_or_default();

    let default_language =
        string("default_language", 32)?.unwrap_or_else(|| DEFAULT_LANGUAGE.to_string());
    if !LANGUAGES.contains(&default_language.as_str()) {
        return Err(format!(
            "default_language 只能是 {}（是 {default_language:?}）",
            LANGUAGES.join(" / ")
        ));
    }

    let mut default_platforms = Vec::new();
    match object.get("default_platforms") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for item in items {
                let Some(platform) = item.as_str() else {
                    return Err(format!("default_platforms 的项必须是字符串（是 {item}）"));
                };
                let platform = platform.trim();
                if !PLATFORMS.contains(&platform) {
                    return Err(format!(
                        "default_platforms 含未知平台 {platform:?}（支持 {}）",
                        PLATFORMS.join(", ")
                    ));
                }
                if !default_platforms.iter().any(|seen: &String| seen == platform) {
                    default_platforms.push(platform.to_string());
                }
            }
        }
        Some(other) => return Err(format!("default_platforms 必须是字符串数组（是 {other}）")),
    }

    let default_ui = string("default_ui", 16)?.unwrap_or_else(|| DEFAULT_UI.to_string());
    plugin_tools::Ui::parse(&default_ui).map_err(|_| {
        format!("default_ui 只能是 headerless / web / gui（是 {default_ui:?}）")
    })?;

    let allow_overwrite = match object.get("allow_overwrite") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(other) => return Err(format!("allow_overwrite 必须是布尔（是 {other}）")),
    };
    let host_plugin_bin = string("host_plugin_bin", 1024)?.unwrap_or_default();
    let build_timeout_seconds = integer(
        "build_timeout_seconds",
        MIN_BUILD_TIMEOUT,
        MAX_BUILD_TIMEOUT,
        DEFAULT_BUILD_TIMEOUT,
    )?;

    Ok(Config {
        template_repo,
        template_ref,
        template_cache_dir,
        cache_refresh_minutes,
        projects_root,
        default_language,
        default_platforms,
        default_ui,
        allow_overwrite,
        host_plugin_bin,
        build_timeout_seconds,
    })
}

fn validate_ref(reference: &str) -> Result<(), String> {
    if reference.is_empty()
        || reference.len() > 128
        || reference.starts_with('-')
        || reference.contains("..")
        || reference.ends_with('/')
        || !reference
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '/'))
    {
        return Err(format!("template_ref 不是合法的分支/标签名: {reference:?}"));
    }
    Ok(())
}

pub fn resolve_against(base: &Path, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("template-config-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_repo(root: &Path) {
        fs::create_dir_all(root.join("templates/rust")).unwrap();
        fs::create_dir_all(root.join("sdk")).unwrap();
    }

    #[test]
    fn defaults_and_overrides_parse() {
        let config = parse_value(&serde_json::json!({})).unwrap();
        assert_eq!(config.default_language, "rust");
        assert_eq!(config.build_timeout_seconds, 300);
        let config = parse_value(&serde_json::json!({
            "template_ref": "main",
            "cache_refresh_minutes": 0,
            "default_platforms": ["x86_64-unknown-linux-musl"],
            "default_ui": "web",
            "allow_overwrite": true
        }))
        .unwrap();
        assert_eq!(config.template_ref, "main");
        assert_eq!(config.default_ui, "web");
        assert!(config.allow_overwrite);
        assert_eq!(config.default_platforms.len(), 1);
    }

    #[test]
    fn unknown_keys_and_bad_values_are_rejected() {
        assert!(parse_value(&serde_json::json!({"nope": 1})).unwrap_err().contains("unknown key"));
        assert!(parse_value(&serde_json::json!({"default_language": "go"}))
            .unwrap_err()
            .contains("default_language"));
        assert!(parse_value(&serde_json::json!({"default_ui": "page"}))
            .unwrap_err()
            .contains("default_ui"));
        assert!(parse_value(&serde_json::json!({"default_platforms": ["bogus"]}))
            .unwrap_err()
            .contains("未知平台"));
        assert!(parse_value(&serde_json::json!({"cache_refresh_minutes": 2000})).is_err());
        assert!(parse_value(&serde_json::json!({"build_timeout_seconds": 0})).is_err());
        assert!(parse_value(&serde_json::json!({"allow_overwrite": "yes"})).is_err());
        assert!(parse_value(&serde_json::json!({"template_ref": "-bad"})).is_err());
    }

    #[test]
    fn check_validates_the_repository_layout_and_paths() {
        let dir = temp("check");
        let repo = dir.join("repo");
        fake_repo(&repo);
        let config = dir.join("config");
        fs::write(
            &config,
            serde_json::json!({"template_repo": repo.to_string_lossy()}).to_string(),
        )
        .unwrap();
        let summary = Config::check(&config, &dir.join("bundled"), &dir).expect("valid");
        assert!(summary.contains("source=local:"), "{summary}");

        fs::write(
            &config,
            serde_json::json!({"template_repo": dir.join("missing").to_string_lossy()}).to_string(),
        )
        .unwrap();
        let error = Config::check(&config, &dir.join("bundled"), &dir).unwrap_err();
        assert!(error.contains("template_repo"), "{error}");

        fs::write(&config, r#"{"template_repo":"","projects_root":"here"}"#).unwrap();
        fs::write(dir.join("here"), "file").unwrap();
        let error = Config::check(&config, &repo, &dir).unwrap_err();
        assert!(error.contains("projects_root"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_requires_bundled_assets_when_no_repo_is_configured() {
        let dir = temp("bundled");
        let config = dir.join("config");
        fs::write(&config, "{}").unwrap();
        let error = Config::check(&config, &dir.join("missing"), &dir).unwrap_err();
        assert!(error.contains("内置模板仓库"), "{error}");
        let repo = dir.join("bundled");
        fake_repo(&repo);
        assert!(Config::check(&config, &repo, &dir).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }
}
