//! Custom components (named subtree snippets) stored on disk.
//!
//! A custom component is not a new A2UI component type: it is a reusable subtree
//! payload that the editor inserts with the same id remapping as paste. Storing it
//! here (instead of localStorage) means it survives browser cache clears and is
//! shared by every browser that opens the plugin.
//!
//! ```text
//! snippets/<id>.json   { format, id, name, payload, updatedAt }
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::components::Paths;
use crate::pages;

pub const SNIPPET_FORMAT: &str = "webxui-snippet/1";
const MAX_NAME_CHARS: usize = 40;
const MAX_PAYLOAD_BYTES: usize = 512 * 1024;

fn dir(paths: &Paths) -> PathBuf {
    paths.data.join("snippets")
}

fn path_of(paths: &Paths, id: &str) -> PathBuf {
    dir(paths).join(format!("{id}.json"))
}

/// Summaries for the palette; newest first.
pub fn list(paths: &Paths) -> Vec<Value> {
    let mut snippets = Vec::new();
    let Ok(entries) = fs::read_dir(dir(paths)) else {
        return snippets;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let Ok(record) = read_json(&path) else {
            continue;
        };
        if record.get("format").and_then(Value::as_str) != Some(SNIPPET_FORMAT) {
            continue;
        }
        snippets.push(summary(&record));
    }
    snippets.sort_by(|left, right| {
        let key = |value: &Value| value.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
        key(right).cmp(&key(left))
    });
    snippets
}

pub fn save(paths: &Paths, id: &str, name: &str, payload: &Value) -> Result<Value, String> {
    pages::validate_name(id)?;
    // 与编辑器 normalizeSnippetName 一致：去首尾空白并把内部连续空白压成一个空格。
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("组件名必须在 1..={MAX_NAME_CHARS} 字符"));
    }
    validate_payload(payload)?;
    let record = json!({
        "format": SNIPPET_FORMAT,
        "id": id,
        "name": name,
        "payload": payload,
        "updatedAt": now_secs(),
    });
    let body = serde_json::to_vec_pretty(&record).map_err(|error| format!("serialize: {error}"))?;
    if body.len() > MAX_PAYLOAD_BYTES {
        return Err(format!(
            "自定义组件 {} B 超过 {} B 上限",
            body.len(),
            MAX_PAYLOAD_BYTES
        ));
    }
    let path = path_of(paths, id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    atomic_write(&path, &body)?;
    Ok(summary(&record))
}

pub fn delete(paths: &Paths, id: &str) -> Result<(), String> {
    pages::validate_name(id)?;
    let path = path_of(paths, id);
    if !path.is_file() {
        return Err(format!("没有自定义组件 {id}"));
    }
    fs::remove_file(&path).map_err(|error| format!("remove {}: {error}", path.display()))
}

fn validate_payload(payload: &Value) -> Result<(), String> {
    let object = payload
        .as_object()
        .ok_or_else(|| "payload 必须是对象".to_string())?;
    let components = object
        .get("components")
        .and_then(Value::as_array)
        .ok_or_else(|| "payload 缺 components 数组".to_string())?;
    if components.is_empty() {
        return Err("payload.components 不能为空".to_string());
    }
    let roots = object
        .get("roots")
        .and_then(Value::as_array)
        .ok_or_else(|| "payload 缺 roots 数组".to_string())?;
    if roots.is_empty() {
        return Err("payload.roots 不能为空".to_string());
    }
    let ids: std::collections::HashSet<&str> = components
        .iter()
        .filter_map(|component| component.get("id").and_then(Value::as_str))
        .collect();
    if ids.len() != components.len() {
        return Err("payload.components 每项都要有字符串 id".to_string());
    }
    for root in roots {
        let Some(root) = root.as_str() else {
            return Err("payload.roots 只能是字符串".to_string());
        };
        if !ids.contains(root) {
            return Err(format!("payload.roots 指向不存在的组件：{root}"));
        }
    }
    Ok(())
}

fn summary(record: &Value) -> Value {
    json!({
        "id": record.get("id").cloned().unwrap_or(Value::Null),
        "name": record.get("name").cloned().unwrap_or(Value::Null),
        "payload": record.get("payload").cloned().unwrap_or(Value::Null),
        "updatedAt": record.get("updatedAt").cloned().unwrap_or(Value::Null),
    })
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

fn atomic_write(path: &Path, body: &[u8]) -> Result<(), String> {
    let staging = path.with_extension("tmp");
    fs::write(&staging, body).map_err(|error| format!("write {}: {error}", staging.display()))?;
    fs::rename(&staging, path).map_err(|error| format!("rename {}: {error}", path.display()))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn paths() -> Paths {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        Paths {
            web: PathBuf::new(),
            data: std::env::temp_dir().join(format!("webxui-snippets-{nanos}-{unique}")),
        }
    }

    fn payload() -> Value {
        json!({
            "components": [
                { "id": "root", "component": "Column", "children": ["title"] },
                { "id": "title", "component": "Text", "text": "标题" }
            ],
            "roots": ["root"]
        })
    }

    #[test]
    fn saves_lists_and_deletes_snippets() {
        let paths = paths();
        let saved = save(&paths, "hero-copy", " Hero   Copy ", &payload()).expect("save");
        assert_eq!(saved["id"], "hero-copy");
        assert_eq!(saved["name"], "Hero Copy");

        let listed = list(&paths);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["payload"]["roots"][0], "root");

        delete(&paths, "hero-copy").expect("delete");
        assert!(list(&paths).is_empty());
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn rejects_bad_ids_payloads_and_names() {
        let paths = paths();
        assert!(save(&paths, "../x", "x", &payload()).is_err());
        assert!(save(&paths, "ok", "", &payload()).is_err());
        assert!(save(&paths, "ok", "x", &json!({})).is_err());
        assert!(save(&paths, "ok", "x", &json!({ "components": [], "roots": [] })).is_err());
        assert!(save(
            &paths,
            "ok",
            "x",
            &json!({ "components": [{ "id": "a" }], "roots": ["missing"] })
        )
        .is_err());
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn list_skips_foreign_files() {
        let paths = paths();
        save(&paths, "keep", "Keep", &payload()).expect("save");
        fs::create_dir_all(dir(&paths)).expect("dir");
        fs::write(dir(&paths).join("bad.json"), "{}").expect("write");
        let listed = list(&paths);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["id"], "keep");
        let _ = fs::remove_dir_all(&paths.data);
    }
}
