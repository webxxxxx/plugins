//! The plugin's own config file.
//!
//! `package/config/config.json` is the template the host copies on install;
//! after that the live copy is whatever `SVCD_CONFIG` points at, and
//! `plugin editconfig store` is how a user edits it. The format is
//! private to this plugin — svcd neither parses nor validates it.
//!
//! ```json
//! {
//!   "github_token": "github_pat_...",
//!   "release_cache_minutes": 15
//! }
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use svcd_plugin::log_warn;

/// How long a resolved release may be reused without asking GitHub again.
/// Zero is allowed and means "always revalidate with the ETag".
pub const DEFAULT_CACHE_MINUTES: u64 = 15;
/// A day is plenty; anything larger is a typo, not a policy.
pub const MAX_CACHE_MINUTES: u64 = 24 * 60;
/// The host's file name for a plugin's active config.
pub const CONFIG_NAME: &str = "config";

/// Every key [`Settings::check`] accepts. A typo (`catalog_sourse`) would
/// otherwise be dropped by the tolerant runtime loader without a word.
const KNOWN_KEYS: [&str; 17] = [
    "catalog_path",
    "gitee_base",
    "github_base",
    "github_raw_base",
    "github_token",
    "gitee_token",
    "host_plugin_bin",
    "mode",
    "publish_branch",
    "publish_gitee_repo",
    "publish_github_repo",
    "publish_local_dir",
    "publish_target",
    "qiniu_base",
    "release_cache_minutes",
    "signing_key_id",
    "signing_key_path",
];

/// Where the catalog comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The original Qiniu → Gitee → GitHub chain.
    Online,
    /// One local directory, with no remote fallback.
    Local,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Online => "online",
            Mode::Local => "local",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "online" => Some(Mode::Online),
            "local" => Some(Mode::Local),
            _ => None,
        }
    }
}

/// Which publish target a request uses when it does not name one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishTargetKind {
    Local,
    Github,
    Gitee,
}

impl PublishTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PublishTargetKind::Local => "local",
            PublishTargetKind::Github => "github",
            PublishTargetKind::Gitee => "gitee",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "local" => Some(PublishTargetKind::Local),
            "github" => Some(PublishTargetKind::Github),
            "gitee" => Some(PublishTargetKind::Gitee),
            _ => None,
        }
    }
}
/// The bucket root that holds `index.json`, the packages and their
/// `SHA256SUMS`. Packages are fetched from here first.
pub const QINIU_BASE: &str = "http://spk.webx.xin";
/// The repository mirror that answers when the bucket does not: its
/// `docs/index.json` is the same catalog, and its `raw/main` tree serves the
/// detail pages.
pub const GITEE_BASE: &str = "https://gitee.com/webxxxxx/plugins";
/// The repository itself: homepage, issues and the source tree.
pub const GITHUB_BASE: &str = "https://github.com/webxxxxx/plugins";
/// The repository's raw endpoint on `main`: `docs/index.json` and the detail
/// markdown. The CDN proxies around it are host names with the same path.
pub const GITHUB_RAW_BASE: &str = "https://raw.githubusercontent.com/webxxxxx/plugins/main";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Read-only GitHub token from the config file. Environment variables and
    /// the legacy `<data_dir>/github-token` file still work as fallbacks.
    pub github_token: Option<String>,
    /// Gitee API token for fork/PR publishing; empty means no API token.
    pub gitee_token: Option<String>,
    /// Reuse window for the release lookup; `Duration::ZERO` disables it.
    pub cache_ttl: Duration,
    /// Online chain or one local catalog directory.
    pub mode: Mode,
    /// Local catalog root: a directory containing `index.json`, or the
    /// `index.json` file itself. Relative paths resolve from the svcd data
    /// directory; absent in local mode defaults to `<svcd data>/catalog`.
    pub catalog_path: Option<String>,
    /// Base URL of the bucket that holds `index.json` and the package bytes,
    /// without a trailing slash. Packages are read from here first.
    pub qiniu_base: String,
    /// Gitee repository URL (owner/repo), without a trailing slash. The
    /// fallback for packages and the first hop for display links.
    pub gitee_base: String,
    /// GitHub repository URL (owner/repo), without a trailing slash: the last
    /// hop for packages and the fallback for display links.
    pub github_base: String,
    /// The repository's raw endpoint on `main`, without a trailing slash.
    pub github_raw_base: String,
    /// Default publish target when a request names none.
    pub publish_target: PublishTargetKind,
    /// Local publish catalog root (packages, index.json, details).
    pub publish_local_dir: Option<String>,
    /// Default GitHub target repository (`owner/repo`); empty means the
    /// official repository derived from `github_base`.
    pub publish_github_repo: Option<String>,
    /// Default Gitee target repository (`owner/repo`); empty means the
    /// official repository derived from `gitee_base`.
    pub publish_gitee_repo: Option<String>,
    /// Branch remote publishing commits to / opens a PR from.
    pub publish_branch: String,
    /// Private-local signing key file; only the path is stored.
    pub signing_key_path: Option<String>,
    /// Optional key id passed to `plugin bundle --key-id`.
    pub signing_key_id: Option<String>,
    /// Host `plugin` CLI used for private signing/verification; empty uses
    /// `SVCD_PLUGIN_BIN` or `plugin` on PATH.
    pub host_plugin_bin: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            github_token: None,
            gitee_token: None,
            cache_ttl: Duration::from_secs(DEFAULT_CACHE_MINUTES * 60),
            mode: Mode::Online,
            catalog_path: None,
            qiniu_base: QINIU_BASE.into(),
            gitee_base: GITEE_BASE.into(),
            github_base: GITHUB_BASE.into(),
            github_raw_base: GITHUB_RAW_BASE.into(),
            publish_target: PublishTargetKind::Local,
            publish_local_dir: None,
            publish_github_repo: None,
            publish_gitee_repo: None,
            publish_branch: "main".into(),
            signing_key_path: None,
            signing_key_id: None,
            host_plugin_bin: None,
        }
    }
}

