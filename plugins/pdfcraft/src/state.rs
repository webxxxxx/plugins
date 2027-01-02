//! 最近文档（`recent`）：后端 `state` 里的一段数据（规格 1.5）。
//!
//! 只存路径与时间，不存 PDF 内容：`{ "recent": [ {path, opened_at, root} ] }`。
//! 最多 20 条、按时间倒序；同 `path` + `root` 去重并置顶。
//!
//! 读取一律容错：`state.json` 不存在、不是对象、`recent` 不是数组都当空列表；
//! 条目缺字段或类型不对就跳过那一条，不让整张列表读不出来。

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// 最近文档最多留多少条（规格 1.5）。
pub const MAX_RECENT: usize = 20;

/// 一条最近文档。字段就是契约：只有路径、时间、根。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentEntry {
    pub path: String,
    pub opened_at: u64,
    pub root: String,
}

impl RecentEntry {
    pub fn new(path: impl Into<String>, opened_at: u64, root: impl Into<String>) -> Self {
        RecentEntry {
            path: path.into(),
            opened_at: opened_at.into(),
            root: root.into(),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "path": self.path,
            "opened_at": self.opened_at,
            "root": self.root,
        })
    }

    /// 缺字段或类型不对就返回 `None`：坏条目跳过，不让整张列表读不出来。
    pub fn from_value(value: &Value) -> Option<RecentEntry> {
        let object = value.as_object()?;
        let path = object.get("path")?.as_str()?.to_string();
        let root = object.get("root")?.as_str()?.to_string();
        let opened_at = object.get("opened_at")?.as_u64()?;
        Some(RecentEntry {
            path,
            opened_at,
            root,
        })
    }
}

/// 后端 state 文件的位置（与 `state` 能力写的是同一个文件）。
pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("state.json")
}

/// 从后端 state 里读出 recent：缺失 / 不是对象 / 不是数组都当空列表，坏条目跳过。
///
/// 读出来顺手归整：按 `opened_at` 倒序、同 `path` + `root` 只留最新的一条、最多
/// [`MAX_RECENT`] 条——所以手改过或坏掉的 `state.json` 也能重新变成一份正常的列表。
pub fn recent_from_state(state: &Value) -> Vec<RecentEntry> {
    let mut entries: Vec<RecentEntry> = state
        .get("recent")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(RecentEntry::from_value).collect())
        .unwrap_or_default();
    entries.sort_by(|left, right| right.opened_at.cmp(&left.opened_at));
    let mut seen: Vec<(String, String)> = Vec::with_capacity(entries.len());
    entries.retain(|entry| {
        let key = (entry.path.clone(), entry.root.clone());
        if seen.contains(&key) {
            return false;
        }
        seen.push(key);
        true
    });
    entries.truncate(MAX_RECENT);
    entries
}

/// 同 `path` + `root` 去重，新的置顶，最多 [`MAX_RECENT`] 条（最旧的被淘汰）。
pub fn upsert_recent(entries: Vec<RecentEntry>, entry: RecentEntry) -> Vec<RecentEntry> {
    let mut kept: Vec<RecentEntry> = entries
        .into_iter()
        .filter(|existing| !(existing.path == entry.path && existing.root == entry.root))
        .collect();
    kept.insert(0, entry);
    kept.truncate(MAX_RECENT);
    kept
}

/// 写回 state 的 patch 体：只碰 `recent`，别的键不动。
pub fn recent_patch(entries: &[RecentEntry]) -> Value {
    json!({
        "recent": entries.iter().map(RecentEntry::to_value).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_puts_the_newest_first_and_dedupes_on_path_and_root() {
        let a = RecentEntry::new("/r/a.pdf", 1, "/r");
        let b = RecentEntry::new("/r/b.pdf", 2, "/r");
        let again = RecentEntry::new("/r/a.pdf", 3, "/r");

        let list = upsert_recent(vec![b.clone(), a.clone()], again.clone());

        assert_eq!(list, vec![again, b]);
    }

    #[test]
    fn the_same_path_under_another_root_is_a_different_entry() {
        let read = RecentEntry::new("/x/a.pdf", 1, "/read");
        let write = RecentEntry::new("/x/a.pdf", 2, "/write");

        let list = upsert_recent(vec![read.clone()], write.clone());

        assert_eq!(list, vec![write, read]);
    }

    #[test]
    fn the_list_never_grows_past_the_cap() {
        let mut list = Vec::new();
        for index in 0..MAX_RECENT + 5 {
            list = upsert_recent(
                list,
                RecentEntry::new(format!("/r/{index}.pdf"), index as u64, "/r"),
            );
        }
        assert_eq!(list.len(), MAX_RECENT);
        assert_eq!(list[0].path, format!("/r/{}.pdf", MAX_RECENT + 4));
        assert!(list.iter().all(|entry| entry.path != "/r/0.pdf"));
    }

    #[test]
    fn malformed_entries_are_skipped_and_the_rest_survives() {
        let state = json!({
            "recent": [
                { "path": "/r/ok.pdf", "opened_at": 5, "root": "/r" },
                { "path": "/r/no-time.pdf" },
                "nonsense",
                { "path": "/r/wrong-type.pdf", "opened_at": "5", "root": "/r" },
            ]
        });

        let entries = recent_from_state(&state);

        assert_eq!(entries, vec![RecentEntry::new("/r/ok.pdf", 5, "/r")]);
    }

    #[test]
    fn reading_sorts_dedupes_and_truncates() {
        let state = json!({
            "recent": [
                { "path": "/r/old.pdf", "opened_at": 1, "root": "/r" },
                { "path": "/r/new.pdf", "opened_at": 9, "root": "/r" },
                { "path": "/r/old.pdf", "opened_at": 4, "root": "/r" },
            ]
        });

        let entries = recent_from_state(&state);

        assert_eq!(entries.len(), 2, "同 path+root 只留最新的一条");
        assert_eq!(entries[0], RecentEntry::new("/r/new.pdf", 9, "/r"));
        assert_eq!(entries[1], RecentEntry::new("/r/old.pdf", 4, "/r"));
    }

    #[test]
    fn missing_or_odd_state_reads_as_an_empty_list() {
        assert!(recent_from_state(&Value::Null).is_empty());
        assert!(recent_from_state(&json!("a string")).is_empty());
        assert!(recent_from_state(&json!({})).is_empty());
        assert!(recent_from_state(&json!({ "recent": "not an array" })).is_empty());
    }

    #[test]
    fn the_patch_only_carries_the_three_fields() {
        let patch = recent_patch(&[RecentEntry::new("/r/a.pdf", 7, "/r")]);
        assert_eq!(
            patch,
            json!({ "recent": [{ "path": "/r/a.pdf", "opened_at": 7, "root": "/r" }] })
        );
    }

    #[test]
    fn twenty_is_the_cap_the_spec_pins() {
        assert_eq!(MAX_RECENT, 20);
    }
}
