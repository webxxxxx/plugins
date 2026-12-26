//! 工件与票据文件（票 07）：`.scratch/<slug>/artifacts/<kind>.json` 与
//! `.scratch/<slug>/tickets.json`；每次写回一次变更集（修订 + git commit）。

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::store::{
    atomic_write, check_base, commit, current_revision, now_ms, project, require_complex,
    require_string, scratch_dir, Project,
};
use crate::components::Paths;

pub const TICKET_STATUSES: [&str; 4] = ["todo", "doing", "blocked", "done"];

fn artifact_path(project: &Project, kind: &str) -> PathBuf {
    scratch_dir(project).join("artifacts").join(format!("{kind}.json"))
}

fn validate_name(name: &str, label: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 80
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err(format!("{label} 只能包含字母、数字、- 与 _，长度 1..=80"));
    }
    Ok(())
}

pub fn artifact_put(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let id = require_string(object, "project_id")?;
    let project = project(paths, id)?;
    require_complex(&project)?;
    let kind = require_string(object, "kind")?.to_string();
    validate_name(&kind, "kind")?;
    let base = object.get("base_revision").and_then(Value::as_str);
    check_base(&project.workspace, base)?;
    let content = object.get("content").cloned().unwrap_or(Value::Null);
    let path = artifact_path(&project, &kind);
    let stored = json!({
        "kind": kind,
        "content": content,
        "updated_at_ms": now_ms(),
    });
    let bytes = serde_json::to_vec_pretty(&stored).map_err(|error| error.to_string())?;
    atomic_write(&path, &bytes)?;
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("chore: update workbench artifact");
    let revision = commit(&project.workspace, &message)?;
    Ok(json!({ "artifact": stored, "revision": revision }))
}

pub fn artifact_get(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let kind = require_string(object, "kind")?;
    validate_name(kind, "kind")?;
    let path = artifact_path(&project, kind);
    let bytes = fs::read(&path)
        .map_err(|error| format!("读取工件 {kind} 失败：{error}"))?;
    let artifact: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("工件 {kind} 不是有效 JSON：{error}"))?;
    Ok(json!({
        "artifact": artifact,
        "revision": current_revision(&project.workspace),
    }))
}

pub fn artifact_list(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let dir = scratch_dir(&project).join("artifacts");
    let mut kinds = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                    kinds.push(stem.to_string());
                }
            }
        }
    }
    kinds.sort();
    Ok(json!({
        "kinds": kinds,
        "revision": current_revision(&project.workspace),
    }))
}


fn tickets_path(project: &Project) -> PathBuf {
    scratch_dir(project).join("tickets.json")
}

pub fn read_tickets(project: &Project) -> Result<Vec<Value>, String> {
    let path = tickets_path(project);
    match fs::read(&path) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))?;
            Ok(value
                .get("tickets")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("读取票据失败：{error}")),
    }
}

fn validate_tickets(tickets: &[Value]) -> Result<Vec<Value>, String> {
    let mut ids = BTreeSet::new();
    let mut rows = Vec::new();
    for ticket in tickets {
        let object = ticket
            .as_object()
            .ok_or_else(|| "tickets 的每一项必须是对象".to_string())?;
        let id = require_string(object, "id")?.to_string();
        if !ids.insert(id.clone()) {
            return Err(format!("票据 id 重复：{id}"));
        }
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let status = object
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("todo")
            .to_string();
        if !TICKET_STATUSES.contains(&status.as_str()) {
            return Err(format!(
                "票据 {id} 的 status 必须是 {} 之一",
                TICKET_STATUSES.join("/")
            ));
        }
        let blocked_by: Vec<String> = object
            .get("blocked_by")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        rows.push(json!({
            "id": id,
            "title": title,
            "description": object.get("description").cloned().unwrap_or(Value::Null),
            "status": status,
            "blocked_by": blocked_by,
        }));
    }
    for row in &rows {
        let id = row["id"].as_str().unwrap_or_default();
        for blocker in row["blocked_by"].as_array().cloned().unwrap_or_default() {
            let blocker_id = blocker.as_str().unwrap_or_default();
            if blocker_id == id {
                return Err(format!("票据 {id} 不能阻塞自己"));
            }
            if !ids.contains(blocker_id) {
                return Err(format!("票据 {id} 的阻塞项不存在：{blocker_id}"));
            }
        }
    }
    // 阻塞边不能成环。
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    fn visit(
        id: &str,
        rows: &[Value],
        visiting: &mut BTreeSet<String>,
        visited: &mut BTreeSet<String>,
    ) -> Result<(), String> {
        if visited.contains(id) {
            return Ok(());
        }
        if !visiting.insert(id.to_string()) {
            return Err(format!("票据阻塞边成环：{id}"));
        }
        if let Some(row) = rows.iter().find(|row| row["id"].as_str() == Some(id)) {
            for blocker in row["blocked_by"].as_array().cloned().unwrap_or_default() {
                visit(blocker.as_str().unwrap_or_default(), rows, visiting, visited)?;
            }
        }
        visiting.remove(id);
        visited.insert(id.to_string());
        Ok(())
    }
    for row in &rows {
        visit(row["id"].as_str().unwrap_or_default(), &rows, &mut visiting, &mut visited)?;
    }
    Ok(rows)
}

