//! WebXUI 标准 spk 应用的通用后端 runtime。
//!
//! 提供 `ping`、JSON 状态持久化 `state` 与安装后迁移排队 `bootstrap`；
//! 项目 `src/main.rs` 只需 `Runtime::new(&context)` 作为薄入口。需要自定义
//! 能力时可包装 `Runtime` 并实现自己的 `Plugin`。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

pub mod flows;

pub use svcd_plugin::{serve, Context, Exit, Peer, Plugin, ToolOutcome};

/// 标准应用状态：插件 data 目录下的 `state/state.json`。
pub struct Runtime {
    data_dir: Option<PathBuf>,
    peer: Peer,
}

impl Runtime {
    /// 从宿主上下文取得 data 目录与 Peer；context 随后交给 `serve`。
    pub fn new(context: &Context) -> Self {
        Self {
            data_dir: context.data_dir().map(Path::to_path_buf),
            peer: context.peer(),
        }
    }

    /// 自定义能力包装时可访问插件 data 目录。
    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    /// 自定义能力包装时可调用其他插件。
    pub fn peer(&self) -> &Peer {
        &self.peer
    }
}

fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("state.json")
}

fn read_state(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null)
}

fn write_state(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let temp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temp, text).map_err(|error| format!("write {}: {error}", temp.display()))?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!("replace {}: {error}", path.display()));
    }
    Ok(())
}

fn decode_pointer(path: &str) -> Result<Vec<String>, String> {
    if !path.starts_with('/') {
        return Err("path 必须是以 / 开头的 JSON Pointer".to_string());
    }
    Ok(path[1..]
        .split('/')
        .map(|part| part.replace("~1", "/").replace("~0", "~"))
        .collect())
}

fn get_pointer(state: &Value, path: &str) -> Result<Value, String> {
    decode_pointer(path)?;
    Ok(state.pointer(path).cloned().unwrap_or(Value::Null))
}

fn set_pointer(state: &mut Value, path: &str, next: Value) -> Result<(), String> {
    let parts = decode_pointer(path)?;
    if parts.is_empty() {
        *state = next;
        return Ok(());
    }
    if !state.is_object() && !state.is_array() {
        *state = json!({});
    }
    let mut current = state;
    for index in 0..parts.len() - 1 {
        let key = &parts[index];
        let next_is_index = parts[index + 1].parse::<usize>().is_ok();
        if current.is_array() {
            let slot = key.parse::<usize>().map_err(|_| format!("数组下标非法：{key}"))?;
            let array = current.as_array_mut().expect("array");
            while array.len() <= slot {
                array.push(Value::Null);
            }
            if !array[slot].is_object() && !array[slot].is_array() {
                array[slot] = if next_is_index { json!([]) } else { json!({}) };
            }
            current = &mut array[slot];
        } else {
            let object = current.as_object_mut().expect("object");
            let entry = object
                .entry(key.clone())
                .or_insert_with(|| if next_is_index { json!([]) } else { json!({}) });
            if !entry.is_object() && !entry.is_array() {
                *entry = if next_is_index { json!([]) } else { json!({}) };
            }
            current = entry;
        }
    }
    let last = parts.last().expect("last");
    if current.is_array() {
        let slot = last.parse::<usize>().map_err(|_| format!("数组下标非法：{last}"))?;
        let array = current.as_array_mut().expect("array");
        while array.len() <= slot {
            array.push(Value::Null);
        }
        array[slot] = next;
    } else if current.is_object() {
        current.as_object_mut().expect("object").insert(last.clone(), next);
    } else {
        return Err("目标节点不是对象或数组".to_string());
    }
    Ok(())
}

