// store - the host-managed catalog/download backend for the plugin store.
//
// It does six things: read a generated Markdown table, cache it locally,
// filter by the host's compat facts, download one package, hand the bytes
// to the host's own /api/v1/plugins install endpoint, and look up a GitHub
// release asset so svcd can upgrade itself without linking TLS. Signature and
// platform checks stay in the daemon.

mod catalog;
mod download;
mod net;
mod publish;
mod release;
mod settings;
mod sync;

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde_json::{json, Value};
use svcd_plugin::{log_error, log_info, log_warn, Cancel, Context, Exit, Plugin, ToolOutcome};

const PAGE_SIZE: usize = catalog::PAGE_SIZE;
const REFRESH_AFTER: Duration = Duration::from_secs(6 * 60 * 60);
/// How long a `cache: false` search waits for the catalog fetch before it
/// answers from the cache with a note. A slow mirror must not hold the call:
/// the fetch keeps running in its thread and the next search sees its result.
const SEARCH_SYNC_WAIT: Duration = Duration::from_secs(8);
const SEARCH_SYNC_POLL: Duration = Duration::from_millis(100);
/// Where the generated catalog is fetched from, in order.
///
/// GitHub raw first: it serves the branch as it is, with no quota. Then two
/// stateless raw proxies (`raw.githack.com`, `cdn.statically.io`) for networks
/// where GitHub is blocked. jsDelivr sits last of the mirrors: its branch URLs
/// are cached for a week (`max-age=604800`) and in practice it kept serving
/// last week's table even after the release workflow purged it
/// (`https://purge.jsdelivr.net/...`), sometimes as a 301 back to raw. It is
/// still worth trying when nothing else answers, because a stale list is
/// better than no list — `catalog::is_older` keeps it from overwriting a newer
/// one.
///
/// The GitHub REST API is deliberately not a source: it is the same network as
/// raw (so it does not add reachability), it caps unauthenticated callers at 60
/// requests an hour per IP, and the Markdown file is generated from it anyway.
/// The enriched catalog first: display name, summary, author, publisher,
/// detail URL and icon. It is generated next to the Markdown table and has the
/// same rows, so a store that cannot reach it falls back to the old view rather
/// than to an empty page.
/// The GitHub tier of the catalog chain. `{raw}` is `github_raw_base`, while the
/// CDN hosts keep their invariant host name and take `{owner}` / `{repo}`: a
/// mirror that moves only needs a config edit for the first hop.
const CATALOG_TEMPLATES: &[&str] = &[
    "{raw}/docs/index.json",
    "https://raw.githack.com/{owner}/{repo}/main/docs/index.json",
    "https://cdn.statically.io/gh/{owner}/{repo}/main/docs/index.json",
    "https://cdn.jsdelivr.net/gh/{owner}/{repo}@main/docs/index.json",
    "https://fastly.jsdelivr.net/gh/{owner}/{repo}@main/docs/index.json",
    "https://gcore.jsdelivr.net/gh/{owner}/{repo}@main/docs/index.json",
    "https://github.com/{owner}/{repo}/raw/refs/heads/main/docs/index.json",
];

/// The changelog is a catalog artifact: generated next to `docs/index.json`
/// by the release workflow, mirrored to Gitee and uploaded to Qiniu beside
/// `index.json`. Reading it here — instead of calling the GitHub API — is what
/// lets a network where github.com is unreachable still show release notes.
/// One file per plugin: `plugins/<id>/changelog.json` in the source tree,
/// `changelog/<id>.json` under the Qiniu bucket. A per-plugin file keeps one
/// plugin's notes from growing into a catalog-wide document a reader would
/// download whole to show five lines (#448).
const CHANGELOG_TEMPLATES: &[&str] = &[
    "{raw}/plugins/{id}/changelog.json",
    "https://raw.githack.com/{owner}/{repo}/main/plugins/{id}/changelog.json",
    "https://cdn.statically.io/gh/{owner}/{repo}/main/plugins/{id}/changelog.json",
    "https://cdn.jsdelivr.net/gh/{owner}/{repo}@main/plugins/{id}/changelog.json",
    "https://fastly.jsdelivr.net/gh/{owner}/{repo}@main/plugins/{id}/changelog.json",
    "https://gcore.jsdelivr.net/gh/{owner}/{repo}@main/plugins/{id}/changelog.json",
    "https://github.com/{owner}/{repo}/raw/refs/heads/main/plugins/{id}/changelog.json",
];

/// svcd's own notes are the same artifact shape, served from `changelog/svcd.json`
/// beside the plugin files: the path is identical on GitHub, Gitee and the
/// Qiniu bucket, so the check-update dialog reads it through one chain.
const CORE_CHANGELOG_TEMPLATES: &[&str] = &[
    "{raw}/changelog/svcd.json",
    "https://raw.githack.com/{owner}/{repo}/main/changelog/svcd.json",
    "https://cdn.statically.io/gh/{owner}/{repo}/main/changelog/svcd.json",
    "https://cdn.jsdelivr.net/gh/{owner}/{repo}@main/changelog/svcd.json",
    "https://fastly.jsdelivr.net/gh/{owner}/{repo}@main/changelog/svcd.json",
    "https://gcore.jsdelivr.net/gh/{owner}/{repo}@main/changelog/svcd.json",
    "https://github.com/{owner}/{repo}/raw/refs/heads/main/changelog/svcd.json",
];

/// `(owner, repo)` of the configured GitHub base, for the CDN templates.
fn repo_parts(settings: &settings::Settings) -> (String, String) {
    let base = settings.github_base.trim_end_matches('/');
    match base.rsplit_once('/').and_then(|(rest, repo)| {
        rest.rsplit_once('/')
            .map(|(_, owner)| (owner.to_string(), repo.to_string()))
    }) {
        Some(parts) => parts,
        None => ("webxxxxx".into(), "plugins".into()),
    }
}

/// Fill `{raw}` / `{owner}` / `{repo}` in a source template.
fn expand(template: &str, settings: &settings::Settings) -> String {
    let (owner, repo) = repo_parts(settings);
    template
        .replace("{raw}", settings.github_raw_base.trim_end_matches('/'))
        .replace("{owner}", &owner)
        .replace("{repo}", &repo)
}

/// The plugin id lands in a URL path, so it gets the same shape the host gives
/// a plugin id: no slashes, no dots, nothing that could point at another file.
fn valid_plugin_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

/// One place a catalog can come from. Every hop answers with `index.json`, so
/// there is no per-source parser to pick.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    url: String,
}

impl Source {
    /// A list fetched over https must not point at `http://` downloads; a list
    /// fetched over http is already plaintext, so its http links are allowed.
    fn requires_https(&self) -> bool {
        self.url.starts_with("https://")
    }
}

/// Where the package catalog comes from, in a fixed order:
/// **Qiniu → Gitee → GitHub**.
///
/// Package bytes follow the list they came from, so this order is also where
/// packages are downloaded from. It is not configurable: a wrong base must
/// degrade to the next hop, never to an empty page — `catalog::is_older` still
/// decides whether an answer is fresh enough to replace what is in hand.
fn catalog_sources(settings: &settings::Settings) -> Vec<Source> {
    let mut sources = vec![Source {
        url: format!("{}/index.json", settings.qiniu_base.trim_end_matches('/')),
    }];
    let gitee = settings.gitee_base.trim_end_matches('/');
    sources.push(Source {
        url: format!("{gitee}/raw/main/docs/index.json"),
    });
    sources.extend(CATALOG_TEMPLATES.iter().map(|template| Source {
        url: expand(template, settings),
    }));
    sources
}

/// The same fixed order as the catalog, for `changelog.json`:
/// **Qiniu → Gitee → GitHub**.
fn changelog_sources(settings: &settings::Settings, id: &str, core: bool) -> Vec<String> {
    let templates = if core {
        CORE_CHANGELOG_TEMPLATES
    } else {
        CHANGELOG_TEMPLATES
    };
    let qiniu = settings.qiniu_base.trim_end_matches('/');
    let gitee = settings.gitee_base.trim_end_matches('/');
    let mut urls = vec![if core {
        format!("{qiniu}/changelog/svcd.json")
    } else {
        format!("{qiniu}/changelog/{id}.json")
    }];
    urls.push(if core {
        format!("{gitee}/raw/main/changelog/svcd.json")
    } else {
        format!("{gitee}/raw/main/plugins/{id}/changelog.json")
    });
    urls.extend(
        templates
            .iter()
            .map(|template| expand(template, settings).replace("{id}", id)),
    );
    urls
}

/// The releases out of one plugin's changelog, newest first.
fn changelog_releases(document: &Value, limit: usize) -> Vec<Value> {
    document
        .get("releases")
        .and_then(Value::as_array)
        .map(|entries| entries.iter().take(limit).cloned().collect())
        .unwrap_or_default()
}

/// Rebuildable answers — a plugin's changelog and its README detail — live in
/// the host's temp directory, so `temp_retention_secs` sweeps them. They are a
/// cache, not data: the next open fetches whatever is missing. The store keeps
/// one subdirectory there so it never collides with the host's own layout
/// (`incoming/`, blobs, transfer parts).
fn cache_root(temp_dir: &std::path::Path) -> std::path::PathBuf {
    temp_dir.join("store")
}

/// A changelog changes once per release, so the answer is cached like the
/// README is: an opened section must not hit the network twice, and a mirror
/// that is briefly unreachable still shows the last copy (#448).
const CHANGELOG_TTL_SECS: u64 = 600;
const CHANGELOG_BUDGET_SECS: u64 = 6;

fn changelog_cache_path(root: &std::path::Path, id: &str) -> std::path::PathBuf {
    root.join("changelog").join(format!("{id}.json"))
}

/// Drop caches written before they moved into the host temp directory: the temp
/// GC never looks inside `data/`, so they would stay there forever. Only the
/// two cache directories are touched; the catalog and the plugins stay.
fn sweep_legacy_caches(data_dir: &std::path::Path) {
    for legacy in ["changelog", "details"] {
        let stale = data_dir.join(legacy);
        if stale.is_dir() {
            let _ = std::fs::remove_dir_all(&stale);
        }
    }
}

fn read_changelog_cache(path: &std::path::Path) -> Option<(u64, Value)> {
    let text = std::fs::read_to_string(path).ok()?;
    let document: Value = serde_json::from_str(&text).ok()?;
    let fetched_at = document.get("fetched_at").and_then(Value::as_u64)?;
    let body = document.get("document")?.clone();
    Some((fetched_at, body))
}

fn write_changelog_cache(path: &std::path::Path, document: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{parent:?}: {error}"))?;
    }
    let fetched_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let payload = json!({ "fetched_at": fetched_at, "document": document });
    std::fs::write(path, payload.to_string()).map_err(|error| format!("{path:?}: {error}"))
}

fn changelog_is_fresh(fetched_at: u64) -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    now.saturating_sub(fetched_at) < CHANGELOG_TTL_SECS
}

const TARGET: &str = match option_env!("SVCD_PLUGIN_TARGET") {
    Some(target) => target,
    None => "unknown",
};
/// The installed service id. svcd 0.1.3 does not export SVCD_PLUGIN_ID for an
/// exec payload, so Context::id() falls back to "plugin"; the crate name is the
/// same string the manifest is built with, and is stable across hosts.
const OWN_ID: &str = env!("CARGO_PKG_NAME");
const SNAPSHOT: &str = include_str!(concat!(env!("OUT_DIR"), "/catalog_snapshot.json"));

#[derive(Clone)]
struct Job {
    id: u64,
    name: String,
    version: String,
    platform: String,
    device: Option<String>,
    phase: String,
    downloaded: u64,
    total: Option<u64>,
    message: String,
    done: bool,
    ok: bool,
    started_at: u64,
    /// The package file a host-owned download wrote.
    path: Option<String>,
}

struct State {
    entries: Vec<catalog::Entry>,
    source: String,
    /// The URL the current entries came from; `None` for cache and snapshot.
    source_url: Option<String>,
    fetched_at: Option<u64>,
    last_error: Option<String>,
    refreshing: bool,
    job: Option<Job>,
}

struct Store {
    state: Arc<Mutex<State>>,
    /// The user's config file: GitHub token and release-cache window.
    settings: settings::Settings,
    data_dir: PathBuf,
    /// Legacy store temp root. New downloads go straight to host temp; this is
    /// only read to report whether an old cached package is still here.
    download_dir: PathBuf,
    temp_dir: PathBuf,
    own_id: String,
    cancel: Cancel,
    /// GitHub REST root; only tests point this somewhere else.
    api_base: String,
}

impl Plugin for Store {
    const CAPABILITIES: &'static [&'static str] = &[
        "search",
        "detail",
        "changelog",
        "refresh",
        "download",
        "download_status",
        "download_cancel",
        "publish_plan",
        "publish",
        "sync",
    ];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "search" => self.search(arguments),
            "detail" => self.detail(arguments),
            "changelog" => self.changelog(arguments),
            "refresh" => self.refresh(),
            "download" => self.download(arguments),
            "download_status" => self.download_status(),
            "download_cancel" => self.download_cancel(),
            "publish_plan" => {
                match publish::plan(&self.settings, &self.host_data_dir(), arguments) {
                    Ok(value) => ToolOutcome::text(value.to_string()),
                    Err(error) => ToolOutcome::error(error),
                }
            }
            "publish" => match publish::publish(&self.settings, &self.host_data_dir(), arguments) {
                Ok(value) => ToolOutcome::text(value.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "sync" => {
                let host_data = self.host_data_dir();
                let outcome = sync::sync_packages(
                    &self.settings,
                    &host_data,
                    &self.temp_dir,
                    arguments,
                    &|| self.cancel.is_cancelled(),
                );
                if outcome.is_ok() && self.settings.mode == settings::Mode::Local {
                    let _ = refresh_once(
                        &self.state,
                        &self.data_dir,
                        &host_data,
                        &self.settings,
                    );
                }
                match outcome {
                    Ok(value) => ToolOutcome::text(value.to_string()),
                    Err(error) => ToolOutcome::error(error),
                }
            }
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        let state = self.state.lock().ok()?;
        Some(format!(
            "{} 个包 · {} · {}",
            state.entries.len(),
            TARGET,
            state.source
        ))
    }
}

impl Store {
    fn host_data_dir(&self) -> PathBuf {
        svcd_data_dir(&self.data_dir)
    }

