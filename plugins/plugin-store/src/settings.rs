//! The plugin's own config file.
//!
//! `package/config/config.json` is the template the host copies on install;
//! after that the live copy is whatever `SVCD_CONFIG` points at, and
//! `plugin editconfig plugin-store` is how a user edits it. The format is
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
const KNOWN_KEYS: [&str; 6] = [
    "gitee_base",
    "github_base",
    "github_raw_base",
    "github_token",
    "qiniu_base",
    "release_cache_minutes",
];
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
    /// Reuse window for the release lookup; `Duration::ZERO` disables it.
    pub cache_ttl: Duration,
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
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            github_token: None,
            cache_ttl: Duration::from_secs(DEFAULT_CACHE_MINUTES * 60),
            qiniu_base: QINIU_BASE.into(),
            gitee_base: GITEE_BASE.into(),
            github_base: GITHUB_BASE.into(),
            github_raw_base: GITHUB_RAW_BASE.into(),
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
    pub fn check(path: &Path) -> Result<String, String> {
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

        Ok(format!(
            "cache={}min qiniu={} gitee={} github={} raw={} token={}",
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
        let dir = std::env::temp_dir().join(format!(
            "plugin-store-settings-{tag}-{}",
            std::process::id()
        ));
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
            settings.display_url("https://raw.githubusercontent.com/webxxxxx/plugins/main/plugins/plugin-store/README.md"),
            "https://gitee.com/webxxxxx/plugins/raw/main/plugins/plugin-store/README.md"
        );
        assert_eq!(
            settings
                .display_url("https://github.com/webxxxxx/plugins/tree/main/plugins/plugin-store"),
            "https://gitee.com/webxxxxx/plugins/tree/main/plugins/plugin-store"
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
            moved.display_url("https://github.com/webxxxxx/plugins/tree/main/plugins/plugin-store"),
            "https://gitee.com/acme/widgets/tree/main/plugins/plugin-store"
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
        let result = Settings::check(&path);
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
    fn a_candidate_that_does_not_exist_is_an_error_not_a_pass() {
        // The host writes the candidate before calling; a missing file means
        // something else is wrong, and silently checking the live config would
        // answer "ok" to a config that was never written.
        let dir = temp_dir("missing");
        let error = Settings::check(&dir.join("nope")).expect_err("missing file rejected");
        assert!(!error.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
