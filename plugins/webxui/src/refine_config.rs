//! WebXUI plugin config: AI refine automatic run limits.
//!
//! Active file is the host's plugin config (\`SVCD_CONFIG\` for check mode,
//! \`Context::config_path()\` for the running service). The package template lives
//! at \`package/config/config.json\`.

use std::env;
use std::fs;
use std::path::Path;

use serde_json::Value;

pub const DEFAULT_MAX_ROUNDS: u32 = 8;
pub const DEFAULT_MAX_DURATION_MS: u64 = 90_000;
pub const DEFAULT_ROUND_INTERVAL_MS: u64 = 1200;
pub const DEFAULT_FORMAT: &str = "express";
pub const MAX_ROUNDS_LIMIT: u32 = 50;
pub const MIN_DURATION_MS: u64 = 1_000;
pub const MAX_DURATION_MS_LIMIT: u64 = 3_600_000;
pub const MAX_ROUND_INTERVAL_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefineConfig {
    pub format: String,
    pub max_rounds: u32,
    pub max_duration_ms: u64,
    pub round_interval_ms: u64,
}

impl Default for RefineConfig {
    fn default() -> Self {
        RefineConfig {
            format: DEFAULT_FORMAT.to_string(),
            max_rounds: DEFAULT_MAX_ROUNDS,
            max_duration_ms: DEFAULT_MAX_DURATION_MS,
            round_interval_ms: DEFAULT_ROUND_INTERVAL_MS,
        }
    }
}

fn integer(value: &Value, key: &str, min: u64, max: u64) -> Result<u64, String> {
    let Some(number) = value.as_u64() else {
        return Err(format!("refine.{key} 必须是整数"));
    };
    if number < min || number > max {
        return Err(format!(
            "refine.{key} 必须在 {min}..={max} 之间，当前 {number}"
        ));
    }
    Ok(number)
}

impl RefineConfig {
    pub fn parse(text: &str) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(text).map_err(|error| format!("配置不是合法 JSON：{error}"))?;
        let Some(root) = value.as_object() else {
            return Err("配置根必须是 JSON 对象".to_string());
        };
        for key in root.keys() {
            if !matches!(key.as_str(), "refine" | "workbench") {
                return Err(format!("未知配置项：{key}"));
            }
        }
        let Some(refine) = root.get("refine") else {
            return Ok(RefineConfig::default());
        };
        let Some(fields) = refine.as_object() else {
            return Err("refine 必须是对象".to_string());
        };
        let mut config = RefineConfig::default();
        for (key, value) in fields {
            match key.as_str() {
                "max_rounds" => {
                    config.max_rounds = integer(value, key, 1, u64::from(MAX_ROUNDS_LIMIT))? as u32;
                }
                "max_duration_ms" => {
                    config.max_duration_ms =
                        integer(value, key, MIN_DURATION_MS, MAX_DURATION_MS_LIMIT)?;
                }
                "round_interval_ms" => {
                    config.round_interval_ms = integer(value, key, 0, MAX_ROUND_INTERVAL_MS)?;
                }
                "format" => {
                    let Some(format) = value.as_str() else {
                        return Err("refine.format 必须是字符串（express 或 ops）".to_string());
                    };
                    if format != "express" && format != "ops" {
                        return Err(format!(
                            "refine.format 只能是 express 或 ops，当前 {format:?}"
                        ));
                    }
                    config.format = format.to_string();
                }
                _ => return Err(format!("未知 refine 配置项：{key}")),
            }
        }
        Ok(config)
    }

    /// A missing active config file is fine (the package supplies defaults).
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(RefineConfig::default());
        };
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(RefineConfig::default())
            }
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "refine.format={}; refine.max_rounds={}; refine.max_duration_ms={}; refine.round_interval_ms={}",
            self.format, self.max_rounds, self.max_duration_ms, self.round_interval_ms
        )
    }
}

/// `--check-config`: the host points `SVCD_CONFIG` at the candidate. A missing
/// candidate is a failure, never a fallback to the live file.
pub fn check_config() -> i32 {
    let Some(path) = env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("webxui: no config to check: SVCD_CONFIG is unset");
        return 1;
    };
    let result = fs::read_to_string(&path)
        .map_err(|error| format!("{path}: {error}"))
        .and_then(|text| {
            let refine =
                RefineConfig::parse(&text).map_err(|error| format!("{path}: {error}"))?;
            let workbench = crate::workbench_config::WorkbenchConfig::parse(&text)
                .map_err(|error| format!("{path}: {error}"))?;
            Ok((refine, workbench))
        });
    match result {
        Ok((refine, workbench)) => {
            println!("{path}: {}; {}", refine.summary(), workbench.summary());
            0
        }
        Err(error) => {
            eprintln!("webxui: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses_with_defaults() {
        let text = include_str!("../package/config/config.json");
        let config = RefineConfig::parse(text).expect("template");
        assert_eq!(config, RefineConfig::default());
    }

    #[test]
    fn partial_config_keeps_defaults() {
        let config = RefineConfig::parse(r#"{"refine":{"max_rounds":3}}"#).expect("partial");
        assert_eq!(config.max_rounds, 3);
        assert_eq!(config.max_duration_ms, DEFAULT_MAX_DURATION_MS);
        assert_eq!(config.round_interval_ms, DEFAULT_ROUND_INTERVAL_MS);
        assert_eq!(
            RefineConfig::parse("{}").expect("empty"),
            RefineConfig::default()
        );
    }

    #[test]
    fn rejects_bad_keys_types_and_ranges() {
        assert!(RefineConfig::parse(r#"{"other":1}"#).is_err());
        assert!(RefineConfig::parse(r#"{"refine":{"bogus":1}}"#).is_err());
        assert!(RefineConfig::parse(r#"{"refine":{"max_rounds":"8"}}"#).is_err());
        assert!(RefineConfig::parse(r#"{"refine":{"max_rounds":0}}"#).is_err());
        assert!(RefineConfig::parse(r#"{"refine":{"max_rounds":51}}"#).is_err());
        assert!(RefineConfig::parse(r#"{"refine":{"max_duration_ms":999}}"#).is_err());
        assert!(RefineConfig::parse(r#"{"refine":{"round_interval_ms":-1}}"#).is_err());
        assert!(RefineConfig::parse(r#"{"refine":{"format":"yaml"}}"#).is_err());
        assert!(RefineConfig::parse(r#"{"refine":{"format":1}}"#).is_err());
        assert!(RefineConfig::parse("[]").is_err());
        let ops = RefineConfig::parse(r#"{"refine":{"format":"ops"}}"#).expect("ops");
        assert_eq!(ops.format, "ops");
        assert_eq!(ops.max_rounds, DEFAULT_MAX_ROUNDS);
    }

    #[test]
    fn missing_file_uses_defaults_but_malformed_file_fails() {
        assert_eq!(
            RefineConfig::load(None).expect("none"),
            RefineConfig::default()
        );
        assert_eq!(
            RefineConfig::load(Some(Path::new("definitely-missing-refine-config.json")))
                .expect("missing"),
            RefineConfig::default()
        );
        let path =
            env::temp_dir().join(format!("webxui-refine-config-{}.json", std::process::id()));
        fs::write(&path, r#"{"refine":{"max_rounds":0}}"#).expect("write");
        assert!(RefineConfig::load(Some(&path)).is_err());
        let _ = fs::remove_file(path);
    }
}