    /// Search resources. `kind` picks the source: `plugin` is the generated
    /// catalog, `release` is a project's release listing (`name=svcd` today).
    /// The host calls `release` for self-upgrade; the console and the store
    /// page call `plugin`. `core` names the host-managed core package catalog
    /// (ADR-0050 in `plugin-manager`), which this store does not serve yet.
    fn search(&self, arguments: &Value) -> ToolOutcome {
        if self.settings.mode == settings::Mode::Local
            && matches!(resource_kind(arguments), Ok("release"))
        {
            return ToolOutcome::error("store 处于本地目录模式：不支持 release 发布流查询，也不会访问远程源");
        }
        match resource_kind(arguments) {
            Ok("plugin") => self.search_plugins(arguments),
            Ok("release") => self.search_release(arguments),
            Ok("core") => self.search_core(arguments),
            Ok(_) => unreachable!("resource_kind only returns plugin, release or core"),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn search_plugins(&self, arguments: &Value) -> ToolOutcome {
        self.search_entries(arguments, catalog::Kind::Plugin)
    }

    /// The host-managed core packages: same catalog, other list. A core package
    /// never shows up in `search(kind="plugin")` (ADR-0050).
    fn search_core(&self, arguments: &Value) -> ToolOutcome {
        self.search_entries(arguments, catalog::Kind::Core)
    }

    fn search_entries(&self, arguments: &Value, kind: catalog::Kind) -> ToolOutcome {
        let remote = match arguments.get("remote") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return ToolOutcome::error("remote 必须是布尔"),
        };
        // 同步模式显式读取远程目录；不改变本地模式的状态或缓存。
        let remote_fetched = if remote {
            match fetch_from(&[], &catalog_sources(&self.settings)) {
                Ok(fetched) => Some(fetched),
                Err(error) => {
                    return ToolOutcome::error(format!("读取远程目录失败：{error}"));
                }
            }
        } else {
            None
        };
        if !remote && self.settings.mode == settings::Mode::Local {
            if let Err(error) = refresh_once(
                &self.state,
                &self.data_dir,
                &self.host_data_dir(),
                &self.settings,
            ) {
                return ToolOutcome::error(format!("读取本地 catalog 失败：{error}"));
            }
        }
        let page = arguments
            .get("page")
            .and_then(|value| value.as_u64().or_else(|| value.as_str()?.parse().ok()))
            .unwrap_or(1)
            .max(1) as usize;
        let query = arguments
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .chars()
            .take(100)
            .collect::<String>();
        let scope = arguments
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("device");
        if scope != "device" && scope != "all" {
            return ToolOutcome::error("scope 只能是 device 或 all");
        }
        // The host's GET /api/v1/compat is the authoritative source. The
        // compile-time target stays as the fallback for a page that cannot
        // reach the API (or a standalone test).
        let target = arguments
            .get("platform")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 128
                    && value.chars().all(|character| {
                        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
                    })
            })
            .unwrap_or(TARGET);
        let device = arguments
            .get("device")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.len() <= 128);
        // 分类是可选的筛选条件；空串等于没给。目录里缺字段的行归 `other`。
        let category = arguments
            .get("category")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.len() <= 32);
        // `cache: false` is "sync the remote catalog, then answer": the caller
        // wants this response built from the newest listing, not the cached
        // copy. Everything else keeps reading the cache.
        let cache = match cache_requested(arguments) {
            Ok(cache) => cache,
            Err(error) => return ToolOutcome::error(error),
        };
        let sync_note = if remote || cache || self.settings.mode == settings::Mode::Local {
            None
        } else {
            self.sync_before_search(SEARCH_SYNC_WAIT)
        };

        let state = match self.state.lock() {
            Ok(state) => state,
            Err(_) => return ToolOutcome::error("状态锁不可用"),
        };
        let entries = match &remote_fetched {
            Some(fetched) => fetched.entries.as_slice(),
            None => state.entries.as_slice(),
        };
        let source_url = match &remote_fetched {
            Some(fetched) => Some(fetched.url.as_str()),
            None => state.source_url.as_deref(),
        };
        let page = catalog::select(
            entries,
            kind,
            target,
            device,
            scope,
            &query,
            category,
            page,
        );
        let categories: Vec<Value> = catalog::categories(entries)
            .into_iter()
            .map(|(name, count)| json!({"name": name, "count": count}))
            .collect();
        // One row per install slot: `variants` are the artifacts that share an
        // id, a version and a platform (a device-restricted build next to the
        // portable one). The page picks the variant that matches what is
        // installed; `name` / `version` / `platform` are the row's own facts.
        let items: Vec<Value> = page
            .items
            .iter()
            .map(|row| {
                json!({
                    "name": row.name,
                    "kind": row.kind.as_str(),
                    "version": row.version,
                    "platform": row.platform,
                    "variants": row
                        .variants
                        .iter()
                        .map(|entry| {
                            entry_json(
                                entry,
                                &self.download_dir,
                                source_url,
                                &self.settings,
                                (remote_fetched.is_none()
                                    && self.settings.mode == settings::Mode::Local)
                                    .then(|| self.settings.local_catalog_root(&self.host_data_dir()).ok())
                                    .flatten()
                                    .as_deref(),
                            )
                        })
                        .collect::<Vec<Value>>(),
                })
            })
            .collect();
        let fetched_at = match &remote_fetched {
            Some(_) => Some(now_secs()),
            None => state.fetched_at,
        };
        let stale = if remote {
            false
        } else {
            fetched_at
                .map(|fetched| now_secs().saturating_sub(fetched) > REFRESH_AFTER.as_secs())
                .unwrap_or(true)
        };
        let body = json!({
            "kind": kind.as_str(),
            "items": items,
            "total": page.total,
            "page": page.page,
            "pages": page.pages,
            "page_size": PAGE_SIZE,
            "target": target,
            "self": self.own_id,
            "device": device,
            "scope": scope,
            "category": category,
            "categories": categories,
            "source": if remote { "remote" } else { state.source.as_str() },
            "source_url": source_url,
            "fetched_at": fetched_at,
            "stale": stale,
            "refreshing": state.refreshing,
            "error": sync_note.or_else(|| state.last_error.clone()),
            "job": state.job.as_ref().map(job_json),
        });
        ToolOutcome::text(body.to_string())
    }

    /// Sync the remote catalog before a `cache: false` search.
    ///
    /// A background refresh may already be in flight (startup, the TTL
    /// refresher, or another caller); waiting for that one keeps a single fetch
    /// per burst. The wait is bounded, and a timeout is reported in the
    /// response's `error` so the caller knows it got the cached copy.
    fn sync_before_search(&self, budget: Duration) -> Option<String> {
        let started = match self.state.lock() {
            Ok(mut state) => {
                if state.refreshing {
                    false
                } else {
                    state.refreshing = true;
                    true
                }
            }
            Err(_) => return Some("状态锁不可用".to_string()),
        };
        if started {
            let state = Arc::clone(&self.state);
            let data_dir = self.data_dir.clone();
            let host_data_dir = self.host_data_dir();
            let settings = self.settings.clone();
            // The fetch outlives a caller that gives up waiting, so it runs in
            // its own thread like the manual refresh; the state flag is the
            // hand-off in both directions.
            if let Err(error) = thread::Builder::new()
                .name("search-sync".into())
                .spawn(move || {
                    if let Err(error) = do_refresh(&state, &data_dir, &host_data_dir, &settings) {
                        log_warn!("搜索触发的刷新失败: {error}");
                    }
                })
            {
                if let Ok(mut guard) = self.state.lock() {
                    guard.refreshing = false;
                }
                return Some(format!("启动刷新线程失败: {error}"));
            }
        }
        let idle = wait_until_idle(
            || match self.state.lock() {
                Ok(state) => !state.refreshing,
                Err(_) => true,
            },
            budget,
            SEARCH_SYNC_POLL,
        );
        (!idle).then(|| "同步远程目录超时，先用缓存里的版本".to_string())
    }

    /// Fetch the long description for one catalog variant.
    ///
    /// The URL comes from the catalog entry, never from the caller: the store
    /// page must not be able to turn this tool into a general-purpose fetcher.
    fn detail(&self, arguments: &Value) -> ToolOutcome {
        let (name, version, platform) = match (
            required(arguments, "name"),
            required(arguments, "version"),
            required(arguments, "platform"),
        ) {
            (Ok(name), Ok(version), Ok(platform)) => (name, version, platform),
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                return ToolOutcome::error(error)
            }
        };
        let device = arguments
            .get("device")
            .and_then(Value::as_str)
            .unwrap_or("");
        if self.settings.mode == settings::Mode::Local {
            if !valid_plugin_id(name) {
                return ToolOutcome::error(format!("插件 id 不合法：{name}"));
            }
            let root = match self.settings.local_catalog_root(&self.host_data_dir()) {
                Ok(root) => root,
                Err(error) => return ToolOutcome::error(error),
            };
            match local_detail(&root, name) {
                Ok((path, markdown)) => {
                    return ToolOutcome::text(
                        json!({
                            "url": path.to_string_lossy(),
                            "markdown": markdown,
                            "cached": false,
                            "truncated": false,
                            "local": true,
                        })
                        .to_string(),
                    )
                }
                Err(error) => return ToolOutcome::error(error),
            }
        }
        let entry = {
            let state = match self.state.lock() {
                Ok(state) => state,
                Err(_) => return ToolOutcome::error("状态锁不可用"),
            };
            state
                .entries
                .iter()
                .find(|entry| {
                    entry.name == name
                        && entry.version == version
                        && entry.platform == platform
                        && entry.device.as_deref().unwrap_or("") == device
                })
                .cloned()
        };
        let Some(entry) = entry else {
            return ToolOutcome::error("目录里找不到这个包，请先刷新列表");
        };
        let Some(url) = entry.meta.detail_url.clone() else {
            log_warn!("目录项没有 detailUrl: {name}");
            return ToolOutcome::error("这个插件没有提供详细说明");
        };
        // Display links go Gitee first and GitHub second: the catalog is
        // generated for GitHub, and Gitee is the mirror that answers where
        // github.com does not. The original URL is the one retried.
        let preferred = self.settings.display_url(&url);
        let (url, fetched) = if preferred == url {
            let cache = cache_root(&self.temp_dir);
            let fetched = net::fetch_detail(&url, &cache);
            (url, fetched)
        } else {
            match net::fetch_detail(&preferred, &cache_root(&self.temp_dir)) {
                Ok(detail) => (preferred, Ok(detail)),
                Err(error) => {
                    log_warn!("Gitee 上没有详细说明（{preferred}），改用 GitHub: {error}");
                    let cache = cache_root(&self.temp_dir);
                    let fetched = net::fetch_detail(&url, &cache);
                    (url, fetched)
                }
            }
        };
        match fetched {
            Ok(detail) => {
                if let Some(warning) = detail.stale_error.as_deref() {
                    log_warn!("取详细说明失败（{url}），使用上次缓存: {warning}");
                }
                ToolOutcome::text(
                    json!({
                        "url": detail.url,
                        "markdown": detail.text,
                        "fetched_at": detail.fetched_at,
                        "truncated": detail.truncated,
                        "cached": detail.cached,
                        "warning": detail.stale_error,
                    })
                    .to_string(),
                )
            }
            Err(error) => {
                log_warn!("取详细说明失败（{url}）: {error}");
                ToolOutcome::error(format!("取详细说明失败：{error}"))
            }
        }
    }

    /// Release notes for one plugin, from the catalog artifact every mirror
    /// carries. Nothing here talks to the GitHub API: the same bytes reach a
    /// network where github.com is blocked (#448).
    fn changelog(&self, arguments: &Value) -> ToolOutcome {
        let core = match changelog_kind(arguments) {
            Ok(core) => core,
            Err(error) => return ToolOutcome::error(error),
        };
        let name = if core {
            "svcd"
        } else {
            match required(arguments, "name") {
                Ok(name) => name,
                Err(error) => return ToolOutcome::error(error),
            }
        };
        if !valid_plugin_id(name) {
            return ToolOutcome::error(format!("插件 id 不合法：{name}"));
        }
        let kind = if core { "core" } else { "plugin" };
        let limit = arguments
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .clamp(1, 50) as usize;
        if self.settings.mode == settings::Mode::Local {
            let root = match self.settings.local_catalog_root(&self.host_data_dir()) {
                Ok(root) => root,
                Err(error) => return ToolOutcome::error(error),
            };
            return local_changelog(&root, name, core, kind, limit);
        }
        // `_core` cannot collide with a plugin id: a valid id starts with a
        // lowercase letter or a digit.
        let cache_key = if core { "_core" } else { name };
        let cache_path = changelog_cache_path(&cache_root(&self.temp_dir), cache_key);
        let cached = read_changelog_cache(&cache_path);
        if let Some((fetched_at, document)) = cached.as_ref() {
            if changelog_is_fresh(*fetched_at) {
                return ToolOutcome::text(
                    json!({
                        "kind": kind,
                        "name": name,
                        "url": "",
                        "cached": true,
                        "releases": changelog_releases(document, limit),
                    })
                    .to_string(),
                );
            }
        }
        let urls = changelog_sources(&self.settings, name, core);
        let references: Vec<&str> = urls.iter().map(String::as_str).collect();
        let fetched = net::fetch_text_budgeted(
            &references,
            std::time::Duration::from_secs(CHANGELOG_BUDGET_SECS),
        );
        let (text, url) = match fetched {
            Ok(pair) => pair,
            Err(net::FetchFailure::Missing(url)) => {
                // No file published for this plugin: an empty answer, not an
                // error, and no walk through the other mirrors.
                log_warn!("这个插件没有更新日志（{url}）");
                return ToolOutcome::text(
                    json!({
                        "kind": kind,
                        "name": name,
                        "url": url,
                        "missing": true,
                        "releases": [],
                    })
                    .to_string(),
                );
            }
            Err(net::FetchFailure::Other(error)) => {
                log_warn!("取更新日志失败（{name}）: {error}");
                return match cached {
                    Some((_, document)) => ToolOutcome::text(
                        json!({
                            "kind": kind,
                            "name": name,
                            "url": "",
                            "cached": true,
                            "warning": error,
                            "releases": changelog_releases(&document, limit),
                        })
                        .to_string(),
                    ),
                    None => ToolOutcome::error(format!("取更新日志失败：{error}")),
                };
            }
        };
        let document: Value = match serde_json::from_str(&text) {
            Ok(document) => document,
            Err(error) => {
                log_warn!("更新日志不是合法 JSON（{url}）: {error}");
                return ToolOutcome::error(format!("更新日志不是合法 JSON：{error}"));
            }
        };
        if let Err(error) = write_changelog_cache(&cache_path, &document) {
            log_warn!("更新日志缓存写入失败（{name}）: {error}");
        }
        let releases = changelog_releases(&document, limit);
        ToolOutcome::text(
            json!({
                "kind": kind,
                "name": name,
                "url": url,
                "cached": false,
                "releases": releases,
            })
            .to_string(),
        )
    }

    /// Download one catalog package straight into host temp for the host
    /// install job. The store never hands bytes to the browser.
    fn start_download(&self, arguments: &Value) -> ToolOutcome {
        if self.settings.mode == settings::Mode::Local {
            if let Err(error) = refresh_once(
                &self.state,
                &self.data_dir,
                &self.host_data_dir(),
                &self.settings,
            ) {
                return ToolOutcome::error(format!("读取本地 catalog 失败：{error}"));
            }
        }
        let (name, version, platform) = match (
            required(arguments, "name"),
            required(arguments, "version"),
            required(arguments, "platform"),
        ) {
            (Ok(name), Ok(version), Ok(platform)) => (name, version, platform),
            (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
                return ToolOutcome::error(error)
            }
        };
        let device = arguments
            .get("device")
            .and_then(Value::as_str)
            .unwrap_or("");
        let entry = {
            let state = match self.state.lock() {
                Ok(state) => state,
                Err(_) => return ToolOutcome::error("状态锁不可用"),
            };
            if let Some(job) = state.job.as_ref() {
                if !job.done && job.phase != "ready" {
                    return ToolOutcome::error(format!(
                        "已有下载任务在运行：{}（{}）",
                        job.name, job.phase
                    ));
                }
            }
            match state
                .entries
                .iter()
                .find(|entry| {
                    entry.name == name
                        && entry.version == version
                        && entry.platform == platform
                        && entry.device.as_deref().unwrap_or("") == device
                })
                .cloned()
            {
                Some(entry) => entry,
                None => return ToolOutcome::error("目录里找不到这个包，请先刷新列表"),
            }
        };
        let incoming = self.temp_dir.join("incoming");
        if let Err(error) = fs::create_dir_all(&incoming) {
            return ToolOutcome::error(format!("{}: {error}", incoming.display()));
        }
        let package = incoming.join(package_file(&entry));
        let id = next_job_id();
        let job = Job {
            id,
            name: entry.name.clone(),
            version: entry.version.clone(),
            platform: entry.platform.clone(),
            device: entry.device.clone(),
            phase: "queued".into(),
            downloaded: 0,
            total: (entry.size_bytes > 0).then_some(entry.size_bytes),
            message: "排队中".into(),
            done: false,
            ok: false,
            started_at: now_secs(),
            path: Some(package.to_string_lossy().into_owned()),
        };
        {
            let mut state = match self.state.lock() {
                Ok(state) => state,
                Err(_) => return ToolOutcome::error("状态锁不可用"),
            };
            state.job = Some(job.clone());
        }
        emit_job(&job);

        let local_root = if self.settings.mode == settings::Mode::Local {
            match self.settings.local_catalog_root(&self.host_data_dir()) {
                Ok(root) => Some(root),
                Err(error) => return ToolOutcome::error(error),
            }
        } else {
            None
        };
        let state = Arc::clone(&self.state);
        let cancel = self.cancel.clone();
        let thread_job = job.clone();
        if let Err(error) = thread::Builder::new()
            .name(format!("download-{}", entry.name))
            .spawn(move || run_install(state, incoming, entry, thread_job, cancel, local_root))
        {
            let mut guard = match self.state.lock() {
                Ok(guard) => guard,
                Err(_) => return ToolOutcome::error("下载线程启动失败"),
            };
            if let Some(current) = guard.job.as_mut() {
                if current.id == id {
                    current.phase = "error".into();
                    current.message = format!("下载线程启动失败: {error}");
                    current.done = true;
                }
            }
            return ToolOutcome::error(format!("下载线程启动失败: {error}"));
        }

        ToolOutcome::text(json!({ "job": job_json(&job), "path": job.path }).to_string())
    }

    fn download_status(&self) -> ToolOutcome {
        let state = match self.state.lock() {
            Ok(state) => state,
            Err(_) => return ToolOutcome::error("状态锁不可用"),
        };
        ToolOutcome::text(json!({ "job": state.job.as_ref().map(job_json) }).to_string())
    }

    /// Cancel a host-owned download. The job may be ready (host has not read
    /// it yet) or still downloading; the target package and its transfer belong
    /// to this job, so both go away.
    fn download_cancel(&self) -> ToolOutcome {
        let job = {
            let mut state = match self.state.lock() {
                Ok(state) => state,
                Err(_) => return ToolOutcome::error("状态锁不可用"),
            };
            let job = match state.job.as_ref() {
                Some(job) => job.clone(),
                None => return ToolOutcome::error("没有可取消的下载任务"),
            };
            if !can_delete(&job) {
                return ToolOutcome::error("下载已经交给宿主，无法取消");
            }
            state.job = None;
            job
        };
        if let Some(path) = &job.path {
            let path = PathBuf::from(path);
            remove_download(&path);
            if let Some(directory) = path.parent() {
                let transfer = job_transfer_path(directory, &job);
                remove_if_idle(&transfer);
                remove_if_idle(&net::part_path(&transfer));
            }
        }
        svcd_plugin::emit("store/install", json!({ "job": null }));
        ToolOutcome::text(json!({ "ok": true }).to_string())
    }

    fn refresh(&self) -> ToolOutcome {
        if self.settings.mode == settings::Mode::Local {
            return match refresh_once(
                &self.state,
                &self.data_dir,
                &self.host_data_dir(),
                &self.settings,
            ) {
                Ok(count) => ToolOutcome::text(
                    json!({
                        "ok": true,
                        "started": false,
                        "mode": "local",
                        "entries": count,
                    })
                    .to_string(),
                ),
                Err(error) => ToolOutcome::error(format!("刷新本地目录失败：{error}")),
            };
        }
        let (entries, already) = {
            let mut state = match self.state.lock() {
                Ok(state) => state,
                Err(_) => return ToolOutcome::error("状态锁不可用"),
            };
            let entries = state.entries.len();
            if state.refreshing {
                (entries, true)
            } else {
                state.refreshing = true;
                (entries, false)
            }
        };

        if already {
            return ToolOutcome::text(
                json!({ "ok": true, "started": false, "entries": entries }).to_string(),
            );
        }

        let state = Arc::clone(&self.state);
        let data_dir = self.data_dir.clone();
        let host_data_dir = self.host_data_dir();
        let settings = self.settings.clone();
        if let Err(error) = thread::Builder::new()
            .name("manual-refresh".into())
            .spawn(move || {
                if let Err(error) = do_refresh(&state, &data_dir, &host_data_dir, &settings) {
                    log_warn!("手动刷新插件列表失败: {error}");
                }
            })
        {
            if let Ok(mut guard) = self.state.lock() {
                guard.refreshing = false;
            }
            return ToolOutcome::error(format!("启动刷新线程失败: {error}"));
        }
        ToolOutcome::text(json!({ "ok": true, "started": true, "entries": entries }).to_string())
    }

    /// One release stream, as a resource listing.
    ///
    /// `kind=release` is the self-upgrade half of the resource API: it returns
    /// `{kind, name, tag, version, assets:[{name,size}], sumsAsset}`. The host
    /// picks its archive from `assets` by target suffix and refuses the upgrade
    /// when `sumsAsset` is null. The bytes are fetched with `download`.
    fn search_release(&self, arguments: &Value) -> ToolOutcome {
        let name = match release_name(arguments) {
            Ok(name) => name,
            Err(error) => return ToolOutcome::error(error),
        };
        let refresh = match arguments.get("refresh") {
            None => false,
            Some(Value::Bool(refresh)) => *refresh,
            Some(_) => return ToolOutcome::error("refresh 必须是布尔"),
        };
        let repo = match optional(arguments, "repo") {
            Ok(Some(repo)) => repo,
            Ok(None) => release::DEFAULT_REPO,
            Err(error) => return ToolOutcome::error(error),
        };
        let release = match self.daemon_release(repo, refresh) {
            Ok(release) => release,
            Err(error) => return ToolOutcome::error(error),
        };
        let mut value = release::release_json(&release);
        value["kind"] = json!("release");
        value["name"] = json!(name);
        ToolOutcome::text(value.to_string())
    }

    /// Download a resource into host temp. `kind=release` downloads one exact
    /// release asset (archive or `SHA256SUMS`); the host materializes one blob
    /// per call, so the two assets are two calls.
    fn download(&self, arguments: &Value) -> ToolOutcome {
        match resource_kind(arguments) {
            Ok("release") => self.download_release(arguments),
            Ok("plugin") | Ok("core") => self.start_download(arguments),
            Ok(_) => unreachable!("resource_kind only returns plugin, release or core"),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn download_release(&self, arguments: &Value) -> ToolOutcome {
        if self.settings.mode == settings::Mode::Local {
            return ToolOutcome::error("store 处于本地目录模式：不支持 release 资产下载，也不会访问远程源");
        }
        if let Err(error) = release_name(arguments) {
            return ToolOutcome::error(error);
        }
        let repo = match optional(arguments, "repo") {
            Ok(Some(repo)) => repo,
            Ok(None) => release::DEFAULT_REPO,
            Err(error) => return ToolOutcome::error(error),
        };
        let asset_name = match optional(arguments, "asset") {
            Ok(Some(name)) => name,
            Ok(None) => return ToolOutcome::error("download(kind=release) 必须给 asset 文件名"),
            Err(error) => return ToolOutcome::error(error),
        };
        // The check that produced the asset name already refreshed the listing;
        // the download only needs its cached body.
        let release = match self.daemon_release(repo, false) {
            Ok(release) => release,
            Err(error) => return ToolOutcome::error(error),
        };
        let asset = match release::download_asset(&release, asset_name) {
            Ok(asset) => asset,
            Err(error) => return ToolOutcome::error(error),
        };

        let cancel = self.cancel.clone();
        match release::download_to(&self.temp_dir, asset, &move || cancel.is_cancelled()) {
            Ok(path) => ToolOutcome::Blob {
                path,
                name: asset.name.clone(),
                mime_type: "application/octet-stream".into(),
            },
            Err(error) => ToolOutcome::error(error),
        }
    }
}

impl Store {
    /// svcd's release, from the mirror first and GitHub after it.
    ///
    /// The bucket is the first hop like every other package resource, but never
    /// blindly: a mirror without an `svcd` section falls back to GitHub, and the
    /// fallback is logged — the two sources can disagree about what is newest,
    /// and that disagreement is exactly what a user needs to see.
    fn daemon_release(&self, repo: &str, refresh: bool) -> Result<release::Release, String> {
        if repo == release::DEFAULT_REPO {
            match self.mirrored_svcd(refresh) {
                Ok(release) => {
                    log_info!(
                        "svcd {} 来自镜像（{}）；宿主仍按同源 SHA256SUMS 校验字节",
                        release.version,
                        self.settings.qiniu_base.as_str()
                    );
                    return Ok(release);
                }
                Err(error) => log_warn!("镜像里取不到 svcd（{error}），改用 GitHub"),
            }
        }
        self.github_svcd(repo, refresh)
    }

    /// The mirror's `index.json`, parsed into the release the host understands.
    ///
    /// No GitHub token is attached: this host is not GitHub, and a PAT must not
    /// travel to a mirror.
    fn mirrored_svcd(&self, refresh: bool) -> Result<release::Release, String> {
        let url = format!(
            "{}/index.json",
            self.settings.qiniu_base.trim_end_matches('/')
        );
        let ttl = self.release_cache_ttl(refresh);
        let body = net::fetch_json(&url, None, Some(self.data_dir.as_path()), ttl)?;
        release::from_index(&body)
    }

    /// A read-only token lifts the anonymous 60/hour to 5000/hour. `refresh`
    /// skips the fresh-cache shortcut so a release published a moment ago is
    /// visible now; the request still carries the cached ETag, and a 304 reuses
    /// the body without spending quota.
    fn github_svcd(&self, repo: &str, refresh: bool) -> Result<release::Release, String> {
        let token = net::github_token(self.settings.github_token.as_deref(), &self.data_dir);
        let ttl = self.release_cache_ttl(refresh);
        release::fetch_at(&self.api_base, repo, &|url| {
            net::fetch_json(url, token.as_deref(), Some(self.data_dir.as_path()), ttl)
        })
    }

    fn release_cache_ttl(&self, refresh: bool) -> Duration {
        if refresh {
            Duration::ZERO
        } else {
            self.settings.cache_ttl
        }
    }
}

fn required<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("缺少参数 {key}"))
}

