//! 通用 flow 定义幂等同步（安装/升级/清理）。
//!
//! 宿主安装复合应用的 `manifest.flows[]` 时已有 `AppFlowInstall` 幂等安装；
//! 对于需要自注册 flow 的插件（如 WebXUI 工作台），这里提供同一套幂等
//! 语义：定义一致跳过，否则带 revision CAS 更新；清理按 id 删除。

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::Peer;

pub trait FlowSyncHost {
    /// 读一份 flow 定义：不存在返回 `None`；存在返回 `{definition, revision}`。
    fn flow_def(&self, id: &str) -> Result<Option<Value>, String>;
    /// 校验后原子写入（`revision` 为乐观并发令牌）。
    fn put_flow(&self, id: &str, definition: &Value, revision: Option<&str>) -> Result<Value, String>;
    /// 删除自有 flow 及其 run。
    fn delete_flow(&self, id: &str) -> Result<Value, String>;
}

/// 经 Peer 调用宿主 `svcd.flow_*` 的默认实现。
pub struct PeerFlowHost {
    peer: Peer,
}

impl PeerFlowHost {
    pub fn new(peer: Peer) -> Self {
        Self { peer }
    }
}

impl FlowSyncHost for PeerFlowHost {
    fn flow_def(&self, id: &str) -> Result<Option<Value>, String> {
        match self.peer.call("svcd", "flow_def", json!({ "id": id })) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                let text = error.to_string();
                if text.contains("not found")
                    || text.contains("不存在")
                    || text.contains("404")
                    || text.contains("不属于插件")
                {
                    Ok(None)
                } else {
                    Err(format!("读取 flow {id} 失败：{text}"))
                }
            }
        }
    }

    fn put_flow(&self, id: &str, definition: &Value, revision: Option<&str>) -> Result<Value, String> {
        let mut arguments = json!({ "id": id, "definition": definition });
        if let Some(revision) = revision {
            arguments["revision"] = json!(revision);
        }
        self.peer
            .call("svcd", "flow_def_put", arguments)
            .map_err(|error| format!("写入 flow {id} 失败：{error}"))
    }

    fn delete_flow(&self, id: &str) -> Result<Value, String> {
        self.peer
            .call("svcd", "flow_def_delete", json!({ "id": id }))
            .map_err(|error| format!("删除 flow {id} 失败：{error}"))
    }
}

fn id_of(entry: &Value) -> Result<String, String> {
    entry
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| entry.get("definition").and_then(|doc| doc.get("id")).and_then(Value::as_str))
        .filter(|id| !id.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| "flow 定义缺少 id".to_string())
}

fn revision_of(existing: &Value) -> Option<String> {
    existing
        .get("revision")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn same_definition(existing: &Value, desired: &Value) -> bool {
    existing.get("definition") == Some(desired)
}

/// 同步一份 flow：已存在且内容一致视为幂等成功；否则带 revision CAS 更新。
pub fn sync_one(host: &dyn FlowSyncHost, entry: &Value) -> Result<Value, String> {
    let id = id_of(entry)?;
    let definition = entry
        .get("definition")
        .filter(|value| value.is_object())
        .ok_or_else(|| format!("flow {id} 缺少 definition 对象"))?;
    let explicit_revision = entry.get("revision").and_then(Value::as_str);
    let existing = if explicit_revision.is_some() {
        None
    } else {
        host.flow_def(&id)?
    };
    if explicit_revision.is_none() {
        if let Some(existing) = existing.as_ref() {
            if same_definition(existing, definition) {
                return Ok(json!({
                    "id": id,
                    "action": "unchanged",
                    "revision": revision_of(existing),
                }));
            }
        }
    }
    let owned = existing.as_ref().and_then(revision_of);
    let revision = explicit_revision.or(owned.as_deref());
    let stored = host.put_flow(&id, definition, revision.as_deref())?;
    Ok(json!({
        "id": id,
        "action": "upserted",
        "revision": stored.get("revision").cloned().unwrap_or(Value::Null),
    }))
}

pub fn register(host: &dyn FlowSyncHost, arguments: &Value) -> Result<Value, String> {
    let definitions = arguments
        .get("definitions")
        .and_then(Value::as_array)
        .ok_or_else(|| "wb_flows_register 需要 definitions 数组".to_string())?;
    let mut results = Vec::new();
    for entry in definitions {
        results.push(sync_one(host, entry)?);
    }
    Ok(json!({
        "flows": results,
        "total": results.len(),
    }))
}

/// `wb_flows_cleanup {ids:[...]}`：删除自有 flow 及其 run。
pub fn cleanup(host: &dyn FlowSyncHost, arguments: &Value) -> Result<Value, String> {
    let ids = arguments
        .get("ids")
        .and_then(Value::as_array)
        .ok_or_else(|| "wb_flows_cleanup 需要 ids 数组".to_string())?;
    if ids.is_empty() {
        return Ok(json!({ "deleted": [], "total": 0 }));
    }
    let mut deleted = Vec::new();
    for id in ids {
        let id = id
            .as_str()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| "ids 必须是非空字符串数组".to_string())?;
        let outcome = host.delete_flow(id)?;
        deleted.push(json!({ "id": id, "result": outcome }));
    }
    Ok(json!({ "deleted": deleted, "total": deleted.len() }))
}

