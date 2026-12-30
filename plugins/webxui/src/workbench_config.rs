//! WebXUI workbench plugin config: per-turn model step budget and serial development.
//!
//! Active file is the host's plugin config (`Context::config_path()`); the package
//! template lives at `package/config/config.json`. `max_model_steps = 0` means no
//! explicit limit (the agent omits `max_model_steps`), default 64 keeps the guard.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use svcd_plugin::Context;

pub const DEFAULT_MAX_MODEL_STEPS: usize = 64;
pub const MAX_MODEL_STEPS_LIMIT: usize = 100_000;

/// 插件服务的活动配置文件：优先宿主显式 `SVCD_CONFIG`，否则解析插件安装目录下的 `config`
/// （运行中的插件服务不继承 `SVCD_CONFIG`；安装目录可能是插件根或其版本目录）。
pub fn active_config_path(context: &Context) -> Option<PathBuf> {
    resolve_config_path(context.config_path(), context.plugin_dir())
}

pub(crate) fn resolve_config_path(
    explicit: Option<&Path>,
    plugin_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(path.to_path_buf());
    }
    let dir = plugin_dir?;
    let direct = dir.join("config");
    if direct.is_file() {
        return Some(direct);
    }
    if let Some(parent) = dir.parent() {
        let parent_config = parent.join("config");
        if parent_config.is_file() {
            return Some(parent_config);
        }
    }
    Some(direct)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchConfig {
    /// `None` = unlimited (config 0); some value = max model requests per turn.
    pub max_model_steps: Option<usize>,
    /// Share one worktree and Agent session for all tickets of an effort, one at a time.
    pub serial_development: bool,
}

impl Default for WorkbenchConfig {
    fn default() -> Self {
        WorkbenchConfig {
            max_model_steps: Some(DEFAULT_MAX_MODEL_STEPS),
            serial_development: false,
        }
    }
}

