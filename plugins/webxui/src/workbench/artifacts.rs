//! 工件与票据文件（票 07）：`.scratch/<slug>/artifacts/<kind>.json` 与
//! `.scratch/<slug>/tickets.json`；每次写回一次变更集（修订 + git commit）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::flows::FlowHost;
use super::store::{
    atomic_write, check_base, commit, current_revision, now_ms, project, require_complex,
    require_string, scratch_dir, Project,
};
use crate::components::Paths;

pub const TICKET_STATUSES: [&str; 4] = ["todo", "doing", "blocked", "done"];

fn artifact_path(project: &Project, kind: &str) -> PathBuf {
    scratch_dir(project).join("artifacts").join(format!("{kind}.json"))
}

/// 工件之间的默认依赖图：下游依赖上游；上游内容变化会把已存在的下游标 stale。
fn default_depends_on(kind: &str) -> Vec<String> {
    match kind {
        "spec" => vec!["requirement".to_string()],
        "prototype" => vec!["requirement".to_string(), "spec".to_string()],
        "dev" => vec!["requirement".to_string(), "spec".to_string(), "prototype".to_string()],
        "release" => vec![
            "requirement".to_string(),
            "spec".to_string(),
            "prototype".to_string(),
            "dev".to_string(),
        ],
        _ => Vec::new(),
    }
}

fn artifact_files(project: &Project) -> Vec<(String, Value)> {
    let dir = scratch_dir(project).join("artifacts");
    let mut rows = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return rows;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(kind) = path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string) else {
            continue;
        };
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                rows.push((kind, value));
            }
        }
    }
    rows.sort_by(|left, right| left.0.cmp(&right.0));
    rows
}

fn depends_on_of(kind: &str, artifact: &Value) -> Vec<String> {
    artifact
        .get("depends_on")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .filter(|items: &Vec<String>| !items.is_empty())
        .unwrap_or_else(|| default_depends_on(kind))
}

fn write_artifact_value(project: &Project, kind: &str, artifact: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(artifact).map_err(|error| error.to_string())?;
    atomic_write(&artifact_path(project, kind), &bytes)
}

/// 按当前工件集合计算 `kind` 的下游（传递闭包，按 BFS 顺序）。
fn downstream_of(kind: &str, artifacts: &BTreeMap<String, Value>) -> Vec<String> {
    let mut edges_in: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (child, artifact) in artifacts {
        for parent in depends_on_of(child, artifact) {
            edges_in.entry(parent).or_default().push(child.clone());
        }
    }
    let mut seen = BTreeSet::new();
    let mut queue = std::collections::VecDeque::from([kind.to_string()]);
    let mut rows = Vec::new();
    while let Some(parent) = queue.pop_front() {
        if let Some(children) = edges_in.get(&parent) {
            for child in children {
                if seen.insert(child.clone()) {
                    rows.push(child.clone());
                    queue.push_back(child.clone());
                }
            }
        }
    }
    rows
}

/// 上游工件内容变化后，把已存在的下游工件标 stale（同一次 git 提交）。
fn mark_downstream_stale(project: &Project, kind: &str) -> Result<Vec<String>, String> {
    let artifacts: BTreeMap<String, Value> = artifact_files(project).into_iter().collect();
    let mut stale = Vec::new();
    for child in downstream_of(kind, &artifacts) {
        let Some(mut artifact) = artifacts.get(&child).cloned() else {
            continue;
        };
        artifact["stale"] = json!(true);
        let mut stale_by: Vec<String> = artifact
            .get("stale_by")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if !stale_by.iter().any(|item| item == kind) {
            stale_by.push(kind.to_string());
        }
        artifact["stale_by"] = json!(stale_by);
        artifact["stale_at_ms"] = json!(now_ms());
        write_artifact_value(project, &child, &artifact)?;
        stale.push(child);
    }
    Ok(stale)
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
    let previous = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let content_changed = previous
        .as_ref()
        .and_then(|artifact| artifact.get("content"))
        .is_none_or(|old| old != &content);
    let depends_on: Vec<String> = object
        .get("depends_on")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .filter(|items: &Vec<String>| !items.is_empty())
        .unwrap_or_else(|| default_depends_on(&kind));
    for dependency in &depends_on {
        validate_name(dependency, "depends_on")?;
    }
    let stored = json!({
        "kind": kind,
        "content": content,
        "depends_on": depends_on,
        "stale": false,
        "stale_by": [],
        "updated_at_ms": now_ms(),
    });
    write_artifact_value(&project, &kind, &stored)?;
    let mut stale = Vec::new();
    if content_changed {
        stale = mark_downstream_stale(&project, &kind)?;
    }
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("chore: update workbench artifact");
    let revision = commit(&project.workspace, &message)?;
    Ok(json!({ "artifact": stored, "stale_artifacts": stale, "revision": revision }))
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

/// 工件依赖图与影响清单（票 07/14）：节点带 stale 状态，可选 `kind` 返回
/// 该工件变化后受影响的下游清单。
pub fn graph(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let artifacts: BTreeMap<String, Value> = artifact_files(&project).into_iter().collect();
    let mut edges = Vec::new();
    let mut nodes = Vec::new();
    for (kind, artifact) in &artifacts {
        let depends_on = depends_on_of(kind, artifact);
        for parent in &depends_on {
            edges.push(json!({ "from": parent, "to": kind }));
        }
        nodes.push(json!({
            "kind": kind,
            "present": true,
            "stale": artifact.get("stale").and_then(Value::as_bool).unwrap_or(false),
            "stale_by": artifact.get("stale_by").cloned().unwrap_or(json!([])),
            "depends_on": depends_on,
            "downstream": downstream_of(kind, &artifacts),
        }));
    }
    let mut output = json!({
        "artifacts": nodes,
        "edges": edges,
        "revision": current_revision(&project.workspace),
    });
    if let Some(kind) = object.get("kind").and_then(Value::as_str).filter(|kind| !kind.is_empty()) {
        validate_name(kind, "kind")?;
        let downstream = downstream_of(kind, &artifacts);
        let stale_downstream: Vec<String> = downstream
            .iter()
            .filter(|child| {
                artifacts
                    .get(*child)
                    .and_then(|artifact| artifact.get("stale"))
                    .and_then(Value::as_bool)
                    == Some(true)
            })
            .cloned()
            .collect();
        output["impact"] = json!({
            "kind": kind,
            "downstream": downstream,
            "stale_downstream": stale_downstream,
        });
    }
    Ok(output)
}

fn stage_for_kind(kind: &str) -> &'static str {
    match kind {
        "prototype" => "prototype",
        "dev" | "tickets" => "development",
        "release" => "release",
        // requirement 与 spec 都属于需求阶段（需求拆解同时产出规格/票据）。
        _ => "requirement",
    }
}

