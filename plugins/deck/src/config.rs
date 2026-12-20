//! Deck 插件配置：后端选择、工作区/本地 tracker 路径与只读降级。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// `auto` 选择本地 Markdown；其它值按已注册的 TrackerBackend 查找。
    pub backend: String,
    /// 显式工作区路径；空时由能力参数或后端探测提供。
    pub workspace: Option<PathBuf>,
    /// 相对工作区或工作区内的绝对路径；空时自动探测 `.scratch` / 显式声明。
    pub tracker_root: Option<PathBuf>,
    /// 强制只读：即使文件系统可写，也不允许写能力。
    pub read_only: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            backend: "auto".to_string(),
            workspace: None,
            tracker_root: None,
            read_only: false,
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text, path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    pub fn check(path: &Path) -> Result<Self, String> {
        let text =
            fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        Self::parse(&text, path)
    }

    pub(crate) fn parse(text: &str, path: &Path) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(text).map_err(|error| format!("{}: {error}", path.display()))?;
        let object = value
            .as_object()
            .ok_or_else(|| format!("{}: config 必须是 JSON 对象", path.display()))?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "backend" | "workspace" | "tracker_root" | "read_only"
            ) {
                return Err(format!("{}: 未知配置项：{key}", path.display()));
            }
        }
        let mut config = Self::default();
        if let Some(value) = object.get("backend") {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: backend 必须是字符串", path.display()))?;
            let trimmed = text.trim();
            if trimmed.is_empty() || trimmed.len() > 64 {
                return Err(format!("{}: backend 必须是 1..=64 个字符", path.display()));
            }
            if !trimmed
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
            {
                return Err(format!(
                    "{}: backend 只允许小写字母、数字与连字符：{trimmed}",
                    path.display()
                ));
            }
            config.backend = trimmed.to_string();
        }
        if let Some(value) = object.get("workspace") {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: workspace 必须是字符串", path.display()))?;
            if text.contains('\u{0}') {
                return Err(format!("{}: workspace 含非法字符", path.display()));
            }
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                config.workspace = Some(PathBuf::from(trimmed));
            }
        }
        if let Some(value) = object.get("tracker_root") {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: tracker_root 必须是字符串", path.display()))?;
            if text.contains('\u{0}') {
                return Err(format!("{}: tracker_root 含非法字符", path.display()));
            }
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                config.tracker_root = Some(PathBuf::from(trimmed));
            }
        }
        if let Some(value) = object.get("read_only") {
            config.read_only = value
                .as_bool()
                .ok_or_else(|| format!("{}: read_only 必须是布尔值", path.display()))?;
        }
        Ok(config)
    }

    pub fn summary(&self) -> String {
        format!(
            "deck config ok: backend={}, workspace={}, tracker_root={}, read_only={}",
            self.backend,
            self.workspace
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(auto)".to_string()),
            self.tracker_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(auto)".to_string()),
            self.read_only
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_local_first() {
        let config = Config::parse("{}", Path::new("config.json")).expect("empty");
        assert_eq!(config.backend, "auto");
        assert!(config.workspace.is_none());
        assert!(config.tracker_root.is_none());
        assert!(!config.read_only);
    }

    #[test]
    fn parses_backend_workspace_and_read_only() {
        let config = Config::parse(
            r#"{"backend":"local-git","workspace":"D:/work/a","tracker_root":".scratch","read_only":true}"#,
            Path::new("config.json"),
        )
        .expect("config");
        assert_eq!(config.backend, "local-git");
        assert_eq!(config.workspace.as_deref(), Some(Path::new("D:/work/a")));
        assert_eq!(config.tracker_root.as_deref(), Some(Path::new(".scratch")));
        assert!(config.read_only);
    }

    #[test]
    fn rejects_unknown_fields_and_bad_backend() {
        assert!(Config::parse(r#"{"extra":1}"#, Path::new("c")).is_err());
        assert!(Config::parse(r#"{"backend":"GitHub"}"#, Path::new("c")).is_err());
        assert!(Config::parse(r#"{"read_only":"yes"}"#, Path::new("c")).is_err());
    }
}