/// An optional string argument: absent means `None`, but a present non-string
/// or an empty string is an error rather than a silent fallback.
fn optional<'a>(arguments: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match arguments.get(key) {
        None => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.trim())),
        Some(_) => Err(format!("{key} 必须是非空字符串")),
    }
}

/// The one discriminant shared by `search` and `download`.
fn resource_kind(arguments: &Value) -> Result<&str, String> {
    match arguments.get("kind") {
        Some(Value::String(kind)) if kind == "plugin" || kind == "release" || kind == "core" => {
            Ok(kind.as_str())
        }
        Some(Value::String(kind)) => {
            Err(format!("kind 只能是 plugin、release 或 core，收到 {kind}"))
        }
        Some(_) => Err("kind 只能是 plugin、release 或 core".into()),
        None => Err("缺少参数 kind（plugin、release 或 core）".into()),
    }
}

/// Which release stream a `kind=release` call asks about.
///
/// Only svcd publishes a release stream today; the name is explicit so `core`
/// can mean the host-managed core package catalog instead (ADR-0050).
fn release_name(arguments: &Value) -> Result<&str, String> {
    match arguments.get("name") {
        None => Ok("svcd"),
        Some(Value::String(name)) if name == "svcd" => Ok(name.as_str()),
        Some(Value::String(name)) => Err(format!("name 只支持 svcd，收到 {name}")),
        Some(_) => Err("name 必须是字符串（svcd）".into()),
    }
}

/// `changelog.kind`: absent means a plugin; `core` asks for svcd's own notes.
///
/// The two documents share one shape, but not one path: a plugin is addressed
/// by id (`plugins/<id>/changelog.json`) and svcd by name (`changelog/svcd.json`).
fn changelog_kind(arguments: &Value) -> Result<bool, String> {
    match arguments.get("kind") {
        None => Ok(false),
        Some(Value::String(kind)) if kind == "plugin" => Ok(false),
        Some(Value::String(kind)) if kind == "core" => Ok(true),
        Some(Value::String(kind)) => Err(format!("kind 只能是 plugin 或 core，收到 {kind}")),
        Some(_) => Err("kind 只能是 plugin 或 core".into()),
    }
}

/// Where this plugin may keep its own files: `<plugin dir>/data`.
///
/// The host exports `SVCD_PLUGIN_DIR` (`<plugins>/<id>`), and that directory is
/// what survives an upgrade — the version directories under it are replaced.
/// A binary started by hand has no such variable, so its own path is the next
/// best evidence: `<plugin>/<version>/payload/bin/<exe>` walks up to the plugin
/// directory. Neither applies outside a package (cargo test, a bare `cargo run`),
/// and then the system temp directory keeps the files out of the source tree.
fn plugin_data_dir(exe: Option<&Path>, plugin_dir: Option<&Path>, id: &str) -> PathBuf {
    if let Some(root) = plugin_dir {
        return root.join("data");
    }
    if let Some(root) = exe.and_then(installed_plugin_root) {
        if root.file_name().and_then(|name| name.to_str()) == Some(id) {
            return root.join("data");
        }
    }
    std::env::temp_dir().join(id)
}

/// Svcd's data root (the directory containing `plugins/`, `cores/`, `temp/`).
///
/// A core service gets `SVCD_PLUGIN_DIR=<data>/cores/<id>` but not
/// `SVCD_DATA_DIR` on the service path, so derive the root from the plugin
/// layout; hook/config-check runs export `SVCD_DATA_DIR` directly.
fn svcd_data_dir(plugin_data_dir: &Path) -> PathBuf {
    if let Some(value) = std::env::var_os("SVCD_DATA_DIR") {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    if plugin_data_dir.file_name().and_then(|name| name.to_str()) == Some("data") {
        if let Some(plugin_dir) = plugin_data_dir.parent() {
            if let Some(container) = plugin_dir.parent() {
                if matches!(
                    container.file_name().and_then(|name| name.to_str()),
                    Some("cores" | "plugins")
                ) {
                    if let Some(root) = container.parent() {
                        return root.to_path_buf();
                    }
                }
            }
        }
    }
    plugin_data_dir.to_path_buf()
}

/// The plugin directory, when it is known at all — settings live in its
/// `config`, which the host owns and `editconfig` writes.
fn plugin_root(exe: Option<&Path>, plugin_dir: Option<&Path>, id: &str) -> Option<PathBuf> {
    if let Some(root) = plugin_dir {
        return Some(root.to_path_buf());
    }
    exe.and_then(installed_plugin_root)
        .filter(|root| root.file_name().and_then(|name| name.to_str()) == Some(id))
}

/// `<data>/plugins/<id>` from the running payload's path.
fn installed_plugin_root(exe: &Path) -> Option<PathBuf> {
    let bin = exe.parent()?;
    let payload = bin.parent()?;
    let version = payload.parent()?;
    if bin.file_name()? != "bin" || payload.file_name()? != "payload" {
        return None;
    }
    version.parent().map(Path::to_path_buf)
}

/// The issue tracker behind a catalog row, taken from the *original* GitHub
/// homepage (or download URL). It is computed before `display_url` rewrites
/// links to the Gitee mirror: the reader opens the rewritten link, but the
/// tracker only exists on GitHub, so deriving it from the rewritten URL would
/// lose it.
fn issues_url(entry: &catalog::Entry) -> Option<String> {
    let candidates = [entry.meta.homepage.as_deref(), Some(entry.url.as_str())];
    for candidate in candidates.into_iter().flatten() {
        let rest = match candidate
            .strip_prefix("https://github.com/")
            .or_else(|| candidate.strip_prefix("https://www.github.com/"))
        {
            Some(rest) => rest,
            None => continue,
        };
        let mut parts = rest.split('/').filter(|part| !part.is_empty());
        let owner = parts.next();
        let repo = parts.next();
        if let (Some(owner), Some(repo)) = (owner, repo) {
            return Some(format!("https://github.com/{owner}/{repo}/issues"));
        }
    }
    None
}

fn entry_json(
    entry: &catalog::Entry,
    download_dir: &Path,
    base: Option<&str>,
    settings: &settings::Settings,
    local_root: Option<&Path>,
) -> Value {
    let file = package_file(entry);
    let cached = download_dir
        .join(&file)
        .metadata()
        .map(|metadata| metadata.is_file() && metadata.len() > 0)
        .unwrap_or(false);
    let author = entry.meta.author.as_ref().map(|author| {
        json!({
            "name": author.name,
            "url": author.url.as_deref().map(|url| settings.display_url(url)),
        })
    });
    let publisher = entry.meta.publisher.as_ref().map(|publisher| {
        json!({
            "vendorId": publisher.vendor_id,
            "name": publisher.name,
            "url": publisher.url.as_deref().map(|url| settings.display_url(url)),
            "keyId": publisher.key_id,
        })
    });
    let icon_url = entry.meta.icon.as_deref().and_then(|icon| {
        resolve_icon(base, icon).or_else(|| local_icon_data_url(local_root?, icon))
    });
    json!({
        "name": entry.name,
        "kind": entry.kind.as_str(),
        "id": entry.meta.id,
        "display_name": entry.meta.display_name,
        "summary": entry.meta.summary,
        "author": author,
        "publisher": publisher,
        "homepage": entry.meta.homepage.as_deref().map(|url| settings.display_url(url)),
        "detail_url": entry.meta.detail_url.as_deref().map(|url| settings.display_url(url)),
        "issues_url": issues_url(entry),
        "license": entry.meta.license,
        "has_ui": entry.meta.has_ui,
        "category": entry.meta.category.as_deref().unwrap_or(catalog::DEFAULT_CATEGORY),
        "icon_url": icon_url,
        "version": entry.version,
        "platform": entry.platform,
        "size": entry.size,
        "size_bytes": entry.size_bytes,
        "url": entry.url,
        "device": entry.device,
        "file": file,
        "cached": cached,
    })
}

/// Turn a catalog-relative icon path into a URL against the catalog that
/// produced it. The catalog is cached as text, so the base URL is stored beside
/// it; an absolute icon URL passes through unchanged.
/// 本地 catalog 的 icon 是相对路径，页面拿不到目录地址；直接读成 data URL，
/// 本地模式也能显示图标且不产生远程请求。
fn local_icon_data_url(root: &Path, icon: &str) -> Option<String> {
    if icon.is_empty()
        || icon.starts_with('/')
        || icon.contains("..")
        || icon.contains('\\')
        || icon.contains("://")
    {
        return None;
    }
    let path = root.join(icon);
    let bytes = fs::read(&path).ok()?;
    if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let lower = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match lower.as_str() {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        _ => return None,
    };
    Some(format!("data:{mime};base64,{}", BASE64.encode(bytes)))
}

fn resolve_icon(base: Option<&str>, icon: &str) -> Option<String> {
    if icon.starts_with("https://") {
        return Some(icon.to_string());
    }
    let base = base?;
    let prefix = base
        .rsplit_once('/')
        .map(|(prefix, _)| prefix)
        .unwrap_or(base);
    Some(format!("{prefix}/{icon}"))
}

fn job_json(job: &Job) -> Value {
    let percent = job
        .total
        .filter(|total| *total > 0)
        .map(|total| ((job.downloaded.min(total) as u128 * 100) / total as u128) as u64);
    json!({
        "id": job.id,
        "name": job.name,
        "version": job.version,
        "platform": job.platform,
        "device": job.device,
        "phase": job.phase,
        "downloaded": job.downloaded,
        "total": job.total,
        "percent": percent,
        "message": job.message,
        "done": job.done,
        "ok": job.ok,
        "started_at": job.started_at,
        "path": job.path,
    })
}

fn emit_job(job: &Job) {
    svcd_plugin::emit("store/install", json!({ "job": job_json(job) }));
}

/// Once the bytes are with the host the install cannot be called back; before
/// that a delete cancels the download and removes its files.
fn can_delete(job: &Job) -> bool {
    job.phase != "installing"
}

/// A download belongs to the job the page is showing. Deleting that job clears
/// `state.job`, which is how the download thread learns to stop.
fn job_is_current(state: &Arc<Mutex<State>>, id: u64) -> bool {
    state
        .lock()
        .map(|state| state.job.as_ref().map(|job| job.id) == Some(id))
        .unwrap_or(false)
}

/// Remove a downloaded package or its `.part`, tolerating a download thread
/// that is still closing the handle: Windows refuses to unlink an open file.
fn remove_download(path: &Path) {
    for attempt in 0..20 {
        match fs::remove_file(path) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) if attempt == 19 => {
                log_warn!("删除下载文件 {} 失败: {error}", path.display());
            }
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// The file one job writes into. The package name stays readable, but the job
/// id makes the path unique, so a job deleted mid-transfer can only ever remove
/// its own bytes — never the `.part` a newer job is writing (#18).
fn transfer_path(dir: &Path, file: &str, job_id: u64) -> PathBuf {
    dir.join(format!("{file}.{job_id}.download"))
}

fn download_path(dir: &Path, entry: &catalog::Entry, job_id: u64) -> PathBuf {
    transfer_path(dir, &package_file(entry), job_id)
}

fn job_transfer_path(dir: &Path, job: &Job) -> PathBuf {
    transfer_path(
        dir,
        &package_file_parts(
            &job.name,
            &job.version,
            &job.platform,
            job.device.as_deref(),
        ),
        job.id,
    )
}

/// Remove the transfer a job owns. Never the cache: a newer job may already be
/// handing that file to the host.
fn discard_transfer(dir: &Path, entry: &catalog::Entry, job_id: u64) {
    let transfer = download_path(dir, entry, job_id);
    remove_download(&transfer);
    remove_download(&net::part_path(&transfer));
}

/// Unlink without retrying. A transfer the download thread still holds open
/// (Windows) is removed by that thread once it notices the delete.
fn remove_if_idle(path: &Path) {
    let _ = fs::remove_file(path);
}

/// Clear transfers left by a process that died mid-download, and the shared
/// `.part` files older versions wrote. Only runs while nothing is downloading.
fn sweep_transfers(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".download") && !name.ends_with(".part") {
            continue;
        }
        let path = entry.path();
        if let Err(error) = fs::remove_file(&path) {
            log_warn!("清理残留下载文件 {} 失败: {error}", path.display());
        }
    }
}

