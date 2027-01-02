//! WebXUI workbench plugin config: serial development for ticket-scope worktree calls.
//!
//! Active file is the host's plugin config (`Context::config_path()`); the package
//! template lives at `package/config/config.json`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use svcd_plugin::Context;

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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkbenchConfig {
    /// 显式按票调用 `wb_flow_worktree_prepare scope=tickets` 时共享 worktree；delivery flow 固定 scope=effort。
    pub serial_development: bool,
    /// 新建项目未填写 workspace 时使用的默认根目录；None 表示未配置。
    pub default_workspace: Option<PathBuf>,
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
                "serial_development" => {
                    let Some(enabled) = value.as_bool() else {
                        return Err("workbench.serial_development 必须是布尔值".to_string());
                    };
                    config.serial_development = enabled;
                }
                "default_workspace" => {
                    let Some(root) = value.as_str() else {
                        return Err("workbench.default_workspace 必须是字符串".to_string());
                    };
                    let root = root.trim();
                    config.default_workspace = (!root.is_empty()).then(|| PathBuf::from(root));
                }
                // 旧 agent.chat pipeline 的步数上限已退役；忽略该键，保留其余配置并避免已有配置校验失败。
                "max_model_steps" => {}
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
        let default_workspace = self
            .default_workspace
            .as_deref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "<unset>".to_string());
        format!(
            "workbench.serial_development={} workbench.default_workspace={}",
            if self.serial_development { "true" } else { "false" },
            default_workspace
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn template_and_partial_config_default_serial_off() {
        let template = include_str!("../package/config/config.json");
        let config = WorkbenchConfig::parse(template).expect("template");
        assert!(!config.serial_development);
        assert_eq!(config.default_workspace, None);
        assert_eq!(
            WorkbenchConfig::parse(r#"{"refine":{"max_rounds":3}}"#).expect("refine only"),
            WorkbenchConfig::default()
        );
        assert_eq!(
            WorkbenchConfig::parse("{}").expect("empty"),
            WorkbenchConfig::default()
        );
    }

    #[test]
    fn accepts_serial_development_flag_and_summary() {
        assert!(!WorkbenchConfig::default().serial_development);
        let enabled =
            WorkbenchConfig::parse(r#"{"workbench":{"serial_development":true}}"#)
                .expect("serial enabled");
        assert!(enabled.serial_development);
        assert_eq!(
            enabled.summary(),
            "workbench.serial_development=true workbench.default_workspace=<unset>"
        );
        let disabled =
            WorkbenchConfig::parse(r#"{"workbench":{"serial_development":false}}"#)
                .expect("serial disabled");
        assert!(!disabled.serial_development);
        assert_eq!(
            disabled.summary(),
            "workbench.serial_development=false workbench.default_workspace=<unset>"
        );
    }

    #[test]
    fn accepts_default_workspace_and_treats_blank_as_unset() {
        let config = WorkbenchConfig::parse(
            r#"{"workbench":{"default_workspace":"  D:\\work\\projects  "}}"#,
        )
        .expect("default workspace");
        assert_eq!(
            config.default_workspace,
            Some(PathBuf::from(r"D:\work\projects"))
        );
        assert!(config
            .summary()
            .ends_with(r"workbench.default_workspace=D:\work\projects"));
        for blank in [
            r#"{"workbench":{"default_workspace":""}}"#,
            r#"{"workbench":{"default_workspace":"   "}}"#,
        ] {
            assert_eq!(
                WorkbenchConfig::parse(blank).expect("blank").default_workspace,
                None
            );
        }
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"default_workspace":1}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"default_workspace":null}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"default_workspace":[]}}"#).is_err());
    }

    #[test]
    fn rejects_unknown_keys_and_bad_types() {
        assert!(WorkbenchConfig::parse(r#"{"other":1}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"bogus":1}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"serial_development":"true"}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":{"serial_development":1}}"#).is_err());
        assert!(WorkbenchConfig::parse(r#"{"workbench":[]}"#).is_err());
        assert!(WorkbenchConfig::parse("[]").is_err());
    }

    #[test]
    fn retired_max_model_steps_is_ignored_without_dropping_serial_development() {
        let config = WorkbenchConfig::parse(
            r#"{"workbench":{"serial_development":true,"max_model_steps":64}}"#,
        )
        .expect("legacy key ignored");
        assert!(config.serial_development);
        assert_eq!(
            WorkbenchConfig::parse(r#"{"workbench":{"max_model_steps":64}}"#).expect("legacy only"),
            WorkbenchConfig::default()
        );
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
        fs::write(&path, r#"{"workbench":{"serial_development":true}}"#).expect("write");
        assert!(
            WorkbenchConfig::load(Some(&path))
                .expect("load")
                .serial_development
        );
        fs::write(&path, "not json").expect("write bad");
        assert!(WorkbenchConfig::load(Some(&path)).is_err());
        let _ = fs::remove_file(path);
    }
}