impl Settings {
    /// Read the active config file, falling back to defaults.
    ///
    /// Two locations are tried: `SVCD_CONFIG` when the host exports it, then
    /// the host's own `<data>/plugins/<id>/config` — the path `editconfig`
    /// writes. A missing file is the normal "not configured" case; an
    /// unreadable one is worth a log line but must not stop the plugin.
    pub fn load(config_path: Option<&Path>, data_dir: &Path) -> Self {
        let candidates: Vec<PathBuf> = match config_path {
            Some(path) => vec![path.to_path_buf(), data_dir.join(CONFIG_NAME)],
            None => vec![data_dir.join(CONFIG_NAME)],
        };
        for path in candidates {
            let text = match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    log_warn!("读取 {} 失败，改用默认值: {error}", path.display());
                    return Self::default();
                }
            };
            return match serde_json::from_str::<Value>(&text) {
                Ok(value) => Self::from_json(&value),
                Err(error) => {
                    log_warn!("{} 不是合法 JSON，改用默认值: {error}", path.display());
                    Self::default()
                }
            };
        }
        Self::default()
    }

    pub fn from_json(value: &Value) -> Self {
        let mut settings = Settings::default();

        if let Some(raw) = value.get("github_token").and_then(Value::as_str) {
            match crate::net::clean_token(raw) {
                Some(token) => settings.github_token = Some(token),
                None if !raw.trim().is_empty() => log_warn!(
                    "配置里的 github_token 不合法（超过 {} 字节或含控制字符），已忽略",
                    crate::net::MAX_TOKEN_BYTES
                ),
                None => {}
            }
        }

        if let Some(minutes) = value.get("release_cache_minutes").and_then(Value::as_u64) {
            let minutes = minutes.min(MAX_CACHE_MINUTES);
            settings.cache_ttl = Duration::from_secs(minutes * 60);
        }

        if let Some(raw) = value.get("gitee_token").and_then(Value::as_str) {
            match crate::net::clean_token(raw) {
                Some(token) => settings.gitee_token = Some(token),
                None if !raw.trim().is_empty() => log_warn!("配置里的 gitee_token 不合法，已忽略"),
                None => {}
            }
        }

        if let Some(raw) = value.get("mode").and_then(Value::as_str) {
            if let Some(mode) = Mode::parse(raw) {
                settings.mode = mode;
            } else if !raw.trim().is_empty() {
                log_warn!("配置里的 mode 只能是 online 或 local（是 {raw:?}），已忽略");
            }
        }
        if let Some(raw) = value.get("catalog_path").and_then(Value::as_str) {
            if !raw.trim().is_empty() {
                settings.catalog_path = Some(raw.trim().to_string());
            }
        }

        if let Some(raw) = value.get("publish_target").and_then(Value::as_str) {
            if let Some(target) = PublishTargetKind::parse(raw) {
                settings.publish_target = target;
            }
        }
        for (key, slot) in [
            ("publish_local_dir", &mut settings.publish_local_dir),
            ("publish_github_repo", &mut settings.publish_github_repo),
            ("publish_gitee_repo", &mut settings.publish_gitee_repo),
            ("signing_key_path", &mut settings.signing_key_path),
            ("signing_key_id", &mut settings.signing_key_id),
            ("host_plugin_bin", &mut settings.host_plugin_bin),
        ] {
            if let Some(raw) = value.get(key).and_then(Value::as_str) {
                let raw = raw.trim();
                if !raw.is_empty() && !raw.chars().any(char::is_control) {
                    *slot = Some(raw.to_string());
                }
            }
        }
        if let Some(raw) = value.get("publish_branch").and_then(Value::as_str) {
            let raw = raw.trim();
            if !raw.is_empty() && valid_branch(raw) {
                settings.publish_branch = raw.to_string();
            }
        }

        if let Some(raw) = value.get("gitee_base").and_then(Value::as_str) {
            if !raw.trim().is_empty() {
                match clean_gitee_base(raw) {
                    Some(base) => settings.gitee_base = base,
                    None => log_warn!(
                        "配置里的 gitee_base 必须是 https://gitee.com/<owner>/<repo>（是 {raw:?}），已忽略"
                    ),
                }
            }
        }

        if let Some(raw) = value.get("qiniu_base").and_then(Value::as_str) {
            match clean_base(raw) {
                Some(base) => {
                    if base.starts_with("http://") {
                        // Allowed on purpose: a bucket without a certificate
                        // still has to be usable. The signature verifies the
                        // bytes; only the list's freshness is exposed.
                        log_warn!(
                            "qiniu_base 用的是 http（{base}）：目录和包都走明文，能开证书就换成 https"
                        );
                    }
                    settings.qiniu_base = base;
                }
                None if !raw.trim().is_empty() => log_warn!(
                    "配置里的 qiniu_base 必须是 http:// 或 https:// 开头的地址（是 {raw:?}），已忽略"
                ),
                None => {}
            }
        }

        for (key, slot) in [
            ("github_base", &mut settings.github_base),
            ("github_raw_base", &mut settings.github_raw_base),
        ] {
            if let Some(raw) = value.get(key).and_then(Value::as_str) {
                if raw.trim().is_empty() {
                    continue;
                }
                match clean_repo_base(raw) {
                    Some(base) => *slot = base,
                    None => {
                        log_warn!("配置里的 {key} 必须是 https:// 开头的地址（是 {raw:?}），已忽略")
                    }
                }
            }
        }

        settings
    }
}

