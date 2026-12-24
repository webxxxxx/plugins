//! 远端 Issues 列表页与单票详情的工作区文件缓存。
//!
//! 生产路径下页与详情都以 `.deck-cache/hosted-issues/` 下的独立 JSON 文件为准，
//! 不驻留内存；没有工作区的实例（测试/无持久化场景）仍使用内存缓存。只有手动刷新
//! （`refresh: true`）或写操作使缓存失效后才重新请求平台。缓存按仓库与查询
//! 条件（状态/标签/页码）区分，并限制磁盘条目数，避免长期运行无限增长。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use svcd_plugin::log_warn;

use super::api::{Provider, RemoteIssuePage};
use crate::domain::IssueDetail;
use crate::workspace::Workspace;

const MAX_CACHED_PAGES: usize = 128;
// 缓存内容结构变更（如 RemoteIssue 新增 native_blocked_by）时递增，旧目录不再命中。
const CACHE_DISK_VERSION: u8 = 2;
const CACHE_DIR_NAME: &str = ".deck-cache";
const CACHE_SUBDIR: &str = "hosted-issues";

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct CacheKey {
    provider: Provider,
    api_base: String,
    repo: String,
    state: String,
    label: Option<String>,
    page: usize,
    per_page: usize,
}

struct CacheEntry {
    page: RemoteIssuePage,
    used: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct DetailKey {
    provider: Provider,
    api_base: String,
    repo: String,
    key: String,
}

struct DetailEntry {
    detail: IssueDetail,
    used: u64,
}

#[derive(Serialize, Deserialize)]
struct DiskPageEntry {
    version: u8,
    key: CacheKey,
    value: RemoteIssuePage,
}

#[derive(Serialize, Deserialize)]
struct DiskDetailEntry {
    version: u8,
    key: DetailKey,
    value: IssueDetail,
}

pub struct IssueCache {
    limit: usize,
    entries: Mutex<HashMap<CacheKey, CacheEntry>>,
    details: Mutex<HashMap<DetailKey, DetailEntry>>,
    tick: AtomicU64,
    workspace: Option<Workspace>,
}

impl IssueCache {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: Mutex::new(HashMap::new()),
            details: Mutex::new(HashMap::new()),
            tick: AtomicU64::new(0),
            workspace: None,
        }
    }

    fn persistent(limit: usize, workspace: Workspace) -> Self {
        Self {
            workspace: Some(workspace),
            ..Self::new(limit)
        }
    }

    fn key(
        provider: Provider,
        api_base: &str,
        repo: &str,
        state: &'static str,
        label: Option<&str>,
        page: usize,
        per_page: usize,
    ) -> CacheKey {
        CacheKey {
            provider,
            api_base: api_base.to_string(),
            repo: repo.to_string(),
            state: state.to_string(),
            label: label.map(str::to_string),
            page,
            per_page,
        }
    }

    fn workspace_cache_dir(&self) -> Option<PathBuf> {
        self.workspace.as_ref().map(|workspace| {
            workspace
                .root()
                .join(CACHE_DIR_NAME)
                .join(CACHE_SUBDIR)
                .join(format!("v{CACHE_DISK_VERSION}"))
        })
    }

    fn repo_dir(&self, provider: Provider, api_base: &str, repo: &str) -> Option<PathBuf> {
        let key = format!("{api_base}\0{repo}");
        Some(
            self.workspace_cache_dir()?
                .join(provider.id())
                .join(stable_hash(&key)),
        )
    }

    fn page_path(&self, key: &CacheKey) -> Option<PathBuf> {
        let encoded = serde_json::to_string(key).ok()?;
        Some(
            self.repo_dir(key.provider, &key.api_base, &key.repo)?
                .join("pages")
                .join(format!("{}.json", stable_hash(&encoded))),
        )
    }

    fn detail_path(&self, key: &DetailKey) -> Option<PathBuf> {
        let encoded = serde_json::to_string(key).ok()?;
        Some(
            self.repo_dir(key.provider, &key.api_base, &key.repo)?
                .join("details")
                .join(format!("{}.json", stable_hash(&encoded))),
        )
    }

    fn ensure_gitignore(&self) {
        let Some(workspace) = &self.workspace else {
            return;
        };
        let ignore = workspace
            .root()
            .join(CACHE_DIR_NAME)
            .join(".gitignore");
        if ignore.exists() {
            return;
        }
        if let Err(error) = workspace.write_atomic(&ignore, "*\n") {
            log_warn!("写入远端 issue 缓存忽略规则失败：{error}");
        }
    }

    fn insert_page_memory(&self, key: CacheKey, page: RemoteIssuePage) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        let tick = self.tick.fetch_add(1, Ordering::Relaxed);
        if let Some(entry) = entries.get_mut(&key) {
            entry.page = page;
            entry.used = tick;
            return;
        }
        while entries.len() >= self.limit {
            let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            entries.remove(&oldest);
        }
        entries.insert(key, CacheEntry { page, used: tick });
    }

    fn insert_detail_memory(&self, key: DetailKey, detail: IssueDetail) {
        let Ok(mut details) = self.details.lock() else {
            return;
        };
        let tick = self.tick.fetch_add(1, Ordering::Relaxed);
        if let Some(entry) = details.get_mut(&key) {
            entry.detail = detail;
            entry.used = tick;
            return;
        }
        while details.len() >= self.limit {
            let Some(oldest) = details
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            details.remove(&oldest);
        }
        details.insert(key, DetailEntry { detail, used: tick });
    }

    fn read_page_disk(&self, key: &CacheKey) -> Option<RemoteIssuePage> {
        let path = self.page_path(key)?;
        let text = fs::read_to_string(path).ok()?;
        let entry: DiskPageEntry = serde_json::from_str(&text).ok()?;
        if entry.version != CACHE_DISK_VERSION || entry.key != *key {
            return None;
        }
        Some(entry.value)
    }

    fn read_detail_disk(&self, key: &DetailKey) -> Option<IssueDetail> {
        let path = self.detail_path(key)?;
        let text = fs::read_to_string(path).ok()?;
        let entry: DiskDetailEntry = serde_json::from_str(&text).ok()?;
        if entry.version != CACHE_DISK_VERSION || entry.key != *key {
            return None;
        }
        Some(entry.value)
    }

    fn write_page_disk(&self, key: &CacheKey, value: &RemoteIssuePage) {
        let (Some(path), Some(workspace)) = (self.page_path(key), self.workspace.as_ref()) else {
            return;
        };
        self.ensure_gitignore();
        let entry = DiskPageEntry {
            version: CACHE_DISK_VERSION,
            key: key.clone(),
            value: value.clone(),
        };
        let Ok(text) = serde_json::to_string(&entry) else {
            return;
        };
        if let Err(error) = workspace.write_atomic(&path, &text) {
            log_warn!("写入远端 issue 页缓存失败：{error}");
            return;
        }
        if let Some(parent) = path.parent() {
            prune_dir(parent, self.limit);
        }
    }

    fn write_detail_disk(&self, key: &DetailKey, value: &IssueDetail) {
        let (Some(path), Some(workspace)) = (self.detail_path(key), self.workspace.as_ref()) else {
            return;
        };
        self.ensure_gitignore();
        let entry = DiskDetailEntry {
            version: CACHE_DISK_VERSION,
            key: key.clone(),
            value: value.clone(),
        };
        let Ok(text) = serde_json::to_string(&entry) else {
            return;
        };
        if let Err(error) = workspace.write_atomic(&path, &text) {
            log_warn!("写入远端 issue 详情缓存失败：{error}");
            return;
        }
        if let Some(parent) = path.parent() {
            prune_dir(parent, self.limit);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn get(
        &self,
        provider: Provider,
        api_base: &str,
        repo: &str,
        state: &'static str,
        label: Option<&str>,
        page: usize,
        per_page: usize,
    ) -> Option<RemoteIssuePage> {
        if self.limit == 0 {
            return None;
        }
        let key = Self::key(provider, api_base, repo, state, label, page, per_page);
        if self.workspace.is_some() {
            return self.read_page_disk(&key);
        }
        if let Ok(mut entries) = self.entries.lock() {
            let tick = self.tick.fetch_add(1, Ordering::Relaxed);
            if let Some(entry) = entries.get_mut(&key) {
                entry.used = tick;
                return Some(entry.page.clone());
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub fn put(
        &self,
        provider: Provider,
        api_base: &str,
        repo: &str,
        state: &'static str,
        label: Option<&str>,
        page: usize,
        per_page: usize,
        value: RemoteIssuePage,
    ) {
        if self.limit == 0 {
            return;
        }
        let key = Self::key(provider, api_base, repo, state, label, page, per_page);
        if self.workspace.is_some() {
            self.write_page_disk(&key, &value);
            return;
        }
        self.insert_page_memory(key, value);
    }

    pub fn get_detail(
        &self,
        provider: Provider,
        api_base: &str,
        repo: &str,
        key: &str,
    ) -> Option<IssueDetail> {
        if self.limit == 0 {
            return None;
        }
        let key = DetailKey {
            provider,
            api_base: api_base.to_string(),
            repo: repo.to_string(),
            key: key.to_string(),
        };
        if self.workspace.is_some() {
            return self.read_detail_disk(&key);
        }
        if let Ok(mut details) = self.details.lock() {
            let tick = self.tick.fetch_add(1, Ordering::Relaxed);
            if let Some(entry) = details.get_mut(&key) {
                entry.used = tick;
                return Some(entry.detail.clone());
            }
        }
        None
    }

    pub fn put_detail(
        &self,
        provider: Provider,
        api_base: &str,
        repo: &str,
        key: &str,
        detail: IssueDetail,
    ) {
        if self.limit == 0 {
            return;
        }
        let key = DetailKey {
            provider,
            api_base: api_base.to_string(),
            repo: repo.to_string(),
            key: key.to_string(),
        };
        if self.workspace.is_some() {
            self.write_detail_disk(&key, &detail);
            return;
        }
        self.insert_detail_memory(key, detail);
    }

    pub fn invalidate_repo(&self, provider: Provider, api_base: &str, repo: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.retain(|key, _| {
                key.provider != provider || key.api_base != api_base || key.repo != repo
            });
        }
        if let Ok(mut details) = self.details.lock() {
            details.retain(|key, _| {
                key.provider != provider || key.api_base != api_base || key.repo != repo
            });
        }
        if let Some(dir) = self.repo_dir(provider, api_base, repo) {
            if let Err(error) = fs::remove_dir_all(&dir) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    log_warn!("清理远端 issue 磁盘缓存失败：{error}");
                }
            }
        }
    }
}

static WORKSPACE_CACHES: OnceLock<Mutex<HashMap<PathBuf, Arc<IssueCache>>>> = OnceLock::new();

/// 每个工作区一份共享缓存；页与详情都会写入 `<工作区>/.deck-cache/hosted-issues/`。
pub(crate) fn cache_for_workspace(workspace: &Workspace) -> Arc<IssueCache> {
    let caches = WORKSPACE_CACHES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut caches = caches.lock().expect("workspace cache lock poisoned");
    caches
        .entry(workspace.root().to_path_buf())
        .or_insert_with(|| {
            Arc::new(IssueCache::persistent(MAX_CACHED_PAGES, workspace.clone()))
        })
        .clone()
}

fn stable_hash(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn prune_dir(dir: &Path, limit: usize) {
    if limit == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    if files.len() <= limit {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove = files.len() - limit;
    for (_, path) in files.into_iter().take(remove) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{IssueDetail, IssueSummary, OpenInfo};
    use crate::hosted_issues::api::RemoteIssue;

    fn page(title: &str) -> RemoteIssuePage {
        RemoteIssuePage {
            issues: vec![RemoteIssue {
                key: "1".into(),
                title: title.into(),
                body: String::new(),
                labels: Vec::new(),
                assignees: Vec::new(),
                is_open: true,
                url: String::new(),
                updated_at: None,
                comments_count: 0,
                native_parent: None,
                native_blocked_by: None,
            }],
            has_more: false,
        }
    }

    fn detail() -> IssueDetail {
        IssueDetail {
            summary: IssueSummary {
                id: "#1".into(),
                path: "#1".into(),
                effort: "alpha".into(),
                number: Some(1),
                slug: "1".into(),
                title: "标题".into(),
                status: Some("open".into()),
                progress: None,
                is_open: true,
                issue_type: Some("task".into()),
                labels: Vec::new(),
                assignees: Vec::new(),
                blocked_by: Vec::new(),
                blocked_by_ids: Vec::new(),
                part_of: None,
                comments_count: 0,
                created_at: None,
                updated_at: None,
                open: OpenInfo {
                    kind: "url".into(),
                    path: None,
                    url: Some("https://example.test/1".into()),
                },
            },
            body: "正文".into(),
            frontmatter: Default::default(),
            comments: Vec::new(),
        }
    }

    fn temp_workspace(name: &str) -> (PathBuf, Workspace) {
        let root = std::env::temp_dir().join(format!(
            "deck-cache-test-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&root).expect("create temp workspace");
        let workspace =
            Workspace::open(root.to_str().expect("temp workspace path")).expect("workspace");
        (root, workspace)
    }

    #[test]
    fn caches_pages_and_evicts_oldest() {
        let cache = IssueCache::new(2);
        cache.put(
            Provider::GitHub,
            "https://api",
            "o/r",
            "all",
            None,
            1,
            50,
            page("一"),
        );
        cache.put(
            Provider::GitHub,
            "https://api",
            "o/r",
            "all",
            None,
            2,
            50,
            page("二"),
        );
        assert_eq!(
            cache
                .get(Provider::GitHub, "https://api", "o/r", "all", None, 1, 50)
                .expect("cached")
                .issues[0]
                .title,
            "一"
        );
        cache.put(
            Provider::GitHub,
            "https://api",
            "o/r",
            "all",
            None,
            3,
            50,
            page("三"),
        );
        assert!(cache
            .get(Provider::GitHub, "https://api", "o/r", "all", None, 2, 50)
            .is_none());
        assert!(cache
            .get(Provider::GitHub, "https://api", "o/r", "all", None, 1, 50)
            .is_some());
        assert!(cache
            .get(Provider::GitHub, "https://api", "o/r", "all", None, 3, 50)
            .is_some());
    }

    #[test]
    fn invalidates_only_matching_repo() {
        let cache = IssueCache::new(8);
        cache.put(
            Provider::GitHub,
            "https://api",
            "o/r",
            "all",
            None,
            1,
            50,
            page("一"),
        );
        cache.put(
            Provider::GitHub,
            "https://api",
            "o/other",
            "all",
            None,
            1,
            50,
            page("二"),
        );
        cache.invalidate_repo(Provider::GitHub, "https://api", "o/r");
        assert!(cache
            .get(Provider::GitHub, "https://api", "o/r", "all", None, 1, 50)
            .is_none());
        assert!(cache
            .get(
                Provider::GitHub,
                "https://api",
                "o/other",
                "all",
                None,
                1,
                50
            )
            .is_some());
    }

    #[test]
    fn persists_pages_and_details_in_workspace_hidden_cache() {
        let (root, workspace) = temp_workspace("persist");
        {
            let cache = IssueCache::persistent(4, workspace.clone());
            cache.put(
                Provider::GitHub,
                "https://api",
                "o/r",
                "all",
                None,
                1,
                50,
                page("持久化"),
            );
            cache.put_detail(
                Provider::GitHub,
                "https://api",
                "o/r",
                "#1",
                detail(),
            );
            assert!(cache.entries.lock().expect("entries").is_empty());
            assert!(cache.details.lock().expect("details").is_empty());
        }
        assert!(root.join(".deck-cache/.gitignore").is_file());
        assert!(root.join(".deck-cache/hosted-issues").is_dir());
        let cache = IssueCache::persistent(4, workspace.clone());
        assert_eq!(
            cache
                .get(Provider::GitHub, "https://api", "o/r", "all", None, 1, 50)
                .expect("disk page")
                .issues[0]
                .title,
            "持久化"
        );
        assert_eq!(
            cache
                .get_detail(Provider::GitHub, "https://api", "o/r", "#1")
                .expect("disk detail")
                .body,
            "正文"
        );
        cache.invalidate_repo(Provider::GitHub, "https://api", "o/r");
        let cache = IssueCache::persistent(4, workspace);
        assert!(cache
            .get(Provider::GitHub, "https://api", "o/r", "all", None, 1, 50)
            .is_none());
        assert!(cache
            .get_detail(Provider::GitHub, "https://api", "o/r", "#1")
            .is_none());
        let _ = fs::remove_dir_all(root);
    }
}
