//! Saved editor pages.
//!
//! Pages live in `$SVCD_DATA_DIR/pages/<name>.json`, next to imported
//! components, so they survive plugin upgrades. A page is just the A2UI
//! snapshot plus a little metadata; project/version management will add
//! fields here later without changing the on-disk format beyond `format`.
//!
//! ```json
//! {
//!   "format": "webxui-page/1",
//!   "name": "contact-form",
//!   "title": "联系我们",
//!   "revision": 3,
//!   "updatedAt": 1797019999,
//!   "snapshot": { "surfaceId": "...", "components": [] }
//! }
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::components::Paths;

pub const PAGE_FORMAT: &str = "webxui-page/1";
const MAX_SNAPSHOT_BYTES: usize = 512 * 1024;
const MAX_TITLE_CHARS: usize = 120;

pub fn pages_dir(paths: &Paths) -> PathBuf {
    paths.data.join("pages")
}

pub fn save(
    paths: &Paths,
    name: &str,
    title: Option<&str>,
    snapshot: &Value,
) -> Result<Value, String> {
    validate_name(name)?;
    if !snapshot.is_object() {
        return Err("snapshot 必须是 A2UI 对象".to_string());
    }
    let text = snapshot.to_string();
    if text.len() > MAX_SNAPSHOT_BYTES {
        return Err(format!(
            "页面 snapshot {} B 超过 {} B 上限",
            text.len(),
            MAX_SNAPSHOT_BYTES
        ));
    }
    let dir = pages_dir(paths);
    fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    let path = dir.join(format!("{name}.json"));

    let previous = read_page(&path).ok();
    let revision = previous
        .as_ref()
        .and_then(|page| page.get("revision"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
        + 1;
    let title = title
        .map(str::to_string)
        .or_else(|| {
            previous
                .as_ref()
                .and_then(|page| page.get("title"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| name.to_string());
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("页面标题超过 {MAX_TITLE_CHARS} 字符"));
    }
    let page = json!({
        "format": PAGE_FORMAT,
        "name": name,
        "title": title,
        "revision": revision,
        "updatedAt": now_secs(),
        "snapshot": snapshot,
    });
    let body = serde_json::to_vec_pretty(&page).map_err(|error| format!("serialize: {error}"))?;
    let staging = dir.join(format!(".{name}.tmp"));
    fs::write(&staging, &body).map_err(|error| format!("write {}: {error}", staging.display()))?;
    fs::rename(&staging, &path).map_err(|error| format!("rename {}: {error}", path.display()))?;
    Ok(json!({
        "name": name,
        "title": title,
        "revision": revision,
        "updatedAt": page["updatedAt"].clone(),
        "bytes": body.len(),
    }))
}

pub fn list(paths: &Paths) -> Vec<Value> {
    let dir = pages_dir(paths);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    let mut pages = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        if let Ok(page) = read_page(&path) {
            pages.push(json!({
                "name": page.get("name").cloned().unwrap_or(Value::Null),
                "title": page.get("title").cloned().unwrap_or(Value::Null),
                "revision": page.get("revision").cloned().unwrap_or(Value::Null),
                "updatedAt": page.get("updatedAt").cloned().unwrap_or(Value::Null),
            }));
        }
    }
    pages.sort_by(|left, right| {
        let key = |value: &Value| value.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
        key(right).cmp(&key(left))
    });
    pages
}

pub fn get(paths: &Paths, name: &str) -> Result<Value, String> {
    validate_name(name)?;
    read_page(&pages_dir(paths).join(format!("{name}.json")))
}

pub fn remove(paths: &Paths, name: &str) -> Result<(), String> {
    validate_name(name)?;
    let path = pages_dir(paths).join(format!("{name}.json"));
    if !path.is_file() {
        return Err(format!("没有页面 {name}"));
    }
    fs::remove_file(&path).map_err(|error| format!("remove {}: {error}", path.display()))
}

fn read_page(path: &Path) -> Result<Value, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let page: Value = serde_json::from_str(&text)
        .map_err(|error| format!("parse {}: {error}", path.display()))?;
    let format = page.get("format").and_then(Value::as_str).unwrap_or("");
    if format != PAGE_FORMAT {
        return Err(format!("{}: format 必须是 {PAGE_FORMAT}", path.display()));
    }
    Ok(page)
}

pub(crate) fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 {
        return Err("页面名长度必须在 1..=64".to_string());
    }
    let mut chars = name.chars();
    let first = chars.next().expect("non-empty");
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err("页面名必须小写字母或数字开头".to_string());
    }
    if !chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_') {
        return Err("页面名只能包含小写字母、数字、- 和 _".to_string());
    }
    Ok(())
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

    fn paths() -> Paths {
        let data = std::env::temp_dir().join(format!(
            "webxui-pages-{}-{}",
            std::process::id(),
            now_secs()
        ));
        Paths {
            web: PathBuf::new(),
            data,
        }
    }

    #[test]
    fn saves_lists_and_bumps_revision() {
        let paths = paths();
        let snapshot = json!({ "surfaceId": "home", "components": [] });
        let first = save(&paths, "home", Some("首页"), &snapshot).expect("save");
        assert_eq!(first["revision"], 1);
        let second = save(&paths, "home", None, &snapshot).expect("save again");
        assert_eq!(second["revision"], 2);
        assert_eq!(second["title"], "首页", "title survives a save without one");

        let listed = list(&paths);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["name"], "home");

        let loaded = get(&paths, "home").expect("get");
        assert_eq!(loaded["snapshot"], snapshot);
        remove(&paths, "home").expect("remove");
        assert!(get(&paths, "home").is_err());
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn rejects_unsafe_names_and_unsafe_sizes() {
        assert!(validate_name("home").is_ok());
        assert!(validate_name("home-2").is_ok());
        assert!(validate_name("../home").is_err());
        assert!(validate_name("Home").is_err());
        assert!(validate_name("").is_err());
    }
}