fn publish_job(state: &Arc<Mutex<State>>, job: &Job) {
    let mut guard = match state.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    if guard.job.as_ref().map(|current| current.id) != Some(job.id) {
        return;
    }
    guard.job = Some(job.clone());
    drop(guard);
    emit_job(job);
}

fn run_install(
    state: Arc<Mutex<State>>,
    download_dir: PathBuf,
    entry: catalog::Entry,
    mut job: Job,
    cancel: Cancel,
    local_root: Option<PathBuf>,
) {
    let package = download_dir.join(package_file(&entry));
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let job_id = job.id;
    // 本地 catalog 里的同名包可能被替换/重新发布；不能复用 host temp 里
    // 按文件名缓存的旧字节，否则仍会拿到上一份包并造成锁不一致。
    let local_mode = local_root.is_some();

    if local_mode
        || !package
            .metadata()
            .map(|meta| meta.is_file() && meta.len() > 0)
            .unwrap_or(false)
    {
        job.phase = "downloading".into();
        job.message = "下载中".into();
        publish_job(&state, &job);

        let mut progress = |downloaded: u64, total: Option<u64>| {
            job.downloaded = downloaded;
            job.total = total.or(job.total);
            let finished = job.total.map(|total| downloaded >= total).unwrap_or(false);
            if finished || last_emit.elapsed() >= Duration::from_millis(250) {
                last_emit = Instant::now();
                publish_job(&state, &job);
            }
        };
        // #18: the transfer is this job's alone. Deleting the job must not make
        // the next download fail at 100% because a shared `.part` went away
        // under it, so the bytes go to `<file>.<id>.download` and only the
        // finished file takes the shared cache name.
        let transfer = download_path(&download_dir, &entry, job_id);
        let cancelled = || cancel.is_cancelled() || !job_is_current(&state, job_id);
        let copied = match local_root {
            Some(root) => copy_local_package(
                &root,
                &entry.url,
                &transfer,
                entry.size_bytes,
                &mut progress,
                &cancelled,
            ),
            None => net::download(
                &entry.url,
                &transfer,
                entry.size_bytes,
                &mut progress,
                &cancelled,
            ),
        };
        if let Err(error) = copied {
            discard_transfer(&download_dir, &entry, job_id);
            if !job_is_current(&state, job_id) {
                // The page deleted this job while the download was running.
                // Leave no bytes behind instead of publishing a stale card.
                return;
            }
            job.phase = "error".into();
            job.message = error;
            job.done = true;
            publish_job(&state, &job);
            return;
        }
        // A delete that landed just as the last byte arrived must not resurrect
        // the job with a "ready" card or leave the package behind.
        if !job_is_current(&state, job_id) {
            discard_transfer(&download_dir, &entry, job_id);
            return;
        }
        if local_mode && package.exists() {
            let _ = fs::remove_file(&package);
        }
        if let Err(error) = fs::rename(&transfer, &package) {
            job.phase = "error".into();
            job.message = format!("{}: {error}", package.display());
            job.done = true;
            publish_job(&state, &job);
            return;
        }
        job.downloaded = job.total.unwrap_or(entry.size_bytes);
    }

    job.phase = "ready".into();
    job.message = "下载完成，正在交给宿主安装".into();
    job.done = false;
    job.ok = false;
    if job.total.is_none() {
        job.total = Some(job.downloaded);
    }
    publish_job(&state, &job);
}

fn package_file(entry: &catalog::Entry) -> String {
    package_file_parts(
        &entry.name,
        &entry.version,
        &entry.platform,
        entry.device.as_deref(),
    )
}

fn package_file_parts(name: &str, version: &str, platform: &str, device: Option<&str>) -> String {
    let mut file = format!(
        "{}-{}-{}",
        safe_part(name),
        safe_part(version),
        safe_part(platform)
    );
    if let Some(device) = device {
        file.push('-');
        file.push_str(&safe_part(device));
    }
    file.push_str(".spk");
    file
}

fn safe_part(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "package".into()
    } else {
        cleaned
    }
}

/// Whether a cached catalog was written by a base that is still configured.
///
/// The cache is a single file shared by every source. After a base changes it is
/// still useful as a first paint, but it must not satisfy the six-hour freshness
/// check, or the user would wait half a day to see the new base.
fn source_matches_settings(settings: &settings::Settings, url: &str) -> bool {
    catalog_sources(settings)
        .iter()
        .any(|candidate| candidate.url == url)
}

fn initial_state(data_dir: &Path, settings: &settings::Settings) -> State {
    initial_state_with_host_data(data_dir, data_dir, settings)
}

fn initial_state_with_host_data(
    data_dir: &Path,
    host_data_dir: &Path,
    settings: &settings::Settings,
) -> State {
    if settings.mode == settings::Mode::Local {
        return match load_local_fetched(settings, host_data_dir) {
            Ok(fetched) => State {
                entries: fetched.entries,
                source: "local".into(),
                source_url: None,
                fetched_at: Some(now_secs()),
                last_error: None,
                refreshing: false,
                job: None,
            },
            Err(error) => {
                log_warn!("启动时读取本地 catalog 失败: {error}");
                State {
                    entries: Vec::new(),
                    source: "local".into(),
                    source_url: None,
                    fetched_at: None,
                    last_error: Some(error),
                    refreshing: false,
                    job: None,
                }
            }
        };
    }
    // A cached http list is fine while the chain starts at an http bucket, and
    // stale the moment the bucket moves to https.
    let require_https = settings.qiniu_base.starts_with("https://");
    // The cache from a base that is still configured starts the page; one from
    // a base that moved is still shown, but its freshness is cleared so the
    // refresher goes out immediately instead of waiting out the window.
    if let Some(mut state) = cached_state(data_dir, require_https) {
        if state
            .source_url
            .as_deref()
            .is_none_or(|url| !source_matches_settings(settings, url))
        {
            state.fetched_at = None;
        }
        return state;
    }
    let entries = catalog::parse_json(SNAPSHOT).unwrap_or_else(|error| {
        log_error!("内置插件列表无法解析: {error}");
        Vec::new()
    });
    State {
        entries,
        source: "snapshot".into(),
        source_url: None,
        fetched_at: None,
        last_error: None,
        refreshing: false,
        job: None,
    }
}

fn cached_state(data_dir: &Path, require_https: bool) -> Option<State> {
    let cache = data_dir.join("catalog.json");
    let text = fs::read_to_string(&cache).ok()?;
    match catalog::parse_json(&text) {
        Ok(entries) => {
            if let Err(error) = catalog::check_scheme(&entries, require_https) {
                log_warn!("忽略 catalog 缓存 {}: {error}", cache.display());
                return None;
            }
            let fetched_at = cache
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(system_secs);
            // Icon paths are relative to the catalog. The URL that produced
            // the cached text is what resolves them; without it the list still
            // works, it just has no icons.
            let source_url = fs::read_to_string(data_dir.join("catalog.json.url"))
                .ok()
                .map(|url| url.trim().to_string())
                .filter(|url| url.starts_with("http"));
            Some(State {
                entries,
                source: "cache".into(),
                source_url,
                fetched_at,
                last_error: None,
                refreshing: false,
                job: None,
            })
        }
        Err(error) => {
            log_warn!("忽略损坏的 catalog 缓存 {}: {error}", cache.display());
            None
        }
    }
}

fn spawn_refresher(
    state: Arc<Mutex<State>>,
    data_dir: PathBuf,
    host_data_dir: PathBuf,
    cancel: Cancel,
    settings: settings::Settings,
) {
    let _ = thread::Builder::new()
        .name("catalog-refresh".into())
        .spawn(move || loop {
            let needs = {
                let guard = match state.lock() {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
                guard
                    .fetched_at
                    .map(|fetched| now_secs().saturating_sub(fetched) > REFRESH_AFTER.as_secs())
                    .unwrap_or(true)
            };
            if needs {
                if let Err(error) = refresh_once(&state, &data_dir, &host_data_dir, &settings) {
                    log_warn!("刷新插件列表失败: {error}");
                }
            }
            if cancel.sleep(REFRESH_AFTER) {
                break;
            }
        });
}

/// `true` when `idle` reports true before `budget` runs out, `false` when the
/// deadline wins. The tests drive it with a counter instead of real time.
fn wait_until_idle<F: FnMut() -> bool>(mut idle: F, budget: Duration, step: Duration) -> bool {
    let deadline = Instant::now() + budget;
    loop {
        if idle() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(step);
    }
}

/// Read `search`'s `cache` switch. Absent means "read the cache", the cheap
/// default; only an explicit `false` asks for the remote sync.
fn cache_requested(arguments: &Value) -> Result<bool, String> {
    match arguments.get("cache") {
        None => Ok(true),
        Some(Value::Bool(cache)) => Ok(*cache),
        Some(_) => Err("cache 必须是布尔".to_string()),
    }
}

fn refresh_once(
    state: &Arc<Mutex<State>>,
    data_dir: &Path,
    host_data_dir: &Path,
    settings: &settings::Settings,
) -> Result<usize, String> {
    {
        let mut guard = state.lock().map_err(|_| "状态锁不可用".to_string())?;
        if guard.refreshing {
            return Err("已有刷新任务在运行".into());
        }
        guard.refreshing = true;
    }
    do_refresh(state, data_dir, host_data_dir, settings)
}

/// Fetch and apply a refresh. The caller already owns the refreshing flag.
fn do_refresh(
    state: &Arc<Mutex<State>>,
    data_dir: &Path,
    host_data_dir: &Path,
    settings: &settings::Settings,
) -> Result<usize, String> {
    let current = match state.lock() {
        Ok(guard) => guard.entries.clone(),
        Err(_) => return Err("状态锁不可用".into()),
    };
    let local = settings.mode == settings::Mode::Local;
    let fetched = fetch_catalog(&current, settings, host_data_dir);

    let mut guard = state.lock().map_err(|_| "状态锁不可用".to_string())?;
    guard.refreshing = false;
    match fetched {
        Ok(fetched) => {
            let Fetched { entries, text, url } = fetched;
            // The list may have been replaced while this fetch was in flight.
            if !local && catalog::is_older(&entries, &guard.entries) {
                let error = format!("{url} 返回的列表比当前这份旧，已忽略");
                guard.last_error = Some(error.clone());
                drop(guard);
                log_warn!("{error}");
                return Err(error);
            }
            if !local {
                if let Err(error) = write_cache(data_dir, &text, &url) {
                    log_warn!("写入 catalog 缓存失败: {error}");
                }
            }
            let count = entries.len();
            guard.entries = entries;
            guard.source = if local { "local".into() } else { "network".into() };
            guard.source_url = if local { None } else { Some(url.clone()) };
            guard.fetched_at = Some(now_secs());
            guard.last_error = None;
            drop(guard);
            log_info!(
                "{}: {count} 个包（{url}）",
                if local { "本地 catalog 已读取" } else { "插件列表已刷新" }
            );
            svcd_plugin::emit("store/catalog", json!({ "entries": count }));
            Ok(count)
        }
        Err(error) => {
            guard.last_error = Some(error.clone());
            drop(guard);
            svcd_plugin::emit("store/catalog", json!({ "ok": false, "error": error }));
            Err(error)
        }
    }
}

/// First source that answers with a list at least as new as `current`.
///
/// A mirror can serve a week-old copy (jsDelivr caches a branch for that long),
/// so a stale answer is not a failure to install — it is a reason to ask the
/// next source instead of stopping here.
/// A catalog that passed the freshness check, with the bytes to cache.
#[derive(Debug)]
struct Fetched {
    entries: Vec<catalog::Entry>,
    text: String,
    url: String,
}

fn fetch_catalog(
    current: &[catalog::Entry],
    settings: &settings::Settings,
    host_data_dir: &Path,
) -> Result<Fetched, String> {
    let _ = current;
    if settings.mode == settings::Mode::Local {
        return load_local_fetched(settings, host_data_dir);
    }
    fetch_from(current, &catalog_sources(settings))
}

fn load_local_fetched(
    settings: &settings::Settings,
    data_dir: &Path,
) -> Result<Fetched, String> {
    let file = settings.local_catalog_file(data_dir)?;
    let root = file
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("{} 没有父目录", file.display()))?;
    let text = fs::read_to_string(&file)
        .map_err(|error| format!("读取本地 catalog {} 失败：{error}", file.display()))?;
    let entries = catalog::parse_json_local(&text, &root)
        .map_err(|error| format!("解析本地 catalog {} 失败：{error}", file.display()))?;
    Ok(Fetched {
        entries,
        text,
        url: root.to_string_lossy().to_string(),
    })
}

fn local_detail(root: &Path, name: &str) -> Result<(PathBuf, String), String> {
    let candidates = [
        root.join("details").join(format!("{name}.md")),
        root.join("plugins").join(name).join("README.md"),
    ];
    for path in candidates {
        if path.is_file() {
            let text = fs::read_to_string(&path)
                .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
            return Ok((path, text));
        }
    }
    Err(format!(
        "本地目录里没有 {name} 的详情文件（details/{name}.md 或 plugins/{name}/README.md）"
    ))
}