/// 同步目录里的 flow JSON（字典序）；目录不存在为空操作。
pub fn sync_directory(host: &dyn FlowSyncHost, dir: &Path) -> Result<Value, String> {
    sync_directory_with(host, dir, &mut |_| {})
}

/// 同步目录，并在注册前允许调用方改写每份定义（例如注入配置默认值）。
pub fn sync_directory_with(
    host: &dyn FlowSyncHost,
    dir: &Path,
    transform: &mut dyn FnMut(&mut Value),
) -> Result<Value, String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json!({ "flows": [], "total": 0, "skipped": "no packaged flows" }));
        }
        Err(error) => return Err(format!("读取 {} 失败：{error}", dir.display())),
    };
    let mut paths: Vec<_> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
        .collect();
    paths.sort();
    let mut definitions = Vec::new();
    for path in paths {
        let bytes = fs::read(&path)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        let mut definition: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))?;
        transform(&mut definition);
        let id = definition
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string))
            .ok_or_else(|| format!("{} 缺少 id", path.display()))?;
        definitions.push(json!({ "id": id, "definition": definition }));
    }
    register(host, &json!({ "definitions": definitions }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeHost {
        flows: RefCell<std::collections::BTreeMap<String, (Value, String)>>,
    }

    impl FlowSyncHost for FakeHost {
        fn flow_def(&self, id: &str) -> Result<Option<Value>, String> {
            Ok(self.flows.borrow().get(id).map(|(definition, revision)| {
                json!({ "definition": definition, "revision": revision })
            }))
        }

        fn put_flow(&self, id: &str, definition: &Value, revision: Option<&str>) -> Result<Value, String> {
            self.flows.borrow_mut().insert(
                id.to_string(),
                (definition.clone(), revision.unwrap_or("new").to_string()),
            );
            Ok(json!({ "revision": revision.unwrap_or("new") }))
        }

        fn delete_flow(&self, id: &str) -> Result<Value, String> {
            self.flows.borrow_mut().remove(id);
            Ok(json!({ "deleted": id }))
        }
    }

    #[test]
    fn register_is_idempotent_and_cleanup_deletes() {
        let host = FakeHost {
            flows: RefCell::new(std::collections::BTreeMap::new()),
        };
        let arguments = json!({
            "definitions": [{ "id": "demo.flow", "definition": { "id": "demo.flow", "nodes": [] } }]
        });
        let first = register(&host, &arguments).unwrap();
        assert_eq!(first["flows"][0]["action"], json!("upserted"));
        let second = register(&host, &arguments).unwrap();
        assert_eq!(second["flows"][0]["action"], json!("unchanged"));
        let cleaned = cleanup(&host, &json!({ "ids": ["demo.flow"] })).unwrap();
        assert_eq!(cleaned["deleted"][0]["id"], json!("demo.flow"));
        assert!(host.flows.borrow().is_empty());
    }

    #[test]
    fn directory_sync_applies_transform_and_skips_missing_dir() {
        let dir = std::env::temp_dir().join(format!(
            "webxui-app-runtime-flows-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("demo.json"), r#"{"id":"demo.flow","nodes":[]}"#).unwrap();
        let host = FakeHost {
            flows: RefCell::new(std::collections::BTreeMap::new()),
        };
        let result = sync_directory_with(&host, &dir, &mut |definition| {
            definition["nodes"] = json!([{ "id": "injected" }]);
        })
        .unwrap();
        assert_eq!(result["total"], json!(1));
        assert_eq!(
            host.flows.borrow()["demo.flow"].0["nodes"][0]["id"],
            json!("injected")
        );
        let missing = dir.join("missing");
        assert_eq!(sync_directory(&host, &missing).unwrap()["total"], json!(0));
        let _ = fs::remove_dir_all(&dir);
    }
}
