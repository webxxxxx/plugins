//! Deck 插件配置：后端选择、工作区/本地 tracker 路径与只读降级。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// 按已注册的 TrackerBackend 查找。
    pub backend: String,
    /// 显式工作区路径；空时由能力参数或后端探测提供。
    pub workspace: Option<PathBuf>,
    /// 相对工作区或工作区内的绝对路径；空时自动探测 `.scratch` / 显式声明。
    pub tracker_root: Option<PathBuf>,
    /// 强制只读：即使文件系统可写，也不允许写能力。
    pub read_only: bool,
    /// Issues 托管后端使用的仓库（`owner/repo` 或多级 GitLab 路径）；空时从 git remote 推断。
    pub issues_repo: Option<String>,
    /// Issues 托管后端 API 根地址覆盖；空时按 provider 与 remote 主机推导。
    pub issues_api_base: Option<String>,
    /// GitHub token；空时依次读 GITHUB_TOKEN、GH_TOKEN。
    pub github_token: Option<String>,
    /// GitLab token；空时依次读 GITLAB_TOKEN、GL_TOKEN。
    pub gitlab_token: Option<String>,
    /// Gitee token；空时读 GITEE_TOKEN。
    pub gitee_token: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            backend: "local-markdown".to_string(),
            workspace: None,
            tracker_root: None,
            read_only: false,
            issues_repo: None,
            issues_api_base: None,
            github_token: None,
            gitlab_token: None,
            gitee_token: None,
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

    /// 服务运行时的活动配置路径：宿主有显式给 `SVCD_CONFIG` 就用它，
    /// 否则回退到插件安装目录下的 `config`。`SVCD_CONFIG` 只在配置校验时
    /// 保证存在，正常服务进程必须能从插件目录读到用户编辑过的活动副本。
    pub fn runtime_path(config_path: Option<&Path>, plugin_dir: Option<&Path>) -> Option<PathBuf> {
        config_path
            .map(Path::to_path_buf)
            .or_else(|| plugin_dir.map(|dir| dir.join("config")))
    }

    pub fn load_runtime(
        config_path: Option<&Path>,
        plugin_dir: Option<&Path>,
    ) -> Result<Self, String> {
        Self::load(Self::runtime_path(config_path, plugin_dir).as_deref())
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
                "backend"
                    | "workspace"
                    | "tracker_root"
                    | "read_only"
                    | "issues_repo"
                    | "issues_api_base"
                    | "github_token"
                    | "gitlab_token"
                    | "gitee_token"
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
        config.issues_repo = optional_text(object, "issues_repo", path, 512)?;
        config.issues_api_base = optional_text(object, "issues_api_base", path, 4096)?;
        if let Some(base) = &config.issues_api_base {
            let lower = base.to_ascii_lowercase();
            if !lower.starts_with("https://") && !lower.starts_with("http://") {
                return Err(format!(
                    "{}: issues_api_base 必须是 http(s) URL",
                    path.display()
                ));
            }
        }
        config.github_token = optional_text(object, "github_token", path, 4096)?;
        config.gitlab_token = optional_text(object, "gitlab_token", path, 4096)?;
        config.gitee_token = optional_text(object, "gitee_token", path, 4096)?;
        Ok(config)
    }

    pub fn summary(&self) -> String {
        format!(
            "deck config ok: backend={}, workspace={}, tracker_root={}, read_only={}, issues_repo={}, issues_api_base={}, tokens={}",
            self.backend,
            self.workspace
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(auto)".to_string()),
            self.tracker_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(auto)".to_string()),
            self.read_only,
            self.issues_repo.as_deref().unwrap_or("(auto)"),
            self.issues_api_base.as_deref().unwrap_or("(auto)"),
            [
                ("github", self.github_token.is_some()),
                ("gitlab", self.gitlab_token.is_some()),
                ("gitee", self.gitee_token.is_some()),
            ]
            .iter()
            .filter(|(_, present)| *present)
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join("+")
        )
    }
}

fn optional_text(
    object: &serde_json::Map<String, Value>,
    key: &str,
    path: &Path,
    max_chars: usize,
) -> Result<Option<String>, String> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    let text = value
        .as_str()
        .ok_or_else(|| format!("{}: {key} 必须是字符串", path.display()))?;
    if text.contains('\u{0}') {
        return Err(format!("{}: {key} 含非法字符", path.display()));
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > max_chars {
        return Err(format!("{}: {key} 超过最大长度", path.display()));
    }
    Ok(Some(trimmed.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_local_first() {
        let config = Config::parse("{}", Path::new("config.json")).expect("empty");
        assert_eq!(config.backend, "local-markdown");
        assert!(config.workspace.is_none());
        assert!(config.tracker_root.is_none());
        assert!(!config.read_only);
    }

    #[test]
    fn parses_backend_workspace_and_read_only() {
        let config = Config::parse(
            r#"{"backend":"github-issues","workspace":"D:/work/a","tracker_root":".scratch","read_only":true}"#,
            Path::new("config.json"),
        )
        .expect("config");
        assert_eq!(config.backend, "github-issues");
        assert_eq!(config.workspace.as_deref(), Some(Path::new("D:/work/a")));
        assert_eq!(config.tracker_root.as_deref(), Some(Path::new(".scratch")));
        assert!(config.read_only);
    }

    #[test]
    fn rejects_unknown_fields_and_bad_backend() {
        assert!(Config::parse(r#"{"extra":1}"#, Path::new("c")).is_err());
        assert!(Config::parse(r#"{"backend":"GitHub"}"#, Path::new("c")).is_err());
        assert!(Config::parse(r#"{"read_only":"yes"}"#, Path::new("c")).is_err());
        assert!(Config::parse(r#"{"issues_api_base":"ftp://example"}"#, Path::new("c")).is_err());
    }

    #[test]
    fn runtime_config_falls_back_to_plugin_dir_config() {
        let dir = std::env::temp_dir().join(format!(
            "deck-config-runtime-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        fs::write(dir.join("config"), r#"{"github_token":"gh-runtime"}"#).expect("write config");
        let config = Config::load_runtime(None, Some(&dir)).expect("runtime config");
        assert_eq!(config.github_token.as_deref(), Some("gh-runtime"));

        let explicit = dir.join("explicit.json");
        fs::write(&explicit, r#"{"github_token":"gh-explicit"}"#).expect("write explicit");
        let config = Config::load_runtime(Some(&explicit), Some(&dir)).expect("explicit config");
        assert_eq!(config.github_token.as_deref(), Some("gh-explicit"));
        assert!(Config::load_runtime(None, None)
            .expect("default")
            .github_token
            .is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_issues_repo_api_base_and_secret_tokens() {
        let config = Config::parse(
            r#"{"backend":"gitlab-issues","issues_repo":"group/sub/repo","issues_api_base":"https://gitlab.example.com/api/v4","gitlab_token":"gl-secret"}"#,
            Path::new("config.json"),
        )
        .expect("config");
        assert_eq!(config.backend, "gitlab-issues");
        assert_eq!(config.issues_repo.as_deref(), Some("group/sub/repo"));
        assert_eq!(
            config.issues_api_base.as_deref(),
            Some("https://gitlab.example.com/api/v4")
        );
        assert_eq!(config.gitlab_token.as_deref(), Some("gl-secret"));
        let summary = config.summary();
        assert!(summary.contains("tokens=gitlab"));
        assert!(!summary.contains("gl-secret"));
    }
}