impl WorkbenchConfig {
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
        let Some(workbench) = root.get("workbench") else {
            return Ok(WorkbenchConfig::default());
        };
        let Some(fields) = workbench.as_object() else {
            return Err("workbench 必须是对象".to_string());
        };
        let mut config = WorkbenchConfig::default();
        for (key, value) in fields {
            match key.as_str() {
                "max_model_steps" => {
                    let Some(number) = value.as_u64() else {
                        return Err("workbench.max_model_steps 必须是非负整数".to_string());
                    };
                    if number > MAX_MODEL_STEPS_LIMIT as u64 {
                        return Err(format!(
                            "workbench.max_model_steps 必须在 0..={MAX_MODEL_STEPS_LIMIT} 之间，当前 {number}"
                        ));
                    }
                    config.max_model_steps = if number == 0 {
                        None
                    } else {
                        Some(number as usize)
                    };
                }
                "serial_development" => {
                    let Some(enabled) = value.as_bool() else {
                        return Err("workbench.serial_development 必须是布尔值".to_string());
                    };
                    config.serial_development = enabled;
                }
                _ => return Err(format!("未知 workbench 配置项：{key}")),
            }
        }
        Ok(config)
    }

    /// A missing active config file is fine (the package supplies defaults).
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(WorkbenchConfig::default());
        };
        match fs::read_to_string(path) {
            Ok(text) => {
                Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(WorkbenchConfig::default())
            }
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    pub fn summary(&self) -> String {
        let mut summary = match self.max_model_steps {
            Some(limit) => format!("workbench.max_model_steps={limit}"),
            None => "workbench.max_model_steps=unlimited".to_string(),
        };
        if self.serial_development {
            summary.push_str(" workbench.serial_development=true");
        }
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn template_and_partial_config_default_to_64() {
        let template = include_str!("../package/config/config.json");
        let config = WorkbenchConfig::parse(template).expect("template");
        assert_eq!(config.max_model_steps, Some(64));
        assert!(!config.serial_development);
        assert_eq!(
            WorkbenchConfig::parse(r#"{"refine":{"max_rounds":3}}"#)
                .expect("refine only")
                .max_model_steps,
            Some(64)
        );
        assert_eq!(
            WorkbenchConfig::parse("{}").expect("empty"),
            WorkbenchConfig::default()
        );
    }

    #[test]
    fn accepts_values_and_zero_means_unlimited() {
        let ten = WorkbenchConfig::parse(r#"{"workbench":{"max_model_steps":10}}"#)
            .expect("ten");
        assert_eq!(ten.max_model_steps, Some(10));
        assert_eq!(ten.summary(), "workbench.max_model_steps=10");
        let unlimited = WorkbenchConfig::parse(r#"{"workbench":{"max_model_steps":0}}"#)
            .expect("unlimited");
        assert_eq!(unlimited.max_model_steps, None);
        assert_eq!(unlimited.summary(), "workbench.max_model_steps=unlimited");
        let max = WorkbenchConfig::parse(r#"{"workbench":{"max_model_steps":100000}}"#)
            .expect("max");
        assert_eq!(max.max_model_steps, Some(100_000));
    }

    #[test]
    fn accepts_serial_development_flag_and_defaults_false() {
        assert!(!WorkbenchConfig::default().serial_development);
        let enabled = WorkbenchConfig::parse(
            r#"{"workbench":{"max_model_steps":10,"serial_development":true}}"#,
        )
        .expect("serial enabled");
        assert_eq!(enabled.max_model_steps, Some(10));
        assert!(enabled.serial_development);
        assert_eq!(
            enabled.summary(),
            "workbench.max_model_steps=10 workbench.serial_development=true"
        );
        let disabled = WorkbenchConfig::parse(r#"{"workbench":{"serial_development":false}}"#)
            .expect("serial disabled");
        assert!(!disabled.serial_development);
        assert_eq!(disabled.summary(), "workbench.max_model_steps=64");
    }

    #[test]
    fn rejects_bad_keys_types_and_ranges() {
        assert!(WorkbenchConfig::parse(r#"{"other":1}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"bogus":1}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"max_model_steps":"64"}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"max_model_steps":-1}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"max_model_steps":100001}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"serial_development":"true"}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"serial_development":1}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":[]}"#).is_err());
        assert!(WorkbenchConfig::parse("[]").is_err());
    }

    #[test]
    fn active_config_path_falls_back_to_plugin_install_dir() {
        assert_eq!(
            resolve_config_path(Some(Path::new("explicit.json")), None),
            Some(Path::new("explicit.json").to_path_buf())
        );
        let root = env::temp_dir().join(format!(
            "webxui-config-root-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        let version = root.join("0.3.172");
        fs::create_dir_all(&version).expect("temp plugin dir");
        fs::write(root.join("config"), "{}").expect("config");
        assert_eq!(
            resolve_config_path(None, Some(&version)),
            Some(root.join("config")),
            "版本目录的父级活动配置"
        );
        assert_eq!(
            resolve_config_path(None, Some(&root)),
            Some(root.join("config"))
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_file_uses_defaults_but_malformed_file_fails() {
        assert_eq!(
            WorkbenchConfig::load(None).expect("none"),
            WorkbenchConfig::default()
        );
        assert_eq!(
            WorkbenchConfig::load(Some(Path::new("definitely-missing-workbench-config.json")))
                .expect("missing"),
            WorkbenchConfig::default()
        );
        let path =
            env::temp_dir().join(format!("webxui-workbench-config-{}.json", std::process::id()));
        fs::write(&path, r#"{"workbench":{"max_model_steps":12}}"#).expect("write");
        assert_eq!(
            WorkbenchConfig::load(Some(&path)).expect("load").max_model_steps,
            Some(12)
        );
        fs::write(&path, "not json").expect("write bad");
        assert!(WorkbenchConfig::load(Some(&path)).is_err());
        let _ = fs::remove_file(path);
    }

}
