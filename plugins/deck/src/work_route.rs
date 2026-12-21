//! 本机工作区在办表：按 workspace + session 记录 deck_issue_report 上报，
//! 存放在 Deck 插件 data/work-route.json，桌面版与 Web 版共享。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::workspace::Workspace;

const WORK_ROUTE_FILE: &str = "work-route.json";
const ACTIVE_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;
const RETENTION_WINDOW_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const MAX_ENTRIES: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RouteEntry {
    workspace: String,
    session_id: String,
    ticket_key: String,
    title: String,
    state: String,
    action: String,
    action_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RouteStore {
    #[serde(default)]
    entries: Vec<RouteEntry>,
}

fn store_path(data_dir: Option<&Path>) -> Result<PathBuf, String> {
    data_dir
        .map(|dir| dir.join(WORK_ROUTE_FILE))
        .ok_or_else(|| "插件 data 目录不可用，无法保存在办表".to_string())
}

fn load(data_dir: Option<&Path>) -> Result<RouteStore, String> {
    let path = store_path(data_dir)?;
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| format!("解析在办表失败：{error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(RouteStore::default()),
        Err(error) => Err(format!("读取在办表失败：{error}")),
    }
}

fn save(data_dir: Option<&Path>, store: &RouteStore) -> Result<(), String> {
    let path = store_path(data_dir)?;
    let dir = path
        .parent()
        .ok_or_else(|| "在办表目录不存在".to_string())?;
    fs::create_dir_all(dir).map_err(|error| format!("创建插件 data 目录失败：{error}"))?;
    let workspace = Workspace::open(&dir.to_string_lossy())?;
    let text = serde_json::to_string_pretty(store)
        .map_err(|error| format!("序列化在办表失败：{error}"))?;
    workspace.write_atomic(Path::new(WORK_ROUTE_FILE), &text)
}

pub fn record(
    data_dir: Option<&Path>,
    workspace: &str,
    session_id: &str,
    ticket_key: &str,
    title: &str,
    state: &str,
    action: &str,
    now_ms: u64,
) -> Result<(), String> {
    let mut store = load(data_dir)?;
    store.entries.retain(|entry| {
        !(entry.workspace == workspace
            && entry.session_id == session_id
            && entry.ticket_key == ticket_key)
    });
    store.entries.push(RouteEntry {
        workspace: workspace.to_string(),
        session_id: session_id.to_string(),
        ticket_key: ticket_key.to_string(),
        title: title.to_string(),
        state: state.to_string(),
        action: action.to_string(),
        action_at: now_ms,
    });
    if store.entries.len() > MAX_ENTRIES {
        let drop_count = store.entries.len() - MAX_ENTRIES;
        store.entries.drain(..drop_count);
    }
    save(data_dir, &store)
}

pub fn report(
    data_dir: Option<&Path>,
    workspace: &str,
    session_id: &str,
    ticket_key: &str,
    title: &str,
    state: &str,
    now_ms: u64,
) -> Result<(), String> {
    record(
        data_dir,
        workspace,
        session_id,
        ticket_key,
        title,
        state,
        "report",
        now_ms,
    )
}

pub fn release(
    data_dir: Option<&Path>,
    workspace: &str,
    session_id: &str,
    ticket_key: &str,
) -> Result<(), String> {
    let mut store = load(data_dir)?;
    let before = store.entries.len();
    store.entries.retain(|entry| {
        !(entry.workspace == workspace
            && entry.session_id == session_id
            && entry.ticket_key == ticket_key)
    });
    if store.entries.len() != before {
        save(data_dir, &store)?;
    }
    Ok(())
}

pub fn revision(data_dir: Option<&Path>) -> Result<String, String> {
    let path = store_path(data_dir)?;
    match fs::metadata(&path) {
        Ok(metadata) => {
            let mtime = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0);
            Ok(format!("{}:{}:{}", metadata.len(), mtime, path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok("none".to_string()),
        Err(error) => Err(format!("读取在办表元数据失败：{error}")),
    }
}

pub fn read(
    data_dir: Option<&Path>,
    workspace: &str,
    current_session: &str,
    include_stale: bool,
    limit: usize,
    now_ms: u64,
) -> Result<Value, String> {
    let store = load(data_dir)?;
    let active_entries: Vec<&RouteEntry> = store
        .entries
        .iter()
        .filter(|entry| entry.workspace == workspace)
        .filter(|entry| {
            let age = now_ms.saturating_sub(entry.action_at);
            age <= RETENTION_WINDOW_MS && (include_stale || age <= ACTIVE_WINDOW_MS)
        })
        .collect();
    let total = active_entries.len();
    let sliced: Vec<&RouteEntry> = active_entries.into_iter().take(limit).collect();
    let mut groups: Vec<Value> = Vec::new();
    let mut seen_sessions: Vec<String> = Vec::new();
    for entry in &sliced {
        if seen_sessions.contains(&entry.session_id) {
            continue;
        }
        seen_sessions.push(entry.session_id.clone());
        let items: Vec<Value> = sliced
            .iter()
            .filter(|item| item.session_id == entry.session_id)
            .map(|item| {
                let age = now_ms.saturating_sub(item.action_at);
                json!({
                    "ticketKey": item.ticket_key,
                    "title": item.title,
                    "state": item.state,
                    "action": item.action,
                    "actionAt": item.action_at,
                    "active": age <= ACTIVE_WINDOW_MS,
                    "currentSession": item.session_id == current_session,
                    "source": "local-archive"
                })
            })
            .collect();
        groups.push(json!({
            "sessionLabel": entry.session_id,
            "currentSession": entry.session_id == current_session,
            "items": items
        }));
    }
    groups.sort_by(|left, right| {
        let left_current = left["currentSession"].as_bool().unwrap_or(false);
        let right_current = right["currentSession"].as_bool().unwrap_or(false);
        right_current.cmp(&left_current).then_with(|| {
            left["sessionLabel"]
                .as_str()
                .cmp(&right["sessionLabel"].as_str())
        })
    });
    let omitted = total.saturating_sub(sliced.len());
    Ok(json!({
        "at": now_ms,
        "total": total,
        "returned": sliced.len(),
        "omitted": omitted,
        "includeStale": include_stale,
        "limit": limit,
        "groups": groups,
        "source": "local-archive",
        "limits": {
            "retentionDays": RETENTION_WINDOW_MS / (24 * 60 * 60 * 1000),
            "activeHours": ACTIVE_WINDOW_MS / (60 * 60 * 1000)
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "deck-work-route-{name}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reports_lists_and_releases_per_session() {
        let dir = TempDir::new("route");
        let now = 1_000_000_000;
        report(Some(&dir.0), "D:/w", "s1", "12", "地图票", "open", now).expect("report");
        report(Some(&dir.0), "D:/w", "s2", "13", "另一张", "open", now).expect("report");
        let readout = read(Some(&dir.0), "D:/w", "s1", false, 100, now + 1000).expect("read");
        assert_eq!(readout["total"], 2);
        let groups = readout["groups"].as_array().expect("groups");
        assert_eq!(groups[0]["currentSession"], true);
        assert_eq!(groups[0]["items"][0]["ticketKey"], "12");
        let other = read(Some(&dir.0), "D:/other", "s1", false, 100, now + 1000).expect("read");
        assert_eq!(other["total"], 0);
        let stale = read(
            Some(&dir.0),
            "D:/w",
            "s1",
            false,
            100,
            now + 48 * 3600 * 1000,
        )
        .expect("stale");
        assert_eq!(stale["total"], 0);
        release(Some(&dir.0), "D:/w", "s1", "12").expect("release");
        let after = read(Some(&dir.0), "D:/w", "s1", true, 100, now + 1000).expect("after");
        assert_eq!(after["total"], 1);
    }
}
