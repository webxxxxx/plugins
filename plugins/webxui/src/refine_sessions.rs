//! AI refine 会话历史（无自有 server）。
//!
//! 会话落在插件数据目录：`refine-sessions/<id>.json`。这里只负责
//! 校验、原子写、列表/读取/删除和保留期清理；调用方通过 plugin capability
//! 把聊天消息与自动运行记录交进来，不新增 HTTP 服务。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::components::Paths;

pub const FORMAT: &str = "webxui-refine-session/1";
pub const RETENTION_DAYS: u64 = 30;
const MAX_SESSION_BYTES: usize = 2 * 1024 * 1024;
const MAX_ID_CHARS: usize = 96;
const MAX_MESSAGES: usize = 500;
const MAX_RUNS: usize = 100;

pub fn sessions_dir(paths: &Paths) -> PathBuf {
    paths.data.join("refine-sessions")
}

fn session_path(paths: &Paths, id: &str) -> Result<PathBuf, String> {
    validate_id(id)?;
    Ok(sessions_dir(paths).join(format!("{id}.json")))
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
        return Err(format!("会话 id 长度必须是 1..={MAX_ID_CHARS}"));
    }
    if !id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
    {
        return Err("会话 id 只能包含 ASCII 字母、数字、-、_、.".to_string());
    }
    Ok(())
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn format_of(value: &Value) -> Option<&str> {
    value.get("format").and_then(Value::as_str)
}

/// 客户端提交整份会话；服务端补 format/createdAt/updatedAt，并做大小与上限校验。
pub fn save(paths: &Paths, session: &Value) -> Result<Value, String> {
    let object = session
        .as_object()
        .ok_or_else(|| "session 必须是对象".to_string())?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "session.id 必须是字符串".to_string())?;
    let path = session_path(paths, id)?;

    let mut next = object.clone();
    next.insert("format".into(), json!(FORMAT));
    let created = number(session, "createdAt").unwrap_or_else(now_millis);
    next.insert("createdAt".into(), json!(created));
    next.insert("updatedAt".into(), json!(now_millis()));
    if next.get("messages").is_none() {
        next.insert("messages".into(), json!([]));
    }
    if next.get("runs").is_none() {
        next.insert("runs".into(), json!([]));
    }
    let messages = next
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "session.messages 必须是数组".to_string())?;
    if messages.len() > MAX_MESSAGES {
        return Err(format!("单个会话最多 {MAX_MESSAGES} 条消息"));
    }
    let runs = next
        .get("runs")
        .and_then(Value::as_array)
        .ok_or_else(|| "session.runs 必须是数组".to_string())?;
    if runs.len() > MAX_RUNS {
        return Err(format!("单个会话最多 {MAX_RUNS} 次自动运行"));
    }
    if next.get("status").and_then(Value::as_str) == Some("closed")
        && next.get("closedAt").is_none()
    {
        next.insert("closedAt".into(), json!(now_millis()));
    }

    let stored = Value::Object(next);
    let text = serde_json::to_string_pretty(&stored)
        .map_err(|error| format!("序列化会话失败：{error}"))?;
    if text.len() > MAX_SESSION_BYTES {
        return Err(format!(
            "单个会话不能超过 {} KiB（含附件）",
            MAX_SESSION_BYTES / 1024
        ));
    }
    fs::create_dir_all(sessions_dir(paths))
        .map_err(|error| format!("创建会话目录失败：{error}"))?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text.as_bytes()).map_err(|error| format!("写入会话临时文件失败：{error}"))?;
    fs::rename(&temp, &path).map_err(|error| format!("提交会话文件失败：{error}"))?;
    let _ = cleanup(paths, RETENTION_DAYS);
    Ok(stored)
}

pub fn get(paths: &Paths, id: &str) -> Result<Value, String> {
    let path = session_path(paths, id)?;
    read_session(&path)
}

pub fn list(paths: &Paths, project_id: Option<&str>, page_id: Option<&str>) -> Vec<Value> {
    let _ = cleanup(paths, RETENTION_DAYS);
    let mut sessions = Vec::new();
    let Ok(entries) = fs::read_dir(sessions_dir(paths)) else {
        return sessions;
    };
    for entry in entries.filter_map(Result::ok) {
        if entry.path().extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let Ok(session) = read_session(&entry.path()) else {
            continue;
        };
        if let Some(project) = project_id {
            if session.get("projectId").and_then(Value::as_str) != Some(project) {
                continue;
            }
        }
        if let Some(page) = page_id {
            if session.get("pageId").and_then(Value::as_str) != Some(page) {
                continue;
            }
        }
        sessions.push(summary(&session));
    }
    sessions.sort_by(|left, right| {
        number(right, "updatedAt")
            .unwrap_or(0)
            .cmp(&number(left, "updatedAt").unwrap_or(0))
    });
    sessions
}

