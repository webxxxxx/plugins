//! 需求/bug/票据附件：文件落在工作区 `.scratch/<slug>/attachments/`。
//! 需求附件元数据挂在 requirement 记录；issue 附件元数据按 effort/ticket 记在
//! `.workbench/issue-attachments.json`，bug 仍以 deck issue 身份作为归属。

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::store::{
    atomic_write, commit, current_revision, project, require_complex, require_string, Project,
};
use super::tasks::Workbench;
use super::tracker;
use crate::components::Paths;

fn issue_index_path(project: &Project) -> PathBuf {
    project
        .workspace
        .join(".workbench")
        .join("issue-attachments.json")
}

fn load_issue_index(project: &Project) -> JsonMap {
    let path = issue_index_path(project);
    fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

type JsonMap = serde_json::Map<String, Value>;

fn save_issue_index(project: &Project, index: &JsonMap) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&Value::Object(index.clone()))
        .map_err(|error| error.to_string())?;
    atomic_write(&issue_index_path(project), &bytes)
}

fn index_key(effort: &str, ticket_id: &str) -> String {
    format!("{effort}/{ticket_id}")
}

/// 用 index + path 定位附件；列表已变化时拒绝，避免按旧位置删错。
pub(super) fn attachment_index(rows: &[Value], arguments: &Value) -> Result<usize, String> {
    let path = arguments
        .as_object()
        .and_then(|object| object.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(raw) = arguments
        .as_object()
        .and_then(|object| object.get("index"))
    {
        let index = raw
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| "附件 index 必须是非负整数".to_string())?;
        let row = rows
            .get(index)
            .ok_or_else(|| "附件不存在；请刷新后重试".to_string())?;
        if let Some(path) = path {
            if row.get("path").and_then(Value::as_str) != Some(path) {
                return Err("附件列表已变化，请刷新后重试".to_string());
            }
        }
        return Ok(index);
    }
    let path = path.ok_or_else(|| "需要附件 path 或 index".to_string())?;
    rows.iter()
        .position(|row| row.get("path").and_then(Value::as_str) == Some(path))
        .ok_or_else(|| "附件不存在；请刷新后重试".to_string())
}

fn attachment_file_referenced(project: &Project, relative: &str) -> bool {
    let requirement_path = project
        .workspace
        .join(".workbench")
        .join("requirements.json");
    if let Ok(bytes) = fs::read(&requirement_path) {
        if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
            let referenced = value
                .get("requirements")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .flat_map(|row| {
                    row.get("attachments")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                })
                .any(|row| row.get("path").and_then(Value::as_str) == Some(relative));
            if referenced {
                return true;
            }
        }
    }
    if load_issue_index(project)
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .any(|row| row.get("path").and_then(Value::as_str) == Some(relative))
    {
        return true;
    }
    let artifacts = project
        .workspace
        .join(".scratch")
        .join(&project.slug)
        .join("artifacts");
    if let Ok(entries) = fs::read_dir(&artifacts) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else { continue };
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            if value
                .get("content")
                .and_then(|content| content.get("attachments"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|row| row.get("path").and_then(Value::as_str) == Some(relative))
            {
                return true;
            }
        }
    }
    false
}

/// 删除不再被需求、票据或工件引用的附件文件；只允许项目附件目录内。
pub(super) fn remove_unreferenced_file(project: &Project, relative: &str) {
    let prefix = format!(".scratch/{}/attachments/", project.slug);
    if !relative.starts_with(&prefix) || relative.contains("..") {
        return;
    }
    if attachment_file_referenced(project, relative) {
        return;
    }
    let _ = fs::remove_file(project.workspace.join(relative));
}

pub(super) fn issue_attachments(project: &Project, effort: &str, ticket_id: &str) -> Vec<Value> {
    load_issue_index(project)
        .get(&index_key(effort, ticket_id))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// 给开发 tab 的 bug/实施票挂附件：附件元数据跟随 deck issue（effort + ticket）。
pub fn work_item_attach(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let effort = super::requirements::scope_effort(&project, object)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let snapshot = tracker::snapshot(workbench, &project)?;
    let exists = snapshot
        .get("efforts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| row.get("slug").and_then(Value::as_str) == Some(effort.as_str()))
        .and_then(|row| row.get("issues"))
        .and_then(Value::as_array)
        .is_some_and(|issues| {
            issues.iter().any(|issue| {
                issue.get("number").and_then(Value::as_u64).map(|n| n.to_string())
                    == Some(ticket_id.clone())
                    || issue.get("id").and_then(Value::as_str) == Some(ticket_id.as_str())
            })
        });
    if !exists {
        return Err(format!("deck tracker 里找不到票据：{effort}/{ticket_id}"));
    }
    let attached = super::artifacts::artifact_attach(
        paths,
        &json!({
            "project_id": project.id,
            "kind": "issue",
            "name": require_string(object, "name")?,
            "mime": object.get("mime").and_then(Value::as_str),
            "blob": object.get("blob").cloned().unwrap_or(Value::Null),
        }),
    )?;
    let attachment = attached["attachment"].clone();
    let mut index = load_issue_index(&project);
    let key = index_key(&effort, &ticket_id);
    let mut rows = index
        .get(&key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.push(attachment.clone());
    index.insert(key, json!(rows));
    save_issue_index(&project, &index)?;
    commit(
        &project.workspace,
        &format!("chore: attach file to {ticket_id}"),
    )?;
    Ok(json!({
        "project_id": project.id,
        "effort": effort,
        "ticket_id": ticket_id,
        "attachment": attachment,
        "attachments": issue_attachments(&project, &effort, &ticket_id),
        "revision": current_revision(&project.workspace),
    }))
}

/// 删除 bug/实施票附件：移除 issue 附件索引里的引用，无其他引用时删文件。
pub fn work_item_remove_attachment(
    workbench: &Workbench,
    arguments: &Value,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let effort = super::requirements::scope_effort(&project, object)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let key = index_key(&effort, &ticket_id);
    let mut index = load_issue_index(&project);
    let rows = index
        .get(&key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if rows.is_empty() {
        return Err(format!("票据还没有附件：{ticket_id}"));
    }
    let at = attachment_index(&rows, arguments)?;
    let mut remaining = rows;
    let removed = remaining.remove(at);
    if remaining.is_empty() {
        index.remove(&key);
    } else {
        index.insert(key, json!(remaining));
    }
    save_issue_index(&project, &index)?;
    if let Some(path) = removed.get("path").and_then(Value::as_str) {
        remove_unreferenced_file(&project, path);
    }
    commit(
        &project.workspace,
        &format!("chore: remove attachment from {ticket_id}"),
    )?;
    Ok(json!({
        "project_id": project.id,
        "effort": effort,
        "ticket_id": ticket_id,
        "removed": removed,
        "attachments": remaining,
        "revision": current_revision(&project.workspace),
    }))
}

/// 校验并解析一个可查看的附件相对路径：只允许项目 `.scratch/<slug>/attachments/` 下。
pub fn view_file(paths: &Paths, arguments: &Value) -> Result<(PathBuf, String, String), String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let relative = require_string(object, "path")?.replace('\\', "/");
    let prefix = format!(".scratch/{}/attachments/", project.slug);
    if !relative.starts_with(&prefix) || relative.contains("..") {
        return Err("附件路径不在允许的项目附件目录内".to_string());
    }
    let file = project.workspace.join(&relative);
    if !file.is_file() {
        return Err(format!("附件不存在：{relative}"));
    }
    let name = file
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("attachment")
        .to_string();
    let mime = super::artifacts::attachment_mime(&name, None);
    Ok((file, mime, name))
}