fn local_changelog(
    root: &Path,
    name: &str,
    core: bool,
    kind: &str,
    limit: usize,
) -> ToolOutcome {
    let candidates = if core {
        vec![
            root.join("changelog").join("svcd.json"),
            root.join("plugins").join("svcd").join("changelog.json"),
        ]
    } else {
        vec![
            root.join("changelog").join(format!("{name}.json")),
            root.join("plugins").join(name).join("changelog.json"),
        ]
    };
    let path = candidates.iter().find(|path| path.is_file());
    let Some(path) = path else {
        return ToolOutcome::text(
            json!({
                "kind": kind,
                "name": name,
                "url": "",
                "missing": true,
                "releases": [],
            })
            .to_string(),
        );
    };
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => return ToolOutcome::error(format!("读取 {} 失败：{error}", path.display())),
    };
    let document: Value = match serde_json::from_str(&text) {
        Ok(document) => document,
        Err(error) => {
            return ToolOutcome::error(format!("更新日志 {} 不是合法 JSON：{error}", path.display()))
        }
    };
    ToolOutcome::text(
        json!({
            "kind": kind,
            "name": name,
            "url": path.to_string_lossy(),
            "cached": false,
            "local": true,
            "releases": changelog_releases(&document, limit),
        })
        .to_string(),
    )
}

fn copy_local_package(
    root: &Path,
    relative: &str,
    transfer: &Path,
    size_hint: u64,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancelled: &dyn Fn() -> bool,
) -> Result<u64, String> {
    let root = fs::canonicalize(root)
        .map_err(|error| format!("本地 catalog 根目录不可用（{}）：{error}", root.display()))?;
    let source = root.join(relative);
    let canonical = fs::canonicalize(&source)
        .map_err(|error| format!("本地包不存在（{}）：{error}", source.display()))?;
    if !canonical.starts_with(&root) {
        return Err(format!("本地包路径越界：{relative}"));
    }
    if !canonical.is_file() {
        return Err(format!("本地包不是文件：{}", canonical.display()));
    }
    let total = fs::metadata(&canonical)
        .map(|meta| meta.len())
        .unwrap_or(size_hint);
    if let Some(parent) = transfer.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let mut input = fs::File::open(&canonical)
        .map_err(|error| format!("打开 {} 失败：{error}", canonical.display()))?;
    let mut output = fs::File::create(transfer)
        .map_err(|error| format!("创建 {} 失败：{error}", transfer.display()))?;
    let mut buffer = [0u8; 64 * 1024];
    let mut copied = 0u64;
    loop {
        if cancelled() {
            return Err("安装已取消".into());
        }
        let read = input
            .read(&mut buffer)
            .map_err(|error| format!("读取 {} 失败：{error}", canonical.display()))?;
        if read == 0 {
            break;
        }
        output
            .write_all(&buffer[..read])
            .map_err(|error| format!("写入 {} 失败：{error}", transfer.display()))?;
        copied += read as u64;
        progress(copied, Some(total));
    }
    output
        .flush()
        .map_err(|error| format!("写入 {} 失败：{error}", transfer.display()))?;
    progress(copied, Some(total));
    Ok(copied)
}

/// Ask the sources in order; the first one that parses and is not older wins.
fn fetch_from(current: &[catalog::Entry], sources: &[Source]) -> Result<Fetched, String> {
    let mut errors = Vec::new();
    for source in sources {
        match net::fetch_text(&[source.url.as_str()]) {
            Ok((text, url)) => match catalog::parse_json(&text) {
                Ok(entries) => {
                    if let Err(error) = catalog::check_scheme(&entries, source.requires_https()) {
                        errors.push(format!("{url}: {error}"));
                        continue;
                    }
                    if catalog::is_older(&entries, current) {
                        // Worth a line of its own: a stale mirror is why the
                        // configured source loses to the fallback, and that is
                        // invisible when the fallback succeeds.
                        log_warn!("{url}: 返回的列表比当前这份旧，换下一个源");
                        errors.push(format!("{url}: 返回的列表比当前这份旧，换下一个源"));
                        continue;
                    }
                    return Ok(Fetched { entries, text, url });
                }
                Err(error) => errors.push(format!("{url}: {error}")),
            },
            Err(error) => errors.push(error),
        }
    }
    Err(errors.join("；"))
}

fn write_cache(data_dir: &Path, text: &str, url: &str) -> Result<(), String> {
    fs::create_dir_all(data_dir).map_err(|error| format!("{}: {error}", data_dir.display()))?;
    let name = "catalog.json";
    let temporary = data_dir.join(format!("{name}.tmp"));
    let target = data_dir.join(&name);
    fs::write(&temporary, text).map_err(|error| format!("{}: {error}", temporary.display()))?;
    #[cfg(windows)]
    let _ = fs::remove_file(&target);
    fs::rename(&temporary, &target).map_err(|error| format!("{}: {error}", target.display()))?;
    // Stored beside the text: the next start resolves relative icon paths
    // against the catalog that answered, not against a hard-coded host.
    let url_target = data_dir.join(format!("{name}.url"));
    let url_temporary = data_dir.join(format!("{name}.url.tmp"));
    fs::write(&url_temporary, url)
        .map_err(|error| format!("{}: {error}", url_temporary.display()))?;
    #[cfg(windows)]
    let _ = fs::remove_file(&url_target);
    fs::rename(&url_temporary, &url_target)
        .map_err(|error| format!("{}: {error}", url_target.display()))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Job ids are wall-clock milliseconds; a second job that starts in the same
/// millisecond still needs its own id, because the id is what tells a finishing
/// transfer whether it still owns the job (and names its transfer file).
fn next_job_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    loop {
        let last = LAST.load(Ordering::Relaxed);
        let next = now_millis().max(last.saturating_add(1));
        if LAST
            .compare_exchange(last, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return next;
        }
    }
}

fn system_secs(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

fn main() -> Exit {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("download") {
        if let Err(error) = download::run(&args[1..]) {
            eprintln!("store download: {error}");
            std::process::exit(1);
        }
        return;
    }
    // The host runs the manifest's `configCheck` before replacing the live
    // config; a non-zero exit keeps `config.last-good` and answers 409.
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }

    let context = Context::from_env();
    let own_id = OWN_ID.to_string();
    let exe = std::env::current_exe().ok();
    let plugin_dir = context.plugin_dir().map(PathBuf::from);
    let data_dir = plugin_data_dir(exe.as_deref(), plugin_dir.as_deref(), OWN_ID);
    sweep_legacy_caches(&data_dir);
    // The catalog cache and the in-flight downloads both live in `data/`, which
    // the host keeps across upgrades; the version directories do not survive.
    let download_dir = data_dir.join("temp");
    // Nothing can be downloading at startup, so any transfer still here belongs
    // to a process that died mid-download (or to a version that shared `.part`).
    sweep_transfers(&download_dir);
    // Settings first: they decide which cache shape to read and which source
    // the refresher asks. The host's `config` sits in the plugin directory, not
    // in `data/`; `SVCD_CONFIG` is only exported to config-check runs.
    let config = context.config_path().map(PathBuf::from).or_else(|| {
        plugin_root(exe.as_deref(), plugin_dir.as_deref(), OWN_ID).map(|root| root.join("config"))
    });
    let host_data_dir = svcd_data_dir(&data_dir);
    let settings = settings::Settings::load(config.as_deref(), &data_dir);
    let state = Arc::new(Mutex::new(initial_state_with_host_data(
        &data_dir,
        &host_data_dir,
        &settings,
    )));
    log_info!(
        "store 启动: target={TARGET}, 内置/缓存 {} 个包, data={}, downloads={}",
        state.lock().map(|guard| guard.entries.len()).unwrap_or(0),
        data_dir.display(),
        download_dir.display()
    );
    let temp_dir = context
        .temp_dir()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("store-temp"));
    let cancel = context.cancel();
    // Local mode is refreshed synchronously before reads; a background thread
    // would only race those reads and has no remote source to poll.
    if settings.mode == settings::Mode::Online {
        spawn_refresher(
            Arc::clone(&state),
            data_dir.clone(),
            host_data_dir,
            cancel.clone(),
            settings.clone(),
        );
    }

    svcd_plugin::serve(
        context,
        Store {
            state,
            settings,
            data_dir,
            download_dir,
            temp_dir,
            own_id,
            cancel,
            api_base: release::API.to_string(),
        },
    )
}