fn stage_rank(stage: &str) -> u8 {
    match stage {
        "requirement" => 0,
        "prototype" => 1,
        "development" => 2,
        "release" => 3,
        _ => 0,
    }
}

/// 过期对账：按 stale 工件的最早受影响阶段取消同项目活跃 run，并从
/// `start_stage` 起一条新根 run（`restart=false` 时只取消不重启）。
pub fn reconcile(host: &dyn FlowHost, paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let restart = object.get("restart").and_then(Value::as_bool).unwrap_or(true);
    let artifacts: BTreeMap<String, Value> = artifact_files(&project).into_iter().collect();
    let stale_rows: Vec<Value> = artifacts
        .iter()
        .filter(|(_, artifact)| {
            artifact.get("stale").and_then(Value::as_bool).unwrap_or(false)
        })
        .map(|(kind, artifact)| {
            json!({
                "kind": kind,
                "stale_by": artifact.get("stale_by").cloned().unwrap_or(json!([])),
            })
        })
        .collect();
    if stale_rows.is_empty() {
        return Ok(json!({
            "project_id": project.id,
            "reconciled": false,
            "stale": [],
            "cancelled": [],
            "started": null,
        }));
    }
    let mut stages: Vec<String> = Vec::new();
    for row in &stale_rows {
        if let Some(kind) = row.get("kind").and_then(Value::as_str) {
            stages.push(stage_for_kind(kind).to_string());
        }
        for parent in row
            .get("stale_by")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            stages.push(stage_for_kind(parent).to_string());
        }
    }
    stages.sort_by_key(|stage| stage_rank(stage));
    let start_stage = stages
        .first()
        .cloned()
        .unwrap_or_else(|| "requirement".to_string());
    let listed = host.list_runs(json!({
        "flow": "webxui.workbench.pipeline",
        "limit": 1000,
    }))?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let mut cancelled = Vec::new();
    for run in runs {
        let status = run.get("status").and_then(Value::as_str).unwrap_or("");
        if !matches!(status, "queued" | "running" | "paused") {
            continue;
        }
        let Some(run_id) = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let full = host.get_run(json!({ "id": run_id }))?;
        let input = full.get("input").cloned().unwrap_or(Value::Null);
        if input.get("project_id").and_then(Value::as_str) != Some(project.id.as_str()) {
            continue;
        }
        let outcome = host.cancel_run(json!({
            "id": run_id,
            "reason": format!("artifact stale: {}", start_stage),
        }))?;
        cancelled.push(json!({ "id": run_id, "result": outcome }));
    }
    let started = if restart {
        Some(host.start_run(json!({
            "flow": "webxui.workbench.pipeline",
            "input": {
                "project_id": project.id,
                "start_stage": start_stage,
                "reason": "artifact_stale",
                "stale": stale_rows,
            },
        }))?)
    } else {
        None
    };
    Ok(json!({
        "project_id": project.id,
        "reconciled": true,
        "stale": stale_rows,
        "start_stage": start_stage,
        "cancelled": cancelled,
        "started": started,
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