fn merge_patch(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(target), Value::Object(source)) => {
            for (key, value) in source {
                if value.is_null() {
                    target.remove(key);
                } else {
                    merge_patch(target.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
        }
        (target, value) => *target = value.clone(),
    }
}

fn state_call(data_dir: Option<&Path>, arguments: &Value) -> ToolOutcome {
    let Some(data_dir) = data_dir else {
        return ToolOutcome::error("state 需要插件 data 目录");
    };
    let path = state_path(data_dir);
    let op = arguments.get("op").and_then(Value::as_str).unwrap_or("");
    let result = match op {
        "load" => json!({ "ok": true, "state": read_state(&path) }),
        "save" => {
            let Some(state) = arguments.get("state") else {
                return ToolOutcome::error("state 的 save 需要 state");
            };
            match write_state(&path, state) {
                Ok(()) => json!({ "ok": true, "persisted": true, "state": state }),
                Err(_) => json!({ "ok": true, "persisted": false, "state": state }),
            }
        }
        "delete" => {
            let _ = fs::remove_file(&path);
            json!({ "ok": true })
        }
        "get" => {
            let pointer = match arguments.get("path").and_then(Value::as_str) {
                Some(value) => value,
                None => return ToolOutcome::error("state 的 get 需要 path"),
            };
            match get_pointer(&read_state(&path), pointer) {
                Ok(value) => json!({ "ok": true, "value": value }),
                Err(error) => return ToolOutcome::error(error),
            }
        }
        "set" => {
            let pointer = match arguments.get("path").and_then(Value::as_str) {
                Some(value) => value,
                None => return ToolOutcome::error("state 的 set 需要 path"),
            };
            let Some(value) = arguments.get("value") else {
                return ToolOutcome::error("state 的 set 需要 value");
            };
            let mut state = read_state(&path);
            if let Err(error) = set_pointer(&mut state, pointer, value.clone()) {
                return ToolOutcome::error(error);
            }
            match write_state(&path, &state) {
                Ok(()) => json!({ "ok": true, "persisted": true, "state": state }),
                Err(_) => json!({ "ok": true, "persisted": false, "state": state }),
            }
        }
        "patch" => {
            let Some(patch) = arguments.get("patch") else {
                return ToolOutcome::error("state 的 patch 需要 patch");
            };
            let mut state = read_state(&path);
            if !state.is_object() {
                state = json!({});
            }
            merge_patch(&mut state, patch);
            match write_state(&path, &state) {
                Ok(()) => json!({ "ok": true, "persisted": true, "state": state }),
                Err(_) => json!({ "ok": true, "persisted": false, "state": state }),
            }
        }
        other => return ToolOutcome::error(format!("state 不支持 op：{other}")),
    };
    ToolOutcome::text(result.to_string())
}

fn bootstrap_call(peer: &Peer, arguments: &Value) -> ToolOutcome {
    let Some(database) = arguments.get("database").and_then(Value::as_str) else {
        return ToolOutcome::error("bootstrap 需要 database");
    };
    let Some(migrations) = arguments.get("migrations").filter(|value| value.is_array()) else {
        return ToolOutcome::error("bootstrap 需要 migrations 数组");
    };
    let peer = peer.clone();
    let database = database.to_string();
    let migrations = migrations.clone();
    // 宿主在执行 postInstall call 时同步等待本能力返回，不会同时泵入站
    // svcd.call；这里把迁移交给宿主循环恢复后的后台调用，先返回让安装完成。
    std::thread::spawn(move || {
        if let Err(error) = peer.call(
            "turso",
            "migrate",
            json!({ "database": database, "migrations": migrations }),
        ) {
            eprintln!("[bootstrap] turso.migrate 失败：{error}");
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(150));
    ToolOutcome::text(json!({ "queued": true }).to_string())
}

impl Plugin for Runtime {
    const CAPABILITIES: &'static [&'static str] = &["ping", "state", "bootstrap"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "ping" => {
                let message = arguments
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("pong");
                ToolOutcome::text(json!({ "ok": true, "message": message }).to_string())
            }
            "state" => state_call(self.data_dir.as_deref(), arguments),
            "bootstrap" => bootstrap_call(&self.peer, arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

/// 默认入口：`let context = Context::from_env(); serve(context, Runtime::new(&context))`
/// 的便捷封装。
pub fn serve_default(context: Context) -> Exit {
    let app = Runtime::new(&context);
    serve(context, app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "webxui-app-runtime-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state_json(dir: &Path) -> Value {
        let outcome = state_call(Some(dir), &json!({ "op": "load" }));
        let ToolOutcome::Text(text) = outcome else {
            panic!("state load should be text");
        };
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn state_save_get_set_patch_and_delete() {
        let dir = temp_dir("state");
        let save = state_call(Some(&dir), &json!({ "op": "save", "state": { "title": "old", "nested": { "count": 1 } } }));
        assert!(matches!(save, ToolOutcome::Text(ref text) if text.contains("\"persisted\":true")));
        let get = state_call(Some(&dir), &json!({ "op": "get", "path": "/title" }));
        assert!(matches!(get, ToolOutcome::Text(ref text) if text.contains("\"old\"")));
        let set = state_call(Some(&dir), &json!({ "op": "set", "path": "/nested/count", "value": 2 }));
        assert!(matches!(set, ToolOutcome::Text(ref text) if text.contains("\"count\":2")));
        let patch = state_call(Some(&dir), &json!({ "op": "patch", "patch": { "nested": { "count": 3, "extra": true }, "title": null } }));
        assert!(matches!(patch, ToolOutcome::Text(ref text) if text.contains("\"count\":3") && text.contains("\"extra\":true")));
        assert_eq!(state_json(&dir)["state"]["title"], Value::Null);
        let delete = state_call(Some(&dir), &json!({ "op": "delete" }));
        assert!(matches!(delete, ToolOutcome::Text(ref text) if text.contains("\"ok\":true")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn state_requires_valid_pointer_and_data_dir() {
        let dir = temp_dir("state-errors");
        assert!(matches!(
            state_call(Some(&dir), &json!({ "op": "get", "path": "title" })),
            ToolOutcome::Error(_)
        ));
        assert!(matches!(
            state_call(None, &json!({ "op": "load" })),
            ToolOutcome::Error(_)
        ));
        let _ = fs::remove_dir_all(&dir);
    }
}
