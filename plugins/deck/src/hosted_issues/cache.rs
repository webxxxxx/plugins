//! 远端 Issues 列表页的内存缓存。
//!
//! 面板切换对话/重新打开时直接复用已拉取的 50 条页数据；只有手动刷新
//! （`refresh: true`）或写操作使缓存失效后才重新请求平台。缓存按仓库与查询
//! 条件（状态/标签/页码）区分，并限制页数上限，避免长期运行无限增长。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::api::{Provider, RemoteIssuePage};
use crate::domain::IssueDetail;

const MAX_CACHED_PAGES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    provider: Provider,
    api_base: String,
    repo: String,
    state: &'static str,
    label: Option<String>,
    page: usize,
    per_page: usize,
}

struct CacheEntry {
    page: RemoteIssuePage,
    used: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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

pub struct IssueCache {
    limit: usize,
    entries: Mutex<HashMap<CacheKey, CacheEntry>>,
    details: Mutex<HashMap<DetailKey, DetailEntry>>,
    tick: AtomicU64,
}

impl IssueCache {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: Mutex::new(HashMap::new()),
            details: Mutex::new(HashMap::new()),
            tick: AtomicU64::new(0),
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
            state,
            label: label.map(str::to_string),
            page,
            per_page,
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
        let key = Self::key(provider, api_base, repo, state, label, page, per_page);
        let mut entries = self.entries.lock().ok()?;
        let tick = self.tick.fetch_add(1, Ordering::Relaxed);
        let entry = entries.get_mut(&key)?;
        entry.used = tick;
        Some(entry.page.clone())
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
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        let tick = self.tick.fetch_add(1, Ordering::Relaxed);
        if let Some(entry) = entries.get_mut(&key) {
            entry.page = value;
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
        entries.insert(
            key,
            CacheEntry {
                page: value,
                used: tick,
            },
        );
    }

    pub fn get_detail(
        &self,
        provider: Provider,
        api_base: &str,
        repo: &str,
        key: &str,
    ) -> Option<IssueDetail> {
        let key = DetailKey {
            provider,
            api_base: api_base.to_string(),
            repo: repo.to_string(),
            key: key.to_string(),
        };
        let mut details = self.details.lock().ok()?;
        let tick = self.tick.fetch_add(1, Ordering::Relaxed);
        let entry = details.get_mut(&key)?;
        entry.used = tick;
        Some(entry.detail.clone())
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
    }
}

static GLOBAL_CACHE: OnceLock<Arc<IssueCache>> = OnceLock::new();

/// 插件进程内的共享缓存；各次能力调用各自创建后端，但复用同一份页缓存。
pub(crate) fn global_cache() -> Arc<IssueCache> {
    GLOBAL_CACHE
        .get_or_init(|| Arc::new(IssueCache::new(MAX_CACHED_PAGES)))
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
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
            }],
            has_more: false,
        }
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
}