pub fn tickets_set(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    check_base(
        &project.workspace,
        object.get("base_revision").and_then(Value::as_str),
    )?;
    let tickets = object
        .get("tickets")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| "tickets 必须是数组".to_string())?;
    let rows = validate_tickets(&tickets)?;
    let bytes = serde_json::to_vec_pretty(&json!({ "tickets": rows }))
        .map_err(|error| error.to_string())?;
    atomic_write(&tickets_path(&project), &bytes)?;
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("chore: update workbench tickets");
    let revision = commit(&project.workspace, message)?;
    Ok(json!({ "tickets": rows, "revision": revision }))
}

pub fn ticket_update(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    check_base(
        &project.workspace,
        object.get("base_revision").and_then(Value::as_str),
    )?;
    let id = require_string(object, "id")?.to_string();
    let mut tickets = read_tickets(&project)?;
    let Some(position) = tickets.iter().position(|row| row["id"].as_str() == Some(&id)) else {
        return Err(format!("票据不存在：{id}"));
    };
    let done_ids: BTreeSet<String> = tickets
        .iter()
        .filter(|row| row["status"].as_str() == Some("done"))
        .filter_map(|row| row["id"].as_str().map(str::to_string))
        .collect();
    {
        let row = tickets[position]
            .as_object_mut()
            .ok_or_else(|| "票据记录不是对象".to_string())?;
        if let Some(status) = object.get("status").and_then(Value::as_str) {
            if !TICKET_STATUSES.contains(&status) {
                return Err(format!(
                    "status 必须是 {} 之一",
                    TICKET_STATUSES.join("/")
                ));
            }
            if matches!(status, "doing" | "done") {
                let missing: Vec<String> = row
                    .get("blocked_by")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|blocker| !done_ids.contains(*blocker))
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if !missing.is_empty() {
                    return Err(format!(
                        "票据 {id} 仍有未完成阻塞项：{}",
                        missing.join(", ")
                    ));
                }
            }
            row.insert("status".to_string(), json!(status));
        }
        if let Some(title) = object.get("title").and_then(Value::as_str) {
            row.insert("title".to_string(), json!(title));
        }
        if let Some(description) = object.get("description") {
            row.insert("description".to_string(), description.clone());
        }
        if let Some(blocked_by) = object.get("blocked_by") {
            let list = blocked_by
                .as_array()
                .cloned()
                .ok_or_else(|| "blocked_by 必须是数组".to_string())?;
            row.insert("blocked_by".to_string(), Value::Array(list));
        }
    }
    let rows = validate_tickets(&tickets)?;
    let bytes = serde_json::to_vec_pretty(&json!({ "tickets": rows }))
        .map_err(|error| error.to_string())?;
    atomic_write(&tickets_path(&project), &bytes)?;
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("chore: update ticket");
    let revision = commit(&project.workspace, message)?;
    Ok(json!({ "tickets": rows, "revision": revision }))
}

pub fn tickets_list(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let tickets = read_tickets(&project)?;
    let done: BTreeSet<String> = tickets
        .iter()
        .filter(|row| row["status"].as_str() == Some("done"))
        .filter_map(|row| row["id"].as_str().map(str::to_string))
        .collect();
    let rows: Vec<Value> = tickets
        .iter()
        .map(|row| {
            let blockers = row["blocked_by"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let ready = row["status"].as_str() == Some("todo")
                && blockers
                    .iter()
                    .filter_map(Value::as_str)
                    .all(|blocker| done.contains(blocker));
            let mut value = row.clone();
            value["ready"] = json!(ready);
            value
        })
        .collect();
    Ok(json!({
        "tickets": rows,
        "revision": current_revision(&project.workspace),
    }))
}

