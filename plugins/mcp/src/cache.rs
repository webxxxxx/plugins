//! Bounded tool-list cache keyed by server name.
//!
//! The config gives the TTL; the key also carries the server fingerprint so a
//! rotated credential never reuses the old server's list. The capacity bound is
//! a straight least-recently-fetched eviction: the server map is small, and a
//! fixed cap keeps a long-running process from growing without one.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

pub const DEFAULT_CAPACITY: usize = 32;

#[derive(Debug)]
struct Entry {
    fingerprint: u64,
    tools: Value,
    fetched: Instant,
}

#[derive(Debug)]
pub struct ToolsCache {
    entries: HashMap<String, Entry>,
    capacity: usize,
}

impl Default for ToolsCache {
    fn default() -> Self {
        ToolsCache::new(DEFAULT_CAPACITY)
    }
}

impl ToolsCache {
    pub fn new(capacity: usize) -> Self {
        ToolsCache {
            entries: HashMap::new(),
            capacity: capacity.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// A cached list, or None when it is missing, stale, config-expired, or
    /// belongs to an older credential fingerprint.
    pub fn lookup(
        &self,
        server: &str,
        fingerprint: u64,
        ttl: Duration,
        now: Instant,
    ) -> Option<&Value> {
        let entry = self.entries.get(server)?;
        if entry.fingerprint != fingerprint || ttl.is_zero() {
            return None;
        }
        if now.duration_since(entry.fetched) < ttl {
            Some(&entry.tools)
        } else {
            None
        }
    }

    pub fn store(&mut self, server: &str, fingerprint: u64, tools: Value, now: Instant) {
        if !self.entries.contains_key(server) && self.entries.len() >= self.capacity {
            self.evict_oldest();
        }
        self.entries.insert(
            server.to_string(),
            Entry {
                fingerprint,
                tools,
                fetched: now,
            },
        );
    }

    /// Drop entries whose server no longer exists in the config.
    pub fn retain_servers(&mut self, keep: impl Fn(&str) -> bool) {
        self.entries.retain(|server, _| keep(server));
    }

    fn evict_oldest(&mut self) {
        if let Some(oldest) = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.fetched)
            .map(|(server, _)| server.clone())
        {
            self.entries.remove(&oldest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tools(name: &str) -> Value {
        json!({"tools": [{"name": name}]})
    }

    #[test]
    fn a_fresh_entry_hits_and_an_expired_one_does_not() {
        let now = Instant::now();
        let mut cache = ToolsCache::new(2);
        cache.store("gh", 1, tools("search"), now);
        assert!(cache
            .lookup("gh", 1, Duration::from_secs(10), now)
            .is_some());
        let later = now + Duration::from_secs(11);
        assert!(cache
            .lookup("gh", 1, Duration::from_secs(10), later)
            .is_none());
    }

    #[test]
    fn a_zero_ttl_disables_the_cache() {
        let now = Instant::now();
        let mut cache = ToolsCache::new(2);
        cache.store("gh", 1, tools("search"), now);
        assert!(cache.lookup("gh", 1, Duration::ZERO, now).is_none());
    }

    #[test]
    fn a_new_credential_fingerprint_misses_the_old_list() {
        let now = Instant::now();
        let mut cache = ToolsCache::new(2);
        cache.store("gh", 1, tools("search"), now);
        assert!(cache
            .lookup("gh", 2, Duration::from_secs(10), now)
            .is_none());
    }

    #[test]
    fn the_cache_is_bounded_and_evicts_the_oldest_entry() {
        let now = Instant::now();
        let mut cache = ToolsCache::new(2);
        cache.store("a", 1, tools("a"), now);
        cache.store("b", 1, tools("b"), now + Duration::from_secs(1));
        cache.store("c", 1, tools("c"), now + Duration::from_secs(2));
        assert_eq!(cache.len(), 2);
        assert!(cache.lookup("a", 1, Duration::from_secs(60), now).is_none());
        assert!(cache.lookup("b", 1, Duration::from_secs(60), now).is_some());
        assert!(cache.lookup("c", 1, Duration::from_secs(60), now).is_some());
    }

    #[test]
    fn entries_for_removed_servers_are_pruned() {
        let now = Instant::now();
        let mut cache = ToolsCache::new(4);
        cache.store("a", 1, tools("a"), now);
        cache.store("b", 1, tools("b"), now);
        cache.retain_servers(|server| server == "b");
        assert_eq!(cache.len(), 1);
        assert!(cache.lookup("a", 1, Duration::from_secs(60), now).is_none());
    }
}