pub fn delete(paths: &Paths, id: &str) -> Result<(), String> {
    let path = session_path(paths, id)?;
    if !path.is_file() {
        return Err(format!("会话不存在：{id}"));
    }
    fs::remove_file(&path).map_err(|error| format!("删除会话失败：{error}"))
}

/// 删除超过保留期的会话；返回删除数量。打开/保存/列表时顺手执行，不依赖常驻任务。
pub fn cleanup(paths: &Paths, days: u64) -> Result<usize, String> {
    let days = days.max(1);
    let cutoff = now_millis().saturating_sub(days.saturating_mul(24 * 60 * 60 * 1000));
    let dir = sessions_dir(paths);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(0);
    };
    let mut removed = 0;
    for entry in entries.filter_map(Result::ok) {
        if entry.path().extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let Ok(session) = read_session(&entry.path()) else {
            continue;
        };
        let updated = number(&session, "updatedAt").unwrap_or(0);
        let closed = number(&session, "closedAt").unwrap_or(0);
        let expired = updated < cutoff || (closed > 0 && closed < cutoff);
        if expired && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

fn read_session(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|error| format!("读取会话失败：{error}"))?;
    if bytes.len() > MAX_SESSION_BYTES {
        return Err("会话文件超过大小上限".to_string());
    }
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("解析会话失败：{error}"))?;
    if format_of(&value) != Some(FORMAT) {
        return Err("不是 WebXUI refine 会话".to_string());
    }
    Ok(value)
}

fn summary(session: &Value) -> Value {
    json!({
        "id": session.get("id").cloned().unwrap_or(Value::Null),
        "title": session.get("title").cloned().unwrap_or(Value::Null),
        "projectId": session.get("projectId").cloned().unwrap_or(Value::Null),
        "pageId": session.get("pageId").cloned().unwrap_or(Value::Null),
        "mode": session.get("mode").cloned().unwrap_or(Value::Null),
        "status": session.get("status").cloned().unwrap_or(Value::Null),
        "createdAt": session.get("createdAt").cloned().unwrap_or(Value::Null),
        "updatedAt": session.get("updatedAt").cloned().unwrap_or(Value::Null),
        "closedAt": session.get("closedAt").cloned().unwrap_or(Value::Null),
        "messages": session.get("messages").and_then(Value::as_array).map_or(0, Vec::len),
        "runs": session.get("runs").and_then(Value::as_array).map_or(0, Vec::len),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(name: &str) -> Paths {
        let root =
            std::env::temp_dir().join(format!("webxui-refine-sessions-{name}-{}", now_millis()));
        let _ = fs::remove_dir_all(&root);
        Paths {
            web: PathBuf::new(),
            data: root,
        }
    }

    #[test]
    fn saves_lists_filters_and_reads() {
        let paths = temp_paths("list");
        let saved = save(
            &paths,
            &json!({
                "id": "s1",
                "projectId": "p1",
                "pageId": "home",
                "title": "首页",
                "mode": "single",
                "messages": [{ "role": "user", "content": "hi" }],
                "runs": []
            }),
        )
        .expect("save");
        assert_eq!(saved["format"], FORMAT);
        assert_eq!(saved["createdAt"], saved["updatedAt"]);

        let sessions = list(&paths, Some("p1"), Some("home"));
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["id"], "s1");
        assert_eq!(sessions[0]["messages"], 1);

        assert!(list(&paths, Some("p2"), None).is_empty());
        assert_eq!(get(&paths, "s1").expect("get")["title"], "首页");
        delete(&paths, "s1").expect("delete");
        assert!(get(&paths, "s1").is_err());
        let _ = fs::remove_dir_all(paths.data);
    }

    #[test]
    fn rejects_unsafe_or_oversized_sessions() {
        let paths = temp_paths("reject");
        assert!(save(
            &paths,
            &json!({ "id": "../escape", "messages": [], "runs": [] })
        )
        .is_err());
        let many = (0..=MAX_MESSAGES)
            .map(|_| json!({ "role": "user" }))
            .collect::<Vec<_>>();
        assert!(save(
            &paths,
            &json!({ "id": "too-many", "messages": many, "runs": [] })
        )
        .is_err());
        let _ = fs::remove_dir_all(paths.data);
    }

    #[test]
    fn cleanup_removes_expired_sessions() {
        let paths = temp_paths("cleanup");
        let old = save(
            &paths,
            &json!({ "id": "old", "updatedAt": 1, "messages": [], "runs": [] }),
        )
        .expect("save");
        assert!(old["updatedAt"].as_u64().unwrap_or(0) > 1);
        // 直接构造旧文件，绕过 save 覆盖 updatedAt。
        let path = session_path(&paths, "old").expect("path");
        let mut value = get(&paths, "old").expect("read");
        value["updatedAt"] = json!(1);
        fs::write(&path, serde_json::to_vec(&value).expect("json")).expect("write old");
        let removed = cleanup(&paths, 30).expect("cleanup");
        assert_eq!(removed, 1);
        assert!(get(&paths, "old").is_err());
        let _ = fs::remove_dir_all(paths.data);
    }
}