impl Settings {
    /// `--check-config`: what the host runs on a candidate before replacing the
    /// live file. Non-zero exit → 409, `config.last-good` stays.
    ///
    /// Deliberately stricter than [`Settings::from_json`]: the runtime has to
    /// keep working with a half-broken file (it warns and falls back), while the
    /// check is the one moment where a typo can be reported instead of silently
    /// replaced by a default.
    pub fn check(path: &Path, data_dir: &Path) -> Result<String, String> {
        let text =
            fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| format!("{}: 不是合法 JSON：{error}", path.display()))?;
        let Some(object) = value.as_object() else {
            return Err(format!("{}: 顶层必须是一个 JSON 对象", path.display()));
        };

        for key in object.keys() {
            if !KNOWN_KEYS.contains(&key.as_str()) {
                return Err(format!(
                    "{}: 不认识的键 `{key}`（认识的是 {}）",
                    path.display(),
                    KNOWN_KEYS.join(" / ")
                ));
            }
        }

        let mode = match object.get("mode") {
            None => Mode::Online,
            Some(Value::String(raw)) => Mode::parse(raw).ok_or_else(|| {
                format!("mode 只能是 online 或 local（是 {raw:?}）")
            })?,
            Some(other) => return Err(format!("mode 必须是字符串（是 {other}）")),
        };
        let catalog_path = match object.get("catalog_path") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) if raw.trim().is_empty() => None,
            Some(Value::String(raw)) => {
                if raw.chars().any(char::is_control) || raw.chars().count() > 2048 {
                    return Err("catalog_path 不合法（过长或含控制字符）".into());
                }
                Some(raw.trim().to_string())
            }
            Some(other) => return Err(format!("catalog_path 必须是字符串（是 {other}）")),
        };
        match mode {
            Mode::Local => {
                let file = match catalog_path.as_deref() {
                    Some(raw) => Some(resolve_catalog_file(data_dir, raw)?),
                    // No explicit path: the default `<svcd data>/catalog` may
                    // not exist before the first local publish. If it exists,
                    // validate its content like an explicit path.
                    None => {
                        let default_dir = data_dir.join("catalog");
                        if default_dir.exists() {
                            Some(resolve_catalog_file(data_dir, "catalog")?)
                        } else {
                            None
                        }
                    }
                };
                if let Some(file) = file {
                    let text = fs::read_to_string(&file)
                        .map_err(|error| format!("读取 {} 失败：{error}", file.display()))?;
                    crate::catalog::parse_json_local(&text, file.parent().unwrap_or(data_dir))
                        .map_err(|error| format!("catalog_path 内容不合法：{error}"))?;
                }
            }
            Mode::Online => {}
        }

        let publish_target = match object.get("publish_target") {
            None => PublishTargetKind::Local,
            Some(Value::String(raw)) => PublishTargetKind::parse(raw).ok_or_else(|| {
                format!("publish_target 只能是 local、github 或 gitee（是 {raw:?}）")
            })?,
            Some(other) => return Err(format!("publish_target 必须是字符串（是 {other}）")),
        };
        let mut publish_fields: Vec<(&str, String)> = Vec::new();
        for key in [
            "publish_local_dir",
            "publish_github_repo",
            "publish_gitee_repo",
            "publish_branch",
            "signing_key_path",
            "signing_key_id",
            "host_plugin_bin",
        ] {
            let value = match object.get(key) {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(raw)) if raw.trim().is_empty() => String::new(),
                Some(Value::String(raw)) => {
                    if raw.trim().chars().any(char::is_control) || raw.trim().chars().count() > 2048 {
                        return Err(format!("{key} 不合法（过长或含控制字符）"));
                    }
                    raw.trim().to_string()
                }
                Some(other) => return Err(format!("{key} 必须是字符串（是 {other}）")),
            };
            publish_fields.push((key, value));
        }
        let field = |name: &str| -> &str {
            publish_fields
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.as_str())
                .unwrap_or("")
        };
        let publish_branch = if field("publish_branch").is_empty() {
            "main".to_string()
        } else if valid_branch(field("publish_branch")) {
            field("publish_branch").to_string()
        } else {
            return Err(format!(
                "publish_branch 不是合法分支名（是 {:?}）",
                field("publish_branch")
            ));
        };
        for (key, value) in [
            ("publish_github_repo", field("publish_github_repo")),
            ("publish_gitee_repo", field("publish_gitee_repo")),
        ] {
            if !value.is_empty() && !valid_repo(value) {
                return Err(format!("{key} 必须是 owner/repo（是 {value:?}）"));
            }
        }
        let publish_local_dir = if field("publish_local_dir").is_empty() {
            None
        } else {
            let dir = resolve_path(data_dir, field("publish_local_dir"));
            if dir.exists() && !dir.is_dir() {
                return Err(format!(
                    "publish_local_dir 必须是目录或尚不存在（是 {}）",
                    dir.display()
                ));
            }
            Some(dir)
        };
        let signing_key = if field("signing_key_path").is_empty() {
            None
        } else {
            let path = resolve_path(data_dir, field("signing_key_path"));
            if !path.is_file() {
                return Err(format!("signing_key_path 指向的文件不存在: {}", path.display()));
            }
            if let Some(dir) = publish_local_dir.as_ref() {
                if path.starts_with(dir) {
                    return Err("signing_key_path 不能放在 publish_local_dir / catalog 目录里".into());
                }
            }
            Some(path)
        };
        let host_bin = field("host_plugin_bin");
        if !host_bin.is_empty() && (host_bin.contains(['/', '\\']) || host_bin.starts_with('.')) {
            let path = resolve_path(data_dir, host_bin);
            if !path.is_file() {
                return Err(format!("host_plugin_bin 指向的文件不存在: {}", path.display()));
            }
        }
        let gitee_token = match object.get("gitee_token") {
            None => None,
            Some(Value::String(raw)) => match crate::net::clean_token(raw) {
                Some(token) => Some(token),
                None if raw.trim().is_empty() => None,
                None => return Err("gitee_token 不合法：最多 512 字节且不能有控制字符".into()),
            },
            Some(other) => return Err(format!("gitee_token 必须是字符串（是 {other}）")),
        };

        if let Some(raw) = object.get("release_cache_minutes") {
            match raw.as_u64() {
                Some(minutes) if minutes <= MAX_CACHE_MINUTES => {}
                Some(minutes) => {
                    return Err(format!(
                        "release_cache_minutes ≤ {MAX_CACHE_MINUTES}（是 {minutes}）"
                    ))
                }
                None => return Err(format!("release_cache_minutes 必须是整数（是 {raw}）")),
            }
        }

        let token = match object.get("github_token") {
            None => None,
            Some(Value::String(raw)) => match crate::net::clean_token(raw) {
                Some(token) => Some(token),
                None if raw.trim().is_empty() => None,
                None => {
                    return Err(format!(
                        "github_token 不合法：最多 {} 字节，且不能有控制字符",
                        crate::net::MAX_TOKEN_BYTES
                    ))
                }
            },
            Some(other) => return Err(format!("github_token 必须是字符串（是 {other}）")),
        };

        let gitee_base = match object.get("gitee_base") {
            None => GITEE_BASE.to_string(),
            Some(Value::String(raw)) if raw.trim().is_empty() => GITEE_BASE.to_string(),
            Some(Value::String(raw)) => clean_gitee_base(raw).ok_or_else(|| {
                format!("gitee_base 必须是 https://gitee.com/<owner>/<repo>（是 {raw:?}）")
            })?,
            Some(other) => return Err(format!("gitee_base 必须是字符串（是 {other}）")),
        };

        let qiniu_base = match object.get("qiniu_base") {
            None => QINIU_BASE.to_string(),
            Some(Value::String(raw)) if raw.trim().is_empty() => QINIU_BASE.to_string(),
            Some(Value::String(raw)) => clean_base(raw).ok_or_else(|| {
                format!("qiniu_base 必须是 http:// 或 https:// 开头的地址（是 {raw:?}）")
            })?,
            Some(other) => return Err(format!("qiniu_base 必须是字符串（是 {other}）")),
        };

        let mut github_base = GITHUB_BASE.to_string();
        let mut github_raw_base = GITHUB_RAW_BASE.to_string();
        for (key, slot) in [
            ("github_base", &mut github_base),
            ("github_raw_base", &mut github_raw_base),
        ] {
            match object.get(key) {
                None => {}
                Some(Value::String(raw)) if raw.trim().is_empty() => {}
                Some(Value::String(raw)) => {
                    *slot = clean_repo_base(raw)
                        .ok_or_else(|| format!("{key} 必须是 https:// 开头的地址（是 {raw:?}）"))?;
                }
                Some(other) => return Err(format!("{key} 必须是字符串（是 {other}）")),
            }
        }

        let catalog_display = if mode == Mode::Local {
            let raw = catalog_path.as_deref().unwrap_or("catalog");
            resolve_catalog_file(data_dir, raw)
                .unwrap_or_else(|_| data_dir.join("catalog").join("index.json"))
                .display()
                .to_string()
        } else {
            "(remote)".into()
        };
        Ok(format!(
            "mode={} catalog={} publish={} branch={} key={} gitee_token={} cache={}min qiniu={} gitee={} github={} raw={} token={}",
            mode.as_str(),
            catalog_display,
            publish_target.as_str(),
            publish_branch,
            if signing_key.is_some() { "set" } else { "none" },
            if gitee_token.is_some() { "set" } else { "none" },
            object
                .get("release_cache_minutes")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_CACHE_MINUTES),
            qiniu_base,
            gitee_base,
            github_base,
            github_raw_base,
            if token.is_some() { "set" } else { "none" },
        ))
    }

    /// The configured local catalog file, validated. Relative paths resolve
    /// from the svcd data directory; an absent path defaults to `data/catalog`.
    pub fn local_catalog_file(&self, data_dir: &Path) -> Result<PathBuf, String> {
        let raw = self
            .catalog_path
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("catalog");
        resolve_catalog_file(data_dir, raw)
    }

    pub fn local_catalog_root(&self, data_dir: &Path) -> Result<PathBuf, String> {
        let file = self.local_catalog_file(data_dir)?;
        file.parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("{} 没有父目录", file.display()))
    }

    /// Official GitHub repository (`owner/repo`) derived from `github_base`.
    pub fn official_github_repo(&self) -> Option<String> {
        repo_from_base(&self.github_base)
    }

    /// Official Gitee repository (`owner/repo`) derived from `gitee_base`.
    pub fn official_gitee_repo(&self) -> Option<String> {
        repo_from_base(&self.gitee_base)
    }


    /// The Gitee URL for a display link (homepage, `detailUrl`, issue, author).
    ///
    /// Display links go **Gitee first, GitHub second**: the catalog is generated
    /// for GitHub, so its links point at `raw.githubusercontent.com` /
    /// `github.com`, which are dead on the networks this store exists for. The
    /// same repository is mirrored on Gitee, so every known GitHub URL is
    /// rewritten here; a third-party URL is left exactly as declared. The
    /// configured `github_*` bases are the patterns, the Gitee base is the
    /// target — moving a mirror is a config edit, not a rebuild.
    pub fn display_url(&self, url: &str) -> String {
        let gitee = self.gitee_base.trim_end_matches('/');
        let raw = format!("{}/", self.github_raw_base.trim_end_matches('/'));
        let repo = self.github_base.trim_end_matches('/');
        if let Some(rest) = url.strip_prefix(&raw) {
            return format!("{gitee}/raw/main/{rest}");
        }
        for prefix in [
            format!("{repo}/raw/refs/heads/main/"),
            format!("{repo}/raw/main/"),
        ] {
            if let Some(rest) = url.strip_prefix(&prefix) {
                return format!("{gitee}/raw/main/{rest}");
            }
        }
        if let Some(rest) = url.strip_prefix(repo) {
            return format!("{gitee}{rest}");
        }
        // The owner profile (`https://github.com/<owner>`) keeps its shape:
        // only the host and the owner are mapped.
        if let Some((owner_url, rest)) = self.owner_profile(url) {
            return format!("{owner_url}{rest}");
        }
        url.to_string()
    }

    /// `(gitee profile for the configured owner, the URL's tail after the
    /// GitHub owner profile)`, when `url` points at that owner.
    fn owner_profile<'a>(&self, url: &'a str) -> Option<(String, &'a str)> {
        let github = self.github_base.strip_prefix("https://")?;
        let (host, path) = github.split_once('/')?;
        let owner = path.split('/').next()?;
        let profile = format!("https://{host}/{owner}");
        let rest = url.strip_prefix(&profile)?;
        let gitee_host = self
            .gitee_base
            .strip_prefix("https://")
            .map(|after| after.split('/').next().unwrap_or("gitee.com"))
            .unwrap_or("gitee.com");
        Some((format!("https://{gitee_host}/{owner}"), rest))
    }
}

