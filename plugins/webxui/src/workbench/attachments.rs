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