/// `--check-config`: parse and validate the candidate, print one line, exit.
///
/// Nothing else runs: no data directory, no cache sweep, no network. The check
/// is the only place a config typo is reported instead of being replaced by a
/// default, so it lives in the daemon binary and reuses `settings` — it cannot
/// drift from the keys the runtime knows.
fn check_config() -> Exit {
    let exe = std::env::current_exe().ok();
    let plugin_dir = std::env::var("SVCD_PLUGIN_DIR")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let configured = std::env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    // A candidate handed over by the host is the only answer: falling back to
    // the live file would let a missing candidate pass the check.
    let target = configured.or_else(|| {
        plugin_root(exe.as_deref(), plugin_dir.as_deref(), OWN_ID).map(|root| root.join("config"))
    });
    let Some(target) = target else {
        eprintln!(
            "store: no config to check: SVCD_CONFIG is unset and <plugin dir>/config does not exist"
        );
        std::process::exit(1);
    };
    let data_dir = plugin_data_dir(exe.as_deref(), plugin_dir.as_deref(), OWN_ID);
    let host_data_dir = svcd_data_dir(&data_dir);
    match settings::Settings::check(&target, &host_data_dir) {
        Ok(summary) => println!("{}: {summary}", target.display()),
        Err(error) => {
            eprintln!("store: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("read the manifest");
        declared.sort();

        let mut implemented: Vec<String> = Store::CAPABILITIES
            .iter()
            .map(|name| name.to_string())
            .collect();
        implemented.sort();

        assert_eq!(
            declared, implemented,
            "manifest and code disagree on capabilities"
        );
    }

    #[test]
    fn the_search_schema_declares_the_cache_switch() {
        let manifest: Value = serde_json::from_str(
            &std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/package/manifest.json"
            ))
            .expect("read the manifest"),
        )
        .expect("manifest json");
        let search = manifest["capabilities"]
            .as_array()
            .expect("capabilities")
            .iter()
            .find(|capability| capability["name"] == "search")
            .expect("search capability");
        let cache = &search["inputSchema"]["properties"]["cache"];
        assert_eq!(cache["type"], json!("boolean"));
        assert_eq!(cache["default"], json!(true));
    }

    #[test]
    fn cache_is_true_unless_the_caller_asks_for_a_sync() {
        assert_eq!(cache_requested(&json!({})), Ok(true));
        assert_eq!(cache_requested(&json!({"cache": true})), Ok(true));
        assert_eq!(cache_requested(&json!({"cache": false})), Ok(false));
        assert_eq!(
            cache_requested(&json!({"cache": "no"})),
            Err("cache 必须是布尔".to_string())
        );
    }

    #[test]
    fn the_sync_wait_stops_at_the_budget() {
        assert!(!wait_until_idle(
            || false,
            Duration::from_secs(5),
            Duration::ZERO
        ));
        let mut calls = 0;
        assert!(wait_until_idle(
            || {
                calls += 1;
                calls > 2
            },
            Duration::from_secs(5),
            Duration::ZERO
        ));
        assert_eq!(calls, 3);
    }

    fn sync_test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "store-{name}-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_synced_search_waits_for_the_refresh_it_found_running() {
        let dir = sync_test_dir("sync-wait");
        let store = store_with(&dir, job("done"));
        store.state.lock().unwrap().refreshing = true;
        // The fetch thread clears the flag when it finishes; this thread plays
        // that part so the wait has something to observe.
        let state = Arc::clone(&store.state);
        let fetch = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            state.lock().unwrap().refreshing = false;
        });
        let note = store.sync_before_search(Duration::from_secs(5));
        fetch.join().unwrap();
        assert!(
            note.is_none(),
            "a refresh that finished inside the budget is the answer, not a timeout"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_synced_search_reports_the_budget_it_ran_out_of() {
        let dir = sync_test_dir("sync-timeout");
        let store = store_with(&dir, job("done"));
        store.state.lock().unwrap().refreshing = true;
        let note = store.sync_before_search(Duration::ZERO);
        assert!(
            note.is_some_and(|note| note.contains("超时")),
            "an unfinished refresh must be reported, not silently ignored"
        );
        store.state.lock().unwrap().refreshing = false;
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_plugin_changelog_respects_the_limit_and_survives_bad_documents() {
        let document = json!({
            "schema": 1,
            "id": "demo",
            "releases": [
                {"version": "1.2.0", "released": "2026-11-03T00:00:00Z", "notes": "- c"},
                {"version": "1.1.0", "released": "2026-11-02T00:00:00Z", "notes": "- b"},
                {"version": "1.0.0", "released": "2026-11-01T00:00:00Z", "notes": "- a"}
            ]
        });
        let releases = changelog_releases(&document, 2);
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[0]["version"], "1.2.0");
        assert_eq!(releases[1]["version"], "1.1.0");
        // A document without a releases array (an error page that still parsed,
        // or a file that vanished) degrades to "no releases", never a panic.
        assert!(changelog_releases(&json!({"schema": 1}), 5).is_empty());
    }

    #[test]
    fn the_answer_caches_live_under_the_host_temp_root() {
        let temp = std::path::PathBuf::from("host-temp");
        let root = cache_root(&temp);
        assert_eq!(root, temp.join("store"));
        assert_eq!(
            changelog_cache_path(&root, "ddns"),
            root.join("changelog").join("ddns.json")
        );
        assert!(root.join("changelog").join("ddns.json").starts_with(&temp));
    }

    #[test]
    fn legacy_caches_are_swept_and_real_data_is_kept() {
        let dir = std::env::temp_dir().join(format!(
            "store-legacy-caches-{}-{}",
            std::process::id(),
            now_millis()
        ));
        std::fs::create_dir_all(dir.join("changelog")).unwrap();
        std::fs::create_dir_all(dir.join("details")).unwrap();
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::write(dir.join("changelog").join("demo.json"), "{}").unwrap();
        sweep_legacy_caches(&dir);
        assert!(
            !dir.join("changelog").exists(),
            "old changelog cache must go"
        );
        assert!(!dir.join("details").exists(), "old detail cache must go");
        assert!(
            dir.join("plugins").is_dir(),
            "the sweep must spare real data"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_changelog_is_cached_per_plugin_and_served_while_fresh() {
        let dir = std::env::temp_dir().join(format!(
            "store-changelog-cache-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let root = cache_root(&dir);
        let path = changelog_cache_path(&root, "demo");
        assert_eq!(path, dir.join("store").join("changelog").join("demo.json"));
        let document = json!({"schema": 1, "id": "demo", "releases": [{"version": "1.0.0"}]});
        write_changelog_cache(&path, &document).expect("cache write");
        let (fetched_at, cached) = read_changelog_cache(&path).expect("cache read");
        assert!(changelog_is_fresh(fetched_at));
        assert_eq!(cached["releases"][0]["version"], "1.0.0");
        // A file that predates the TTL still reads: it is the stale fallback a
        // blocked mirror serves instead of an error.
        assert!(!changelog_is_fresh(
            fetched_at.saturating_sub(CHANGELOG_TTL_SECS + 1)
        ));
        assert!(read_changelog_cache(&changelog_cache_path(&root, "missing")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plugin_id_must_look_like_a_plugin_id() {
        assert!(valid_plugin_id("store"));
        assert!(valid_plugin_id("meow"));
        assert!(valid_plugin_id("ddns2"));
        assert!(valid_plugin_id("a_b"));
        for bad in ["", "../etc", "Plugin", "a/b", "a.b", "-lead"] {
            assert!(!valid_plugin_id(bad), "{bad} must be rejected");
        }
    }

    #[test]
    fn the_changelog_chain_is_qiniu_then_gitee_then_github() {
        let urls = changelog_sources(&settings::Settings::default(), "demo", false);
        assert_eq!(
            urls[0], "http://spk.webx.xin/changelog/demo.json",
            "the bucket is the first hop"
        );
        assert_eq!(
            urls[1],
            "https://gitee.com/webxxxxx/plugins/raw/main/plugins/demo/changelog.json"
        );
        assert_eq!(
            urls[2],
            "https://raw.githubusercontent.com/webxxxxx/plugins/main/plugins/demo/changelog.json"
        );
        assert!(urls
            .iter()
            .skip(1)
            .all(|url| url.contains("/plugins/demo/changelog.json")));

        // A different bucket is a config edit, not a rebuild.
        let urls = changelog_sources(
            &settings::Settings {
                qiniu_base: "https://dl.example.com".into(),
                ..settings::Settings::default()
            },
            "demo",
            false,
        );
        assert_eq!(urls[0], "https://dl.example.com/changelog/demo.json");
        assert!(urls.iter().all(|url| !url.contains("/changelog/svcd.json")));
    }

    #[test]
    fn the_core_changelog_reads_the_same_chain() {
        let urls = changelog_sources(&settings::Settings::default(), "svcd", true);
        assert_eq!(urls[0], "http://spk.webx.xin/changelog/svcd.json");
        assert_eq!(
            urls[1],
            "https://gitee.com/webxxxxx/plugins/raw/main/changelog/svcd.json"
        );
        assert_eq!(
            urls[2],
            "https://raw.githubusercontent.com/webxxxxx/plugins/main/changelog/svcd.json"
        );
        assert!(urls.iter().all(|url| url.ends_with("/changelog/svcd.json")));
    }

    #[test]
    fn the_changelog_kind_defaults_to_plugin_and_rejects_unknown_values() {
        assert!(!changelog_kind(&json!({"name": "demo"})).expect("absent kind is a plugin"));
        assert!(!changelog_kind(&json!({"kind": "plugin", "name": "demo"})).expect("plugin"));
        assert!(changelog_kind(&json!({"kind": "core"})).expect("core"));
        assert!(changelog_kind(&json!({"kind": "Core"})).is_err());
        assert!(changelog_kind(&json!({"kind": 1})).is_err());
    }

    #[test]
    fn the_core_changelog_answers_from_the_mirror_without_a_plugin_id() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::thread;

        let dir = std::env::temp_dir().join(format!(
            "store-core-changelog-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let document = r#"{"schema":1,"id":"svcd","releases":[{"version":"0.1.86","released":"2026-12-02T22:05:06Z","notes":"- feat: 新功能"}]}"#;
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                document.len(),
                document
            )
            .unwrap();
        });
        let store = store_with_settings(
            &dir,
            job("done"),
            settings::Settings {
                qiniu_base: format!("http://{address}"),
                ..settings::Settings::default()
            },
        );
        match store.changelog(&json!({"kind": "core", "limit": 5})) {
            ToolOutcome::Text(text) => {
                let body: Value = serde_json::from_str(&text).expect("changelog returns JSON");
                assert_eq!(body["kind"], "core");
                assert_eq!(body["name"], "svcd");
                assert_eq!(body["releases"][0]["version"], "0.1.86");
                assert_eq!(body["releases"][0]["notes"], "- feat: 新功能");
            }
            _ => panic!("expected a text result"),
        }
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_catalog_chain_is_qiniu_then_gitee_then_github() {
        // Fixed order, no setting: the bucket first, Gitee second, then GitHub
        // through its raw endpoint and the CDN proxies.
        let urls = catalog_sources(&settings::Settings::default());
        assert_eq!(urls[0].url, "http://spk.webx.xin/index.json");
        assert_eq!(
            urls[1].url,
            "https://gitee.com/webxxxxx/plugins/raw/main/docs/index.json"
        );
        assert_eq!(
            urls[2].url,
            "https://raw.githubusercontent.com/webxxxxx/plugins/main/docs/index.json"
        );
        assert_eq!(urls.len(), 2 + CATALOG_TEMPLATES.len());
        assert!(urls.iter().all(|source| source.url.ends_with("index.json")));

        // Moving a base is a config edit; the CDN templates follow the repo.
        let moved = settings::Settings {
            qiniu_base: "https://dl.example.com".into(),
            github_base: "https://github.com/acme/widgets".into(),
            ..settings::Settings::default()
        };
        let urls = catalog_sources(&moved);
        assert_eq!(urls[0].url, "https://dl.example.com/index.json");
        assert!(urls
            .iter()
            .skip(2)
            .any(|source| source.url.contains("acme/widgets")));
        assert!(!urls[0].requires_https() || urls[0].url.starts_with("https://"));
    }

    #[test]
    fn a_cache_from_another_base_does_not_count_as_fresh() {
        let default = settings::Settings::default();
        assert!(source_matches_settings(
            &default,
            "http://spk.webx.xin/index.json"
        ));
        assert!(source_matches_settings(
            &default,
            "https://gitee.com/webxxxxx/plugins/raw/main/docs/index.json"
        ));
        assert!(!source_matches_settings(
            &default,
            "https://dl.example.com/index.json"
        ));

        // The same cache row is fresh again once the bucket is configured back.
        let moved = settings::Settings {
            qiniu_base: "https://dl.example.com".into(),
            ..settings::Settings::default()
        };
        assert!(source_matches_settings(
            &moved,
            "https://dl.example.com/index.json"
        ));
        assert!(!source_matches_settings(
            &moved,
            "https://dl.example.com/elsewhere.json"
        ));
        assert!(!source_matches_settings(
            &moved,
            "http://spk.webx.xin/index.json"
        ));
    }

    #[test]
    fn a_qiniu_source_is_fetched_parsed_and_kept_in_its_own_format() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = r#"{"schema":1,"packages":[{"plugin":"meow","version":"1.0.2",
            "platform":"x86_64-unknown-linux-gnu","size":2048,
            "url":"https://dl.example.com/meow-1.0.2-x86_64-unknown-linux-gnu.spk"}]}"#
            .to_string();
        let server_body = body.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_body.len()
            )
            .unwrap();
            stream.write_all(server_body.as_bytes()).unwrap();
        });

        let sources = vec![Source {
            url: format!("http://{address}/index.json"),
        }];
        let fetched = fetch_from(&[], &sources).expect("the local index answers");
        server.join().unwrap();

        assert_eq!(fetched.text, body);
        assert_eq!(fetched.url, format!("http://{address}/index.json"));
        assert_eq!(fetched.entries.len(), 1);
        assert_eq!(fetched.entries[0].name, "meow");
        assert_eq!(fetched.entries[0].size, "2.0 KiB");
    }

    #[test]
    fn an_http_source_may_point_at_http_packages() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = r#"{"schema":1,"packages":[{"plugin":"meow","version":"1.0.2",
            "platform":"x86_64-unknown-linux-gnu","size":1024,
            "url":"http://127.0.0.1:1/meow-1.0.2-x86_64-unknown-linux-gnu.spk"}]}"#
            .to_string();
        let server_body = body.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                server_body.len(),
                server_body
            )
            .unwrap();
        });

        // The source itself is http, so plaintext packages are the same
        // bargain and are not refused.
        let sources = vec![Source {
            url: format!("http://{address}/index.json"),
        }];
        let fetched = fetch_from(&[], &sources).expect("plaintext mirror is usable");
        server.join().unwrap();
        assert!(fetched.entries[0].url.starts_with("http://"));

        // The same bytes cached while the user was on http become unusable the
        // moment `qiniu_base` goes back to https.
        let dir = std::env::temp_dir().join(format!(
            "store-http-cache-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("catalog.json"), &body).unwrap();
        assert!(cached_state(&dir, false).is_some());
        assert!(cached_state(&dir, true).is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_source_that_answers_with_the_wrong_shape_is_skipped() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        // A Markdown table behind an `index.json` URL: rejected, not guessed.
        let body = "# 插件下载\n\n| 插件 | 版本 |\n| --- | --- |\n";
        let server_body = body.to_string();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                server_body.len(),
                server_body
            )
            .unwrap();
        });

        let sources = vec![Source {
            url: format!("http://{address}/index.json"),
        }];
        let error = fetch_from(&[], &sources).unwrap_err();
        server.join().unwrap();
        assert!(error.contains("JSON"), "{error}");
    }

    #[test]
    fn the_cache_is_json_and_a_leftover_markdown_one_is_ignored() {
        let dir = std::env::temp_dir().join(format!(
            "store-cache-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("catalog.json"),
            r#"{"schema":1,"packages":[{"plugin":"from-json","version":"2.0.0",
                "platform":"x86_64-unknown-linux-gnu","size":1024,
                "url":"https://dl.example.com/from-json-2.0.0-x86_64-unknown-linux-gnu.spk"}]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("catalog.md"),
            "| 插件 | 版本 | 平台 | 大小 | 下载地址 |\n| --- | --- | --- | ---: | --- |\n| from-markdown | 1.0.0 | x86_64-unknown-linux-gnu | 1.0 KiB | [a](https://github.com/o/r/releases/download/v1/from-markdown-1.0.0-x86_64-unknown-linux-gnu.spk) |\n",
        )
        .unwrap();

        // The data file is JSON; that cache is what starts the page.
        let state = initial_state(&dir, &settings::Settings::default());
        assert_eq!(state.source, "cache");
        assert_eq!(state.entries[0].name, "from-json");

        // A leftover Markdown cache from an older store is not data any more:
        // with no JSON cache the built-in snapshot answers instead of a parser
        // that no longer exists.
        fs::remove_file(dir.join("catalog.json")).unwrap();
        let state = initial_state(&dir, &settings::Settings::default());
        assert_eq!(state.source, "snapshot");
        assert_ne!(state.entries[0].name, "from-markdown");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cache_from_another_source_is_not_treated_as_fresh() {
        let dir = std::env::temp_dir().join(format!(
            "store-source-cache-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("catalog.json"),
            r#"{"schema":1,"packages":[{"plugin":"demo","version":"1.0.0",
                "platform":"x86_64-unknown-linux-gnu","size":1024,
                "url":"https://example.com/demo-1.0.0-x86_64-unknown-linux-gnu.spk"}]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("catalog.json.url"),
            "http://spk.webx.xin/index.json",
        )
        .unwrap();

        let default = settings::Settings::default();
        let state = initial_state(&dir, &default);
        assert!(state.fetched_at.is_some(), "a configured base is fresh");

        let moved = settings::Settings {
            qiniu_base: "https://dl.example.com".into(),
            ..settings::Settings::default()
        };
        let state = initial_state(&dir, &moved);
        assert!(
            state.fetched_at.is_none(),
            "a cache from a base that is no longer configured must not count as fresh"
        );
        assert_eq!(state.entries[0].name, "demo");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cache_keeps_the_catalog_url_so_relative_icons_resolve() {
        let dir = std::env::temp_dir().join(format!(
            "store-icon-cache-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("catalog.json"),
            r#"{"schema":1,"packages":[{"plugin":"demo","version":"1.0.0",
                "platform":"x86_64-unknown-linux-gnu","size":1024,
                "icon":"icons/demo-abc.png",
                "url":"https://example.com/demo-1.0.0-x86_64-unknown-linux-gnu.spk"}]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("catalog.json.url"),
            "https://raw.githubusercontent.com/webxxxxx/plugins/main/docs/index.json",
        )
        .unwrap();

        let state = initial_state(&dir, &settings::Settings::default());
        assert_eq!(
            state.source_url.as_deref(),
            Some("https://raw.githubusercontent.com/webxxxxx/plugins/main/docs/index.json")
        );
        let entry = &state.entries[0];
        assert_eq!(
            resolve_icon(
                state.source_url.as_deref(),
                entry.meta.icon.as_deref().unwrap()
            ),
            Some(
                "https://raw.githubusercontent.com/webxxxxx/plugins/main/docs/icons/demo-abc.png"
                    .to_string()
            )
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn data_lives_under_the_plugin_root() {
        // The installed payload path is <plugin>/<version>/payload/bin/<exe>.
        let installed = Path::new("/data/plugins/store/0.1.8/payload/bin/store");
        assert_eq!(
            plugin_data_dir(Some(installed), None, "store"),
            Path::new("/data/plugins/store/data"),
            "a payload walks up to its plugin directory"
        );
        // The host exports the plugin directory; it wins over the payload path.
        assert_eq!(
            plugin_data_dir(
                Some(installed),
                Some(Path::new("/srv/plugins/store")),
                "store"
            ),
            Path::new("/srv/plugins/store/data"),
            "SVCD_PLUGIN_DIR is where the host put us"
        );
        // A binary built by hand is not inside a package; nothing may land next
        // to it in the source tree.
        let hand_built = Path::new("/repo/target/release/store");
        assert_eq!(
            plugin_data_dir(Some(hand_built), None, "store"),
            std::env::temp_dir().join("store")
        );
        assert_eq!(
            plugin_data_dir(None, None, "store"),
            std::env::temp_dir().join("store")
        );
        // Settings live in the plugin directory, not in data/.
        assert_eq!(
            plugin_root(Some(installed), None, "store"),
            Some(Path::new("/data/plugins/store").to_path_buf())
        );
        assert_eq!(plugin_root(Some(hand_built), None, "store"), None);
    }

    #[test]
    fn package_names_are_sanitized() {
        assert_eq!(safe_part("meow"), "meow");
        assert_eq!(safe_part("a/b c"), "a_b_c");
        assert_eq!(safe_part(""), "package");
    }

    #[test]
    fn package_file_keeps_the_device_suffix() {
        let entry = catalog::Entry {
            kind: catalog::Kind::Plugin,
            name: "sshd".into(),
            version: "1.0.0".into(),
            platform: "x86_64-unknown-linux-gnu".into(),
            size: "2.8 MiB".into(),
            size_bytes: 2_936_013,
            url: "https://github.com/webxxxxx/plugins/releases/download/v1/sshd-1.0.0-x86_64-unknown-linux-gnu-sr6110.spk".into(),
            device: Some("sr6110".into()),
            meta: Default::default(),
        };
        assert_eq!(
            package_file(&entry),
            "sshd-1.0.0-x86_64-unknown-linux-gnu-sr6110.spk"
        );
    }

    fn job(phase: &str) -> Job {
        Job {
            id: 1,
            name: "meow".into(),
            version: "1.0.1".into(),
            platform: "x86_64-unknown-linux-gnu".into(),
            device: None,
            phase: phase.into(),
            downloaded: 0,
            total: None,
            message: String::new(),
            done: false,
            ok: false,
            started_at: 0,
            path: None,
        }
    }

    #[test]
    fn delete_is_allowed_until_the_host_owns_the_install() {
        assert!(can_delete(&job("queued")));
        assert!(can_delete(&job("downloading")));
        assert!(can_delete(&job("ready")));
        assert!(can_delete(&job("error")));
        assert!(can_delete(&job("done")));
        assert!(!can_delete(&job("installing")));
    }

    #[test]
    fn a_download_stops_when_its_job_is_deleted() {
        let state = Arc::new(Mutex::new(State {
            entries: Vec::new(),
            source: "test".into(),
            source_url: None,
            fetched_at: None,
            last_error: None,
            refreshing: false,
            job: Some(job("downloading")),
        }));
        assert!(job_is_current(&state, 1));
        state.lock().unwrap().job = None;
        assert!(!job_is_current(&state, 1));
    }

    #[test]
    fn a_deleted_download_does_not_break_the_next_one() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::Condvar;

        const CHUNK: usize = 4096;
        let body: Vec<u8> = (0..CHUNK * 2).map(|index| (index % 251) as u8).collect();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        // Each connection sends one chunk, then waits for this test to release
        // it, so the first download can sit in a read while the second starts.
        let gate = Arc::new((Mutex::new(Vec::<usize>::new()), Condvar::new()));
        let server_gate = Arc::clone(&gate);
        let serve_body = body.clone();
        let server = thread::spawn(move || {
            let mut index = 0usize;
            for connection in listener.incoming().take(2) {
                let Ok(mut stream) = connection else {
                    return;
                };
                index += 1;
                let gate = Arc::clone(&server_gate);
                let chunk = serve_body.clone();
                let position = index - 1;
                thread::spawn(move || {
                    let mut request = [0u8; 1024];
                    let _ = stream.read(&mut request);
                    let headers = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        chunk.len()
                    );
                    if stream.write_all(headers.as_bytes()).is_err()
                        || stream.write_all(&chunk[..CHUNK]).is_err()
                    {
                        return;
                    }
                    let _ = stream.flush();
                    let (lock, ready) = &*gate;
                    let mut released = lock.lock().unwrap();
                    while !released.contains(&position) {
                        released = ready.wait(released).unwrap();
                    }
                    drop(released);
                    let _ = stream.write_all(&chunk[CHUNK..]);
                    let _ = stream.flush();
                });
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "store-race-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with(&dir, job("done"));
        {
            let mut state = store.state.lock().unwrap();
            state.job = None;
            state.entries = vec![catalog::Entry {
                kind: catalog::Kind::Plugin,
                name: "hysteria".into(),
                version: "1.0.0".into(),
                platform: "android-arm64".into(),
                size: "15.7 MiB".into(),
                size_bytes: body.len() as u64,
                url: format!("http://{address}/package.spk"),
                device: None,
                meta: Default::default(),
            }];
        }

        let first = start(&store);
        wait_for(&store, first, |job| job.downloaded > 0);
        // Give the first thread time to park in its read.
        thread::sleep(Duration::from_millis(100));
        assert!(matches!(store.download_cancel(), ToolOutcome::Text(_)));

        let second = start(&store);
        // Progress is published every 250 ms, so wait for the phase and give the
        // second thread time to create its part and park in its first read.
        wait_for(&store, second, |job| job.phase == "downloading");
        thread::sleep(Duration::from_millis(150));

        // The first thread wakes up here and runs its cleanup, then the second
        // transfer is allowed to finish.
        release(&gate, 0);
        thread::sleep(Duration::from_millis(200));
        release(&gate, 1);

        let finished = wait_for(&store, second, |job| job.done || job.phase == "ready");
        assert_eq!(
            finished.phase, "ready",
            "重新下载必须完成，而不是报 os error 2：{}",
            finished.message
        );
        assert_eq!(
            fs::read(
                dir.join("incoming")
                    .join("hysteria-1.0.0-android-arm64.spk")
            )
            .unwrap(),
            body,
            "宿主临时目录里必须是完整的包"
        );

        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    fn start(store: &Store) -> u64 {
        let outcome = store.start_download(&json!({
            "kind": "plugin",
            "name": "hysteria",
            "version": "1.0.0",
            "platform": "android-arm64"
        }));
        assert!(
            !matches!(outcome, ToolOutcome::Error(_)),
            "start_download must accept a new job"
        );
        store
            .state
            .lock()
            .unwrap()
            .job
            .as_ref()
            .map(|job| job.id)
            .expect("a job is published before the thread starts")
    }

    fn wait_for(store: &Store, id: u64, mut check: impl FnMut(&Job) -> bool) -> Job {
        let mut last = None;
        for _ in 0..600 {
            if let Some(job) = store.state.lock().unwrap().job.clone() {
                if job.id == id && check(&job) {
                    return job;
                }
                last = Some(job_json(&job));
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("job {id} never reached the expected state; last seen: {last:?}");
    }

    fn release(gate: &(Mutex<Vec<usize>>, std::sync::Condvar), index: usize) {
        let (lock, ready) = gate;
        lock.lock().unwrap().push(index);
        ready.notify_all();
    }

    fn store_with_settings(dir: &Path, job: Job, settings: settings::Settings) -> Store {
        let mut store = store_with(dir, job);
        store.settings = settings;
        store
    }

    fn store_with(dir: &Path, job: Job) -> Store {
        Store {
            settings: settings::Settings::default(),
            state: Arc::new(Mutex::new(State {
                entries: Vec::new(),
                source: "test".into(),
                source_url: None,
                fetched_at: None,
                last_error: None,
                refreshing: false,
                job: Some(job),
            })),
            data_dir: dir.to_path_buf(),
            download_dir: dir.to_path_buf(),
            temp_dir: dir.to_path_buf(),
            own_id: "store".into(),
            cancel: Cancel::default(),
            api_base: release::API.into(),
        }
    }

    #[test]
    fn search_plugins_marks_the_store_itself() {
        let dir = std::env::temp_dir().join(format!(
            "store-list-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with(&dir, job("done"));
        {
            let mut state = store.state.lock().unwrap();
            state.job = None;
            state.entries = vec![catalog::Entry {
                kind: catalog::Kind::Plugin,
                name: "store".into(),
                version: "0.1.9".into(),
                platform: "x86_64-unknown-linux-gnu".into(),
                size: "1.8 MiB".into(),
                size_bytes: 1_873_408,
                url: "https://example.test/store-0.1.9.spk".into(),
                device: None,
                meta: Default::default(),
            }];
        }

        match store.search(
            &json!({ "kind": "plugin", "scope": "all", "platform": "x86_64-unknown-linux-gnu" }),
        ) {
            ToolOutcome::Text(text) => {
                let body: Value = serde_json::from_str(&text).expect("search returns JSON");
                assert_eq!(body["self"], "store");
                assert_eq!(body["total"], 1);
            }
            _ => panic!("expected a text result"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_plugins_filters_by_category_and_reports_the_vocabulary() {
        let dir = std::env::temp_dir().join(format!(
            "store-category-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with(&dir, job("done"));
        let entry = |name: &str, category: Option<&str>| catalog::Entry {
            kind: catalog::Kind::Plugin,
            name: name.into(),
            version: "1.0.0".into(),
            platform: "x86_64-unknown-linux-gnu".into(),
            size: "1.0 MiB".into(),
            size_bytes: 1024 * 1024,
            url: format!("https://example.test/{name}-1.0.0.spk"),
            device: None,
            meta: catalog::Meta {
                category: category.map(str::to_string),
                ..catalog::Meta::default()
            },
        };
        {
            let mut state = store.state.lock().unwrap();
            state.job = None;
            state.entries = vec![
                entry("network-one", Some("network")),
                entry("network-two", Some("network")),
                entry("plain", None),
            ];
        }

        let search = |arguments: Value| match store.search(&arguments) {
            ToolOutcome::Text(text) => serde_json::from_str::<Value>(&text).expect("JSON"),
            _ => panic!("expected a text result"),
        };
        let all = search(json!({ "kind": "plugin", "scope": "all" }));
        assert_eq!(all["total"], 3);
        assert_eq!(
            all["categories"],
            json!([{"name": "network", "count": 2}]),
            "{all}"
        );
        assert_eq!(
            all["items"][0]["variants"][0]["category"], "network",
            "the row carries what the catalog declared"
        );
        let plain = all["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == "plain")
            .expect("plain row");
        assert_eq!(plain["variants"][0]["category"], "other");

        let network = search(json!({ "kind": "plugin", "scope": "all", "category": "network" }));
        assert_eq!(network["total"], 2);
        assert!(network["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["variants"][0]["category"] == "network"));

        let other = search(json!({ "kind": "plugin", "scope": "all", "category": "other" }));
        assert_eq!(other["total"], 1, "unlabelled rows are the other bucket");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_exposes_display_fields_and_resolves_the_icon_against_the_catalog() {
        let dir = std::env::temp_dir().join(format!(
            "store-list-meta-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with(&dir, job("done"));
        {
            let mut state = store.state.lock().unwrap();
            state.job = None;
            state.source_url = Some(
                "https://raw.githubusercontent.com/webxxxxx/plugins/main/docs/index.json".into(),
            );
            state.entries = vec![catalog::Entry {
                kind: catalog::Kind::Plugin,
                name: "demo".into(),
                version: "1.0.0".into(),
                platform: "x86_64-unknown-linux-gnu".into(),
                size: "1.0 MiB".into(),
                size_bytes: 1024 * 1024,
                url: "https://example.test/demo-1.0.0.spk".into(),
                device: None,
                meta: catalog::Meta {
                    category: None,
                    id: Some("demo".into()),
                    display_name: Some("演示".into()),
                    summary: Some("一句话简介".into()),
                    author: Some(catalog::Author {
                        name: "张三".into(),
                        url: Some("https://example.com/zhang".into()),
                    }),
                    publisher: Some(catalog::Publisher {
                        vendor_id: Some("acme".into()),
                        name: "Acme".into(),
                        url: Some("https://acme.example".into()),
                        key_id: Some("acme-2026".into()),
                    }),
                    homepage: Some("https://example.com/demo".into()),
                    detail_url: Some("https://example.com/demo/README.md".into()),
                    license: Some("MIT".into()),
                    has_ui: Some(true),
                    icon: Some("icons/demo-abc.png".into()),
                },
            }];
        }

        match store.search(
            &json!({ "kind": "plugin", "scope": "all", "platform": "x86_64-unknown-linux-gnu" }),
        ) {
            ToolOutcome::Text(text) => {
                let body: Value = serde_json::from_str(&text).expect("search returns JSON");
                let variant = &body["items"][0]["variants"][0];
                assert_eq!(variant["display_name"], "演示");
                assert_eq!(variant["summary"], "一句话简介");
                assert_eq!(
                    variant["icon_url"],
                    "https://raw.githubusercontent.com/webxxxxx/plugins/main/docs/icons/demo-abc.png"
                );
                assert_eq!(variant["author"]["name"], "张三");
                assert_eq!(variant["publisher"]["vendorId"], "acme");
                assert_eq!(variant["publisher"]["keyId"], "acme-2026");
                assert_eq!(variant["detail_url"], "https://example.com/demo/README.md");
                assert_eq!(variant["issues_url"], Value::Null);
                assert_eq!(variant["license"], "MIT");
                assert_eq!(variant["has_ui"], true);
            }
            _ => panic!("expected a text result"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_gitee_source_resolves_icons_and_display_links_to_gitee() {
        let dir = std::env::temp_dir().join(format!(
            "store-list-gitee-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with_settings(&dir, job("done"), settings::Settings::default());
        {
            let mut state = store.state.lock().unwrap();
            state.job = None;
            state.source_url =
                Some("https://gitee.com/webxxxxx/plugins/raw/main/docs/index.json".into());
            state.entries = vec![catalog::Entry {
                kind: catalog::Kind::Plugin,
                name: "demo".into(),
                version: "1.0.0".into(),
                platform: "x86_64-unknown-linux-gnu".into(),
                size: "1.0 MiB".into(),
                size_bytes: 1024 * 1024,
                url: "https://github.com/webxxxxx/plugins/releases/download/v1/demo.spk".into(),
                device: None,
                meta: catalog::Meta {
                    category: None,
                    id: Some("demo".into()),
                    display_name: Some("演示".into()),
                    summary: Some("一句话简介".into()),
                    author: Some(catalog::Author {
                        name: "webxxxxx".into(),
                        url: Some("https://github.com/webxxxxx".into()),
                    }),
                    publisher: Some(catalog::Publisher {
                        vendor_id: Some("webxxxxx".into()),
                        name: "webxxxxx".into(),
                        url: Some("https://github.com/webxxxxx".into()),
                        key_id: Some("signing".into()),
                    }),
                    homepage: Some(
                        "https://github.com/webxxxxx/plugins/tree/main/plugins/demo".into(),
                    ),
                    detail_url: Some(
                        "https://raw.githubusercontent.com/webxxxxx/plugins/main/plugins/demo/README.md".into(),
                    ),
                    license: Some("MIT".into()),
                    has_ui: Some(false),
                    icon: Some("icons/demo-abc.svg".into()),
                },
            }];
        }

        match store.search(
            &json!({ "kind": "plugin", "scope": "all", "platform": "x86_64-unknown-linux-gnu" }),
        ) {
            ToolOutcome::Text(text) => {
                let body: Value = serde_json::from_str(&text).expect("search returns JSON");
                let variant = &body["items"][0]["variants"][0];
                assert_eq!(
                    variant["icon_url"],
                    "https://gitee.com/webxxxxx/plugins/raw/main/docs/icons/demo-abc.svg"
                );
                assert_eq!(
                    variant["detail_url"],
                    "https://gitee.com/webxxxxx/plugins/raw/main/plugins/demo/README.md"
                );
                assert_eq!(
                    variant["homepage"],
                    "https://gitee.com/webxxxxx/plugins/tree/main/plugins/demo"
                );
                assert_eq!(
                    variant["issues_url"],
                    "https://github.com/webxxxxx/plugins/issues"
                );
                assert_eq!(variant["author"]["url"], "https://gitee.com/webxxxxx");
                assert_eq!(variant["publisher"]["url"], "https://gitee.com/webxxxxx");
                assert_eq!(
                    variant["url"],
                    "https://github.com/webxxxxx/plugins/releases/download/v1/demo.spk"
                );
            }
            _ => panic!("expected a text result"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detail_without_a_catalog_url_is_a_clear_error() {
        let dir = std::env::temp_dir().join(format!(
            "store-detail-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with(&dir, job("done"));
        {
            let mut state = store.state.lock().unwrap();
            state.job = None;
            state.entries = vec![catalog::Entry {
                kind: catalog::Kind::Plugin,
                name: "demo".into(),
                version: "1.0.0".into(),
                platform: "x86_64-unknown-linux-gnu".into(),
                size: "1.0 MiB".into(),
                size_bytes: 1024,
                url: "https://example.test/demo-1.0.0.spk".into(),
                device: None,
                meta: Default::default(),
            }];
        }
        match store.detail(&json!({
            "name": "demo",
            "version": "1.0.0",
            "platform": "x86_64-unknown-linux-gnu"
        })) {
            ToolOutcome::Error(error) => {
                assert!(error.contains("没有提供详细说明"), "{error}")
            }
            _ => panic!("expected an error"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_download_deletes_packages_and_part_files() {
        let dir = std::env::temp_dir().join(format!(
            "store-remove-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let package = dir.join("meow-1.0.1-x86_64-unknown-linux-gnu.spk");
        fs::write(&package, b"spk").unwrap();
        let part = net::part_path(&package);
        fs::write(&part, b"spk").unwrap();

        remove_download(&package);
        remove_download(&part);
        assert!(!package.exists());
        assert!(!part.exists());
        // Deleting an already-gone file is not an error.
        remove_download(&package);
        let _ = fs::remove_dir_all(&dir);
    }

    /// #18: transfers left by a process that died mid-download (or the shared
    /// `.part` older versions wrote) are cleared at startup; the cache is data,
    /// so it stays.
    #[test]
    fn startup_clears_transfers_but_keeps_the_cache() {
        let dir = std::env::temp_dir().join(format!(
            "store-sweep-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let cache = dir.join("meow-1.0.1-x86_64-unknown-linux-gnu.spk");
        let transfer = dir.join("meow-1.0.1-x86_64-unknown-linux-gnu.spk.7.download");
        let part = dir.join("meow-1.0.1-x86_64-unknown-linux-gnu.spk.7.download.part");
        let legacy = dir.join("meow-1.0.1-x86_64-unknown-linux-gnu.spk.part");
        for path in [&cache, &transfer, &part, &legacy] {
            fs::write(path, b"spk").unwrap();
        }

        sweep_transfers(&dir);

        assert!(cache.exists(), "the cache is not a transfer");
        assert!(!transfer.exists());
        assert!(!part.exists());
        assert!(!legacy.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_jobs_never_share_an_id() {
        let first = next_job_id();
        let second = next_job_id();
        assert!(second > first, "{second} must outrank {first}");
    }

    #[test]
    fn search_and_download_reject_bad_arguments_before_touching_the_network() {
        let dir = std::env::temp_dir().join(format!(
            "store-release-args-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with(&dir, job("done"));

        for arguments in [
            json!({}),
            json!({ "kind": "nope" }),
            json!({ "kind": "release", "repo": 7 }),
        ] {
            match store.search(&arguments) {
                ToolOutcome::Error(text) => assert!(!text.is_empty(), "{arguments}"),
                ToolOutcome::Text(text) => panic!("expected an error for {arguments}: {text}"),
                ToolOutcome::Blob { .. } => panic!("expected an error for {arguments}"),
            }
        }
        for arguments in [
            json!({ "kind": "plugin" }),
            json!({ "kind": "release" }),
            json!({ "kind": "release", "asset": 3 }),
            json!({ "kind": "release", "asset": "  " }),
        ] {
            match store.download(&arguments) {
                ToolOutcome::Error(text) => assert!(!text.is_empty(), "{arguments}"),
                ToolOutcome::Text(text) => panic!("expected an error for {arguments}: {text}"),
                ToolOutcome::Blob { .. } => panic!("expected an error for {arguments}"),
            }
        }

        let _ = fs::remove_dir_all(&dir);
    }

    /// `kind` routes three ways: the plugin catalog, one release stream, and the
    /// host-managed core package catalog. `name` picks the release stream (svcd
    /// today), so `core` is free to mean the package catalog instead.
    #[test]
    fn resource_kind_routes_three_ways_and_name_picks_the_release_stream() {
        assert_eq!(resource_kind(&json!({"kind": "plugin"})), Ok("plugin"));
        assert_eq!(resource_kind(&json!({"kind": "release"})), Ok("release"));
        assert_eq!(resource_kind(&json!({"kind": "core"})), Ok("core"));
        assert!(resource_kind(&json!({"kind": "Core"})).is_err());
        assert!(resource_kind(&json!({})).is_err());

        assert_eq!(release_name(&json!({})), Ok("svcd"));
        assert_eq!(release_name(&json!({"name": "svcd"})), Ok("svcd"));
        assert!(release_name(&json!({"name": "meow"})).is_err());
        assert!(release_name(&json!({"name": 3})).is_err());
    }

    /// A catalog row marked `kind: core` is a host-managed package: it belongs
    /// to `search(kind="core")` and must never appear in the plugin list
    /// (ADR-0050 in plugin-manager).
    #[test]
    fn a_core_row_is_served_by_the_core_view_only() {
        let dir = std::env::temp_dir().join(format!(
            "store-core-catalog-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).unwrap();
        let store = store_with(&dir, job("done"));
        {
            let mut state = store.state.lock().unwrap();
            state.job = None;
            state.entries = vec![
                catalog::Entry {
                    kind: catalog::Kind::Plugin,
                    name: "demo".into(),
                    version: "1.0.0".into(),
                    platform: "x86_64-unknown-linux-gnu".into(),
                    size: "1 KiB".into(),
                    size_bytes: 1024,
                    url: "https://example.com/demo-1.0.0-x86_64-unknown-linux-gnu.spk".into(),
                    device: None,
                    meta: catalog::Meta::default(),
                },
                catalog::Entry {
                    kind: catalog::Kind::Core,
                    name: "mcp".into(),
                    version: "0.2.0".into(),
                    platform: "x86_64-unknown-linux-gnu".into(),
                    size: "2 KiB".into(),
                    size_bytes: 2048,
                    url: "https://example.com/mcp-0.2.0-x86_64-unknown-linux-gnu.spk".into(),
                    device: None,
                    meta: catalog::Meta::default(),
                },
            ];
        }

        let body = |outcome: ToolOutcome| -> Value {
            match outcome {
                ToolOutcome::Text(text) => serde_json::from_str(&text).expect("search is JSON"),
                _ => panic!("search must answer with JSON text"),
            }
        };

        let plugins = body(store.search(&json!({"kind": "plugin", "scope": "all"})));
        let names: Vec<&str> = plugins["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter_map(|row| row["name"].as_str())
            .collect();
        assert_eq!(
            names,
            vec!["demo"],
            "a core row must not reach the plugin view"
        );
        assert_eq!(plugins["kind"], "plugin");

        let cores = body(store.search(&json!({"kind": "core", "scope": "all"})));
        let names: Vec<&str> = cores["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter_map(|row| row["name"].as_str())
            .collect();
        assert_eq!(names, vec!["mcp"]);
        assert_eq!(cores["kind"], "core");
        assert_eq!(cores["items"][0]["variants"][0]["kind"], "core");

        // The bytes are fetched the same way; the host only needs the job.
        match store.download(&json!({
            "kind": "core",
            "name": "mcp",
            "version": "0.2.0",
            "platform": "x86_64-unknown-linux-gnu"
        })) {
            ToolOutcome::Text(_) | ToolOutcome::Blob { .. } => {}
            ToolOutcome::Error(error) => panic!("a core download must start: {error}"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_release_can_read_the_daemon_from_the_mirror() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let archive = b"svcd-zip-payload".to_vec();
        let sums = b"aa11  svcd-0.1.5-x86_64-pc-windows-msvc.zip\n".to_vec();
        let index = json!({
            "schema": 1,
            "svcd_sums_url": format!("http://{address}/SHA256SUMS"),
            "svcd": [{
                "version": "0.1.5",
                "target": "x86_64-pc-windows-msvc",
                "file": "svcd-0.1.5-x86_64-pc-windows-msvc.zip",
                "size": archive.len(),
                "url": format!("http://{address}/archive.zip")
            }]
        })
        .to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stop);
        let (server_archive, server_sums, server_index) =
            (archive.clone(), sums.clone(), index.clone());
        let server = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            while !server_stop.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                let mut request = [0u8; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let body = if path.ends_with("/index.json") {
                    server_index.clone().into_bytes()
                } else if path.ends_with("/SHA256SUMS") {
                    server_sums.clone()
                } else {
                    server_archive.clone()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "store-mirror-svcd-{}-{}",
            std::process::id(),
            address.port()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = Store {
            settings: settings::Settings {
                qiniu_base: format!("http://{address}"),
                ..settings::Settings::default()
            },
            ..store_with(&dir, job("done"))
        };

        match store.search(&json!({ "kind": "release" })) {
            ToolOutcome::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(value["kind"], "release");
                assert_eq!(value["tag"], "v0.1.5");
                assert_eq!(value["version"], "0.1.5");
                assert_eq!(value["sumsAsset"], "SHA256SUMS");
                assert_eq!(value["assets"].as_array().unwrap().len(), 2);
            }
            _ => panic!("the metadata call must answer with JSON text"),
        }

        match store
            .download(&json!({"kind": "release", "asset": "svcd-0.1.5-x86_64-pc-windows-msvc.zip"}))
        {
            ToolOutcome::Blob { path, name, .. } => {
                assert_eq!(name, "svcd-0.1.5-x86_64-pc-windows-msvc.zip");
                assert_eq!(fs::read(path).unwrap(), archive);
            }
            _ => panic!("download must answer with a blob"),
        }

        stop.store(true, Ordering::SeqCst);
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_release_revalidates_even_while_the_cache_is_fresh() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let version = Arc::new(AtomicUsize::new(5));
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let server_version = Arc::clone(&version);
        let server_requests = Arc::clone(&requests);
        let server_stop = Arc::clone(&stop);
        let server = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            while !server_stop.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                server_requests.fetch_add(1, Ordering::SeqCst);
                let patch = server_version.load(Ordering::SeqCst);
                let file = format!("svcd-0.1.{patch}-x86_64-pc-windows-msvc.zip");
                let index = json!({
                    "schema": 1,
                    "svcd": [{
                        "version": format!("0.1.{patch}"),
                        "target": "x86_64-pc-windows-msvc",
                        "file": file,
                        "size": 10,
                        "url": format!("http://{address}/{file}")
                    }]
                })
                .to_string();
                let body = index.into_bytes();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"v{patch}\"\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "store-core-refresh-{}-{}",
            std::process::id(),
            address.port()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = Store {
            settings: settings::Settings {
                qiniu_base: format!("http://{address}"),
                ..settings::Settings::default()
            },
            ..store_with(&dir, job("done"))
        };

        let first = match store.search(&json!({ "kind": "release" })) {
            ToolOutcome::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap();
                value["version"].as_str().unwrap().to_string()
            }
            _ => panic!("the metadata call must answer with JSON text"),
        };
        assert_eq!(first, "0.1.5");
        assert_eq!(requests.load(Ordering::SeqCst), 1);

        // The cache is still fresh (15 minutes), so an ordinary repeat answers
        // from disk...
        version.store(6, Ordering::SeqCst);
        let cached = match store.search(&json!({ "kind": "release" })) {
            ToolOutcome::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap();
                value["version"].as_str().unwrap().to_string()
            }
            _ => panic!("the metadata call must answer with JSON text"),
        };
        assert_eq!(cached, "0.1.5");
        assert_eq!(requests.load(Ordering::SeqCst), 1);

        // ...but a check that says `refresh` must see the release published a
        // moment ago: self-upgrade cannot wait out `release_cache_minutes`.
        let second = match store.search(&json!({ "kind": "release", "refresh": true })) {
            ToolOutcome::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap();
                value["version"].as_str().unwrap().to_string()
            }
            _ => panic!("the metadata call must answer with JSON text"),
        };
        assert_eq!(second, "0.1.6");
        assert_eq!(requests.load(Ordering::SeqCst), 2);

        stop.store(true, Ordering::SeqCst);
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_mirror_without_svcd_falls_back_to_github() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let index = json!({"schema": 1, "packages": [], "svcd": []}).to_string();
        let github = json!({
            "tag_name": "v0.2.0",
            "draft": false,
            "prerelease": false,
            "assets": [{
                "name": "svcd-0.2.0-x86_64-pc-windows-msvc.zip",
                "size": 10,
                "browser_download_url": format!("http://{address}/a.zip")
            }]
        })
        .to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stop);
        let (server_index, server_github) = (index.clone(), github.clone());
        let server = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            while !server_stop.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                let mut request = [0u8; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let body = if path.ends_with("/index.json") {
                    server_index.clone().into_bytes()
                } else {
                    server_github.clone().into_bytes()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "store-mirror-fallback-{}-{}",
            std::process::id(),
            address.port()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = Store {
            settings: settings::Settings {
                qiniu_base: format!("http://{address}"),
                ..settings::Settings::default()
            },
            api_base: format!("http://{address}"),
            ..store_with(&dir, job("done"))
        };

        match store.search(&json!({ "kind": "release" })) {
            ToolOutcome::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap();
                // The mirror had nothing, so the answer came from GitHub.
                assert_eq!(value["kind"], "release");
                assert_eq!(value["tag"], "v0.2.0");
                assert_eq!(
                    value["assets"][0]["name"],
                    "svcd-0.2.0-x86_64-pc-windows-msvc.zip"
                );
            }
            _ => panic!("the metadata call must answer with JSON text"),
        }

        stop.store(true, Ordering::SeqCst);
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_release_returns_exactly_one_blob_per_asset() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::thread;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let archive = b"zip-payload".to_vec();
        let sums = b"aa11  svcd-0.1.5-x86_64-pc-windows-msvc.zip\n".to_vec();
        let release_body = json!({
            "tag_name": "v0.1.5",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "SHA256SUMS",
                    "size": sums.len(),
                    "browser_download_url": format!("http://{address}/download/SHA256SUMS")
                },
                {
                    "name": "svcd-0.1.5-x86_64-pc-windows-msvc.zip",
                    "size": archive.len(),
                    "browser_download_url": format!("http://{address}/download/archive.zip")
                }
            ]
        })
        .to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stop);
        let server_archive = archive.clone();
        let server_sums = sums.clone();
        let server = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            while !server_stop.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let mut request = [0u8; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]);
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let (body, content_type) = if path.ends_with("/releases/latest") {
                    (release_body.clone().into_bytes(), "application/json")
                } else if path.ends_with("/SHA256SUMS") {
                    (server_sums.clone(), "text/plain")
                } else {
                    (server_archive.clone(), "application/octet-stream")
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });

        let dir = std::env::temp_dir().join(format!(
            "store-release-tool-{}-{}",
            std::process::id(),
            address.port()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = Store {
            api_base: format!("http://{address}"),
            // The bucket is the first hop; a closed port stands in for a mirror
            // that does not answer, which must fall through to GitHub.
            settings: settings::Settings {
                qiniu_base: "http://127.0.0.1:1".into(),
                ..settings::Settings::default()
            },
            ..store_with(&dir, job("done"))
        };

        match store.search(&json!({ "kind": "release" })) {
            ToolOutcome::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(value["kind"], "release");
                assert_eq!(value["tag"], "v0.1.5");
                assert_eq!(value["version"], "0.1.5");
                assert_eq!(value["sumsAsset"], "SHA256SUMS");
                assert_eq!(value["assets"].as_array().unwrap().len(), 2);
            }
            _ => panic!("the metadata call must answer with JSON text"),
        }

        match store.download(&json!({
            "kind": "release",
            "asset": "svcd-0.1.5-x86_64-pc-windows-msvc.zip"
        })) {
            ToolOutcome::Blob {
                path,
                name,
                mime_type,
            } => {
                assert_eq!(name, "svcd-0.1.5-x86_64-pc-windows-msvc.zip");
                assert_eq!(mime_type, "application/octet-stream");
                assert_eq!(fs::read(path).unwrap(), archive);
            }
            _ => panic!("a download must be exactly one blob"),
        }

        match store.download(&json!({ "kind": "release", "asset": "SHA256SUMS" })) {
            ToolOutcome::Blob { path, .. } => assert_eq!(fs::read(path).unwrap(), sums),
            _ => panic!("the checksum list must be exactly one blob"),
        }

        stop.store(true, Ordering::SeqCst);
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_mode_serves_search_detail_changelog_and_download_without_remote() {
        let root = std::env::temp_dir().join(format!(
            "store-local-flow-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let catalog = root.join("catalog");
        let data = root.join("data");
        fs::create_dir_all(catalog.join("packages")).unwrap();
        fs::create_dir_all(data.clone()).unwrap();
        let package_bytes = b"local-spk-bytes";
        fs::write(
            catalog.join("packages/demo-1.0.0-x86_64-pc-windows-msvc.spk"),
            package_bytes,
        )
        .unwrap();
        fs::write(
            catalog.join("index.json"),
            serde_json::json!({
                "schema": 1,
                "packages": [{
                    "plugin": "demo",
                    "version": "1.0.0",
                    "platform": "x86_64-pc-windows-msvc",
                    "size": package_bytes.len(),
                    "url": "packages/demo-1.0.0-x86_64-pc-windows-msvc.spk",
                    "id": "demo",
                    "name": "Demo",
                    "desc": "local fixture",
                    "kind": "plugin"
                }]
            })
            .to_string(),
        )
        .unwrap();
        fs::create_dir_all(catalog.join("details")).unwrap();
        fs::write(catalog.join("details/demo.md"), "# Demo local\n").unwrap();
        fs::create_dir_all(catalog.join("changelog")).unwrap();
        fs::write(
            catalog.join("changelog/demo.json"),
            r#"{"schema":1,"id":"demo","releases":[{"version":"1.0.0","notes":"local"}]}"#,
        )
        .unwrap();

        let mut settings = settings::Settings::default();
        settings.mode = settings::Mode::Local;
        settings.catalog_path = Some(catalog.to_string_lossy().to_string());
        // Any accidental remote access would immediately fail.
        settings.qiniu_base = "http://127.0.0.1:1".into();
        let store = store_with_settings(&data, job("ready"), settings);

        match store.search(&json!({
            "kind": "plugin",
            "platform": "x86_64-pc-windows-msvc"
        })) {
            ToolOutcome::Text(text) => {
                let body: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(body["total"], 1);
                assert_eq!(body["source"], "local");
                assert_eq!(body["items"][0]["name"], "demo");
                assert_eq!(
                    body["items"][0]["variants"][0]["url"],
                    "packages/demo-1.0.0-x86_64-pc-windows-msvc.spk"
                );
            }
            _ => panic!("local search failed"),
        }

        match store.detail(&json!({
            "name": "demo",
            "version": "1.0.0",
            "platform": "x86_64-pc-windows-msvc"
        })) {
            ToolOutcome::Text(text) => {
                let body: Value = serde_json::from_str(&text).unwrap();
                assert!(body["markdown"].as_str().unwrap().contains("Demo local"));
                assert_eq!(body["local"], true);
            }
            _ => panic!("local detail failed"),
        }

        match store.changelog(&json!({"kind": "plugin", "name": "demo"})) {
            ToolOutcome::Text(text) => {
                let body: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(body["releases"][0]["version"], "1.0.0");
                assert_eq!(body["local"], true);
            }
            _ => panic!("local changelog failed"),
        }

        // A release lookup is explicitly local too, not a silent remote call.
        assert!(matches!(
            store.search(&json!({"kind": "release"})),
            ToolOutcome::Error(_)
        ));

        let started = match store.start_download(&json!({
            "kind": "plugin",
            "name": "demo",
            "version": "1.0.0",
            "platform": "x86_64-pc-windows-msvc"
        })) {
            ToolOutcome::Text(text) => serde_json::from_str::<Value>(&text).unwrap(),
            _ => panic!("local download start failed"),
        };
        let job_id = started["job"]["id"].as_u64().unwrap();
        let finished = wait_for(&store, job_id, |job| job.phase == "ready" || job.done);
        assert_eq!(finished.phase, "ready", "{}", finished.message);
        let path = finished.path.expect("download path");
        assert_eq!(fs::read(&path).unwrap(), package_bytes);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn local_catalog_rejects_traversal_and_missing_files_with_explicit_errors() {
        let root = std::env::temp_dir().join(format!(
            "store-local-bad-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let catalog = root.join("catalog");
        let data = root.join("data");
        fs::create_dir_all(&catalog).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::write(
            catalog.join("index.json"),
            r#"{"schema":1,"packages":[{"plugin":"demo","version":"1.0.0","platform":"x86_64-pc-windows-msvc","url":"../escape.spk"}]}"#,
        )
        .unwrap();
        let mut settings = settings::Settings::default();
        settings.mode = settings::Mode::Local;
        settings.catalog_path = Some(catalog.to_string_lossy().to_string());
        let store = store_with_settings(&data, job("done"), settings);
        assert!(matches!(
            store.search(&json!({"kind": "plugin", "platform": "x86_64-pc-windows-msvc"})),
            ToolOutcome::Error(message) if message.contains("相对") || message.contains("..")
        ));

        // A missing catalog file is reported by refresh/search, not a panic.
        let mut missing = store.settings.clone();
        missing.catalog_path = Some(root.join("missing").to_string_lossy().to_string());
        let store2 = store_with_settings(&data, job("done"), missing);
        assert!(matches!(
            store2.search(&json!({"kind": "plugin"})),
            ToolOutcome::Error(message) if message.contains("catalog")
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn builtin_snapshot_has_rows() {
        let entries = catalog::parse_json(SNAPSHOT).expect("snapshot parses");
        assert!(entries.len() >= 3);
    }
}