/// Resolve a config path relative to the plugin data directory.
pub fn resolve_path(data_dir: &Path, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        data_dir.join(path)
    }
}

/// Resolve `catalog_path` to the actual `index.json` file. Both a directory
/// containing it and a direct `index.json` path are accepted.
fn resolve_catalog_file(data_dir: &Path, raw: &str) -> Result<PathBuf, String> {
    let path = resolve_path(data_dir, raw.trim());
    if path.is_file() {
        if path.file_name().and_then(|name| name.to_str()) != Some("index.json") {
            return Err(format!(
                "catalog_path 必须指向目录或 index.json 文件（是 {}）",
                path.display()
            ));
        }
        return Ok(path);
    }
    if path.is_dir() {
        let file = path.join("index.json");
        if file.is_file() {
            return Ok(file);
        }
        return Err(format!("catalog_path 目录里没有 index.json：{}", path.display()));
    }
    // A missing path: accept an explicit index.json spelling as the file it
    // names, and report the same readable error for both shapes.
    let file = if path.file_name().and_then(|name| name.to_str()) == Some("index.json") {
        path.clone()
    } else {
        path.join("index.json")
    };
    Err(format!("本地 catalog 不存在：{}", file.display()))
}

fn valid_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 128
        && !branch.starts_with('-')
        && !branch.contains("..")
        && !branch.ends_with('/')
        && branch
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '/'))
}

fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let owner = parts.next().unwrap_or("");
    let name = parts.next().unwrap_or("");
    parts.next().is_none()
        && !owner.is_empty()
        && !name.is_empty()
        && owner.len() <= 64
        && name.len() <= 100
        && owner
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'))
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.'))
}

fn repo_from_base(base: &str) -> Option<String> {
    let rest = base.trim_end_matches('/').strip_prefix("https://")?;
    let (_, path) = rest.split_once('/')?;
    let mut parts = path.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() || owner.is_empty() || repo.is_empty() {
        return None;
    }
    let repo = repo.trim_end_matches(".git");
    Some(format!("{owner}/{repo}"))
}

/// Normalise the Gitee repository base. The downstream URLs are built as
/// `<base>/raw/main/docs/...`, so a profile URL (no repository segment) is not
/// enough and is rejected instead of producing a silently broken catalog.
fn clean_gitee_base(raw: &str) -> Option<String> {
    let base = raw.trim().trim_end_matches('/');
    if base.len() > 512 {
        return None;
    }
    let rest = base.strip_prefix("https://")?;
    if rest.is_empty()
        || rest.contains(['?', '#', '@'])
        || rest
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    let (host, path) = rest.split_once('/')?;
    if host.is_empty()
        || host.starts_with('[')
        || host.contains(':')
        || !host
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '.'))
    {
        return None;
    }
    let segments: Vec<&str> = path.split('/').collect();
    // Gitee is `<owner>/<repo>`; a profile URL has only the owner segment and
    // would build `<profile>/raw/main/...`, which is not a repository.
    if segments.len() != 2
        || segments
            .iter()
            .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
    {
        return None;
    }
    Some(base.to_string())
}

/// Normalise a repository base (`github_base` / `github_raw_base`): https, no
/// trailing slash, no query, and no whitespace.
fn clean_repo_base(raw: &str) -> Option<String> {
    let base = raw.trim().trim_end_matches('/');
    if base.len() > 512 || base.starts_with("http://") {
        return None;
    }
    let host = base.strip_prefix("https://")?;
    if host.is_empty()
        || host.contains(['?', '#', '@'])
        || host
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    Some(base.to_string())
}

/// Normalise the bucket base: http or https, no trailing slash, and tolerate a
/// pasted `…/index.json` (that is the URL people test with).
///
/// The scheme is kept as given: the store's parsing policy follows it, so an
/// http bucket is not silently upgraded to a URL its certificate cannot serve.
fn clean_base(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let base = trimmed.strip_suffix("/index.json").unwrap_or(trimmed);
    let base = base.trim_end_matches('/');
    if base.len() > 512 {
        return None;
    }
    let host = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))?;
    if host.is_empty()
        || host
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    Some(base.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("store-settings-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_hosts_config_file_is_found_without_svcd_config() {
        let dir = temp_dir("host");
        fs::write(
            dir.join(CONFIG_NAME),
            r#"{"github_token":"from-config","release_cache_minutes":5}"#,
        )
        .unwrap();
        let settings = Settings::load(None, &dir);
        assert_eq!(settings.github_token.as_deref(), Some("from-config"));
        assert_eq!(settings.cache_ttl, Duration::from_secs(5 * 60));

        // SVCD_CONFIG wins when the host exports it.
        let other = dir.join("other.json");
        fs::write(&other, r#"{"github_token":"from-env-var"}"#).unwrap();
        let settings = Settings::load(Some(&other), &dir);
        assert_eq!(settings.github_token.as_deref(), Some("from-env-var"));

        // Broken JSON falls back instead of failing the plugin.
        fs::write(dir.join(CONFIG_NAME), "{").unwrap();
        assert_eq!(Settings::load(None, &dir), Settings::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn defaults_apply_when_keys_are_absent() {
        let settings = Settings::from_json(&serde_json::json!({}));
        assert_eq!(settings.github_token, None);
        assert_eq!(
            settings.cache_ttl,
            Duration::from_secs(DEFAULT_CACHE_MINUTES * 60)
        );
    }

    #[test]
    fn the_token_is_trimmed_and_a_bad_one_is_dropped() {
        let settings =
            Settings::from_json(&serde_json::json!({ "github_token": "  github_pat_x\n" }));
        assert_eq!(settings.github_token.as_deref(), Some("github_pat_x"));

        let settings = Settings::from_json(&serde_json::json!({ "github_token": "bad\u{7}token" }));
        assert_eq!(settings.github_token, None);

        let settings = Settings::from_json(&serde_json::json!({ "github_token": 42 }));
        assert_eq!(settings.github_token, None);
    }

    #[test]
    fn every_base_has_a_working_default_so_an_empty_config_still_works() {
        let settings = Settings::from_json(&serde_json::json!({}));
        assert_eq!(settings.qiniu_base, QINIU_BASE);
        assert_eq!(settings.gitee_base, GITEE_BASE);
        assert_eq!(settings.github_base, GITHUB_BASE);
        assert_eq!(settings.github_raw_base, GITHUB_RAW_BASE);
        assert_eq!(
            Settings::default().qiniu_base,
            QINIU_BASE,
            "the shipped template is the same as the code default"
        );

        // Empty strings mean "use the default", not "disable the hop".
        let settings = Settings::from_json(&serde_json::json!({
            "qiniu_base": "",
            "gitee_base": " ",
            "github_base": "",
            "github_raw_base": "",
        }));
        assert_eq!(settings.qiniu_base, QINIU_BASE);
        assert_eq!(settings.gitee_base, GITEE_BASE);
        assert_eq!(settings.github_base, GITHUB_BASE);
        assert_eq!(settings.github_raw_base, GITHUB_RAW_BASE);
    }

    #[test]
    fn a_moved_github_base_is_accepted_and_a_bad_one_is_ignored() {
        let base = |value: serde_json::Value| {
            Settings::from_json(&serde_json::json!({ "github_base": value })).github_base
        };
        assert_eq!(
            base(serde_json::json!("https://github.com/acme/widgets/")),
            "https://github.com/acme/widgets"
        );
        assert_eq!(
            base(serde_json::json!("http://github.com/acme/widgets")),
            GITHUB_BASE
        );
        assert_eq!(base(serde_json::json!(3)), GITHUB_BASE);

        let raw_base = |value: serde_json::Value| {
            Settings::from_json(&serde_json::json!({ "github_raw_base": value })).github_raw_base
        };
        assert_eq!(
            raw_base(serde_json::json!(
                "https://raw.example.com/acme/widgets/main"
            )),
            "https://raw.example.com/acme/widgets/main"
        );
        assert_eq!(raw_base(serde_json::json!("not a url")), GITHUB_RAW_BASE);
    }

    #[test]
    fn the_gitee_base_defaults_to_the_official_repository_and_is_normalised() {
        let base = |value: serde_json::Value| {
            Settings::from_json(&serde_json::json!({ "gitee_base": value })).gitee_base
        };
        assert_eq!(base(serde_json::json!("")), GITEE_BASE);
        assert_eq!(base(serde_json::json!("  ")), GITEE_BASE);
        assert_eq!(
            base(serde_json::json!("https://gitee.com/webxxxxx/plugins/")),
            "https://gitee.com/webxxxxx/plugins"
        );
        assert_eq!(
            base(serde_json::json!("https://gitee.com/mirror/plugins")),
            "https://gitee.com/mirror/plugins"
        );
        // A profile URL has no repository segment, so `<base>/raw/main/...`
        // would point at the profile, not the catalog.
        assert_eq!(
            base(serde_json::json!("https://gitee.com/webxxxxx")),
            GITEE_BASE
        );
        assert_eq!(
            base(serde_json::json!("http://gitee.com/webxxxxx/plugins")),
            GITEE_BASE
        );
        assert_eq!(
            base(serde_json::json!("https://gitee.com/../plugins")),
            GITEE_BASE
        );
        assert_eq!(base(serde_json::json!(42)), GITEE_BASE);
    }

    #[test]
    fn display_links_always_prefer_gitee_then_fall_back_to_github() {
        // One rule, no setting: a GitHub display link is rewritten to Gitee,
        // and a URL outside the known mirrors is left alone.
        let settings = Settings::default();
        assert_eq!(
            settings.display_url(
                "https://raw.githubusercontent.com/webxxxxx/plugins/main/plugins/store/README.md"
            ),
            "https://gitee.com/webxxxxx/plugins/raw/main/plugins/store/README.md"
        );
        assert_eq!(
            settings.display_url("https://github.com/webxxxxx/plugins/tree/main/plugins/store"),
            "https://gitee.com/webxxxxx/plugins/tree/main/plugins/store"
        );
        assert_eq!(
            settings.display_url("https://github.com/webxxxxx/plugins/issues"),
            "https://gitee.com/webxxxxx/plugins/issues"
        );
        assert_eq!(
            settings.display_url("https://github.com/webxxxxx"),
            "https://gitee.com/webxxxxx"
        );
        assert_eq!(
            settings.display_url("https://example.com/demo/README.md"),
            "https://example.com/demo/README.md"
        );

        // Moving the mirror moves the rewritten links.
        let moved = Settings {
            gitee_base: "https://gitee.com/acme/widgets".into(),
            ..Settings::default()
        };
        assert_eq!(
            moved.display_url("https://github.com/webxxxxx/plugins/tree/main/plugins/store"),
            "https://gitee.com/acme/widgets/tree/main/plugins/store"
        );
    }

    #[test]
    fn the_qiniu_base_keeps_its_scheme_and_is_normalised() {
        let base = |value: serde_json::Value| {
            Settings::from_json(&serde_json::json!({ "qiniu_base": value })).qiniu_base
        };
        assert_eq!(
            base(serde_json::json!("https://dl.example.com/")),
            "https://dl.example.com"
        );
        // People paste the URL they just tested in a browser.
        assert_eq!(
            base(serde_json::json!("https://dl.example.com/index.json")),
            "https://dl.example.com"
        );
        assert_eq!(
            base(serde_json::json!("  https://dl.example.com//  ")),
            "https://dl.example.com"
        );
        // A bucket without a certificate stays reachable, and stays http: the
        // parsing policy follows what the user actually has.
        assert_eq!(
            base(serde_json::json!("http://dl.example.com/")),
            "http://dl.example.com"
        );
        // A bad value falls back to the shipped bucket instead of disabling
        // the first hop.
        assert_eq!(base(serde_json::json!("dl.example.com")), QINIU_BASE);
        assert_eq!(base(serde_json::json!("ftp://dl.example.com")), QINIU_BASE);
        assert_eq!(base(serde_json::json!("https://")), QINIU_BASE);
        assert_eq!(base(serde_json::json!("")), QINIU_BASE);
        assert_eq!(base(serde_json::json!(42)), QINIU_BASE);
    }

    #[test]
    fn the_cache_window_is_bounded_and_zero_disables_it() {
        let minutes = |value: u64| {
            Settings::from_json(&serde_json::json!({ "release_cache_minutes": value })).cache_ttl
        };
        assert_eq!(minutes(5), Duration::from_secs(5 * 60));
        assert_eq!(minutes(0), Duration::ZERO);
        assert_eq!(
            minutes(100_000),
            Duration::from_secs(MAX_CACHE_MINUTES * 60)
        );
    }

    /// Write `body` and run the check the host runs before replacing the config.
    fn check(tag: &str, body: &str) -> Result<String, String> {
        let dir = temp_dir(tag);
        let path = dir.join(CONFIG_NAME);
        fs::write(&path, body).unwrap();
        let result = Settings::check(&path, &dir);
        let _ = fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn the_shipped_template_passes_the_check() {
        let summary = check("template", include_str!("../package/config/config.json"))
            .expect("the packaged template is a valid config");
        assert!(summary.contains("qiniu=http://spk.webx.xin"), "{summary}");
        assert!(
            summary.contains("gitee=https://gitee.com/webxxxxx/plugins"),
            "{summary}"
        );
    }

    #[test]
    fn a_typo_in_a_key_is_reported_not_ignored() {
        // The runtime loader drops unknown keys without a word; the check is the
        // only place where `catalog_sourse` can be caught.
        let error = check("typo", r#"{"catalog_sourse":"qiniu"}"#).expect_err("typo rejected");
        assert!(error.contains("不认识的键 `catalog_sourse`"), "{error}");
    }

    #[test]
    fn an_empty_bucket_means_the_shipped_mirror() {
        let summary = check("qiniu-empty", r#"{"qiniu_base":""}"#)
            .expect("an empty base is the default, not a broken first hop");
        assert!(summary.contains("qiniu=http://spk.webx.xin"), "{summary}");

        let summary = check("qiniu-ok", r#"{"qiniu_base":"https://dl.example.com"}"#)
            .expect("a moved bucket is a config edit");
        assert!(
            summary.contains("qiniu=https://dl.example.com"),
            "{summary}"
        );
    }

    #[test]
    fn a_bad_token_or_base_fails_instead_of_falling_back() {
        let error = check("token", r#"{"github_token":"bad\u0007token"}"#).expect_err("token");
        assert!(error.contains("github_token 不合法"), "{error}");

        let error = check("gitee", r#"{"gitee_base":"https://gitee.com/onlyowner"}"#)
            .expect_err("gitee needs owner/repo");
        assert!(error.contains("gitee_base 必须是"), "{error}");

        let error = check("cache", r#"{"release_cache_minutes":100000}"#).expect_err("cache");
        assert!(error.contains("release_cache_minutes ≤"), "{error}");

        // The old key is gone: --check-config names it instead of ignoring it.
        let error = check("source", r#"{"catalog_source":"gitee2"}"#).expect_err("source");
        assert!(error.contains("不认识的键"), "{error}");

        let error =
            check("github", r#"{"github_base":"http://github.com/o/r"}"#).expect_err("https only");
        assert!(error.contains("github_base 必须是"), "{error}");
    }

    #[test]
    fn local_mode_requires_a_valid_catalog_and_online_ignores_it() {
        let dir = temp_dir("local-mode");
        let catalog = dir.join("catalog");
        fs::create_dir_all(&catalog).unwrap();
        let index = catalog.join("index.json");
        let valid = serde_json::json!({
            "schema": 1,
            "packages": [{
                "plugin": "demo",
                "version": "1.0.0",
                "platform": "x86_64-pc-windows-msvc",
                "url": "packages/demo-1.0.0-x86_64-pc-windows-msvc.spk"
            }]
        })
        .to_string();
        fs::write(&index, &valid).unwrap();
        let check = |body: serde_json::Value| {
            let path = dir.join("candidate");
            fs::write(&path, body.to_string()).unwrap();
            Settings::check(&path, &dir)
        };
        let summary = check(serde_json::json!({"mode":"local","catalog_path":catalog.to_string_lossy()}))
            .expect("directory with valid index");
        assert!(summary.contains("mode=local"), "{summary}");
        check(serde_json::json!({"mode":"local","catalog_path":index.to_string_lossy()}))
            .expect("direct index.json path");

        // An absent catalog_path defaults to `<data>/catalog`; the existing
        // default catalog above is validated.
        let summary = check(serde_json::json!({"mode":"local"})).expect("default catalog path");
        assert!(summary.contains("mode=local"), "{summary}");
        let error = check(serde_json::json!({"mode":"local","catalog_path":dir.join("missing").to_string_lossy()}))
            .unwrap_err();
        assert!(error.contains("不存在") || error.contains("index.json"), "{error}");
        fs::write(&index, "{").unwrap();
        let error = check(serde_json::json!({"mode":"local","catalog_path":catalog.to_string_lossy()}))
            .unwrap_err();
        assert!(error.contains("内容不合法") || error.contains("JSON"), "{error}");
        let error = check(serde_json::json!({"mode":"remote"})).unwrap_err();
        assert!(error.contains("mode"), "{error}");
        check(serde_json::json!({"mode":"online"})).expect("online allows empty catalog_path");
        check(serde_json::json!({"mode":"online","catalog_path":""}))
            .expect("online allows an empty catalog_path");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn publish_config_rejects_bad_targets_and_key_inside_the_catalog() {
        let dir = temp_dir("publish-config");
        let catalog = dir.join("catalog");
        fs::create_dir_all(&catalog).unwrap();
        fs::write(
            catalog.join("index.json"),
            r#"{"schema":1,"packages":[{"plugin":"demo","version":"1.0.0","platform":"x86_64-pc-windows-msvc","url":"packages/demo.spk"}]}"#,
        )
        .unwrap();
        let key = dir.join("signing.pem");
        fs::write(&key, "key").unwrap();
        let check = |body: serde_json::Value| {
            let path = dir.join("candidate");
            fs::write(&path, body.to_string()).unwrap();
            Settings::check(&path, &dir)
        };
        check(serde_json::json!({
            "publish_target":"local",
            "publish_local_dir":catalog.to_string_lossy(),
            "publish_branch":"main",
            "publish_github_repo":"acme/plugins",
            "signing_key_path":key.to_string_lossy(),
            "host_plugin_bin":"plugin"
        }))
        .expect("valid publish config");
        let error = check(serde_json::json!({"publish_target":"ftp"})).unwrap_err();
        assert!(error.contains("publish_target"), "{error}");
        let inside_key = catalog.join("key.pem");
        std::fs::write(&inside_key, "key").unwrap();
        let error = check(serde_json::json!({
            "publish_local_dir":catalog.to_string_lossy(),
            "signing_key_path":inside_key.to_string_lossy()
        }))
        .unwrap_err();
        assert!(error.contains("不能放在"), "{error}");
        let error = check(serde_json::json!({"publish_branch":"-bad"})).unwrap_err();
        assert!(error.contains("publish_branch"), "{error}");
        let error = check(serde_json::json!({"publish_github_repo":"not a repo"})).unwrap_err();
        assert!(error.contains("publish_github_repo"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_candidate_that_does_not_exist_is_an_error_not_a_pass() {
        // The host writes the candidate before calling; a missing file means
        // something else is wrong, and silently checking the live config would
        // answer "ok" to a config that was never written.
        let dir = temp_dir("missing");
        let error =
            Settings::check(&dir.join("nope"), &dir).expect_err("missing file rejected");
        assert!(!error.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
