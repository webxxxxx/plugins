//! 工作台手动票据入口与票据详情投影：读写 deck tracker，不创建执行或 watcher。

use serde_json::{json, Value};

use super::store::{commit, current_revision, project, require_complex, require_string};
use super::tasks::Workbench;
use super::tracker;

fn ticket_of<'a>(tickets: &'a [Value], id: &str) -> Option<&'a Value> {
    tickets
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
}

fn requirement_id_of(object: &serde_json::Map<String, Value>) -> Option<String> {
    object
        .get("requirement_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// 开发 tab 手动新增实施票/bug：写入 deck tracker，不建独立存储。
pub fn create(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("ticket");
    if !matches!(kind, "ticket" | "bug") {
        return Err("kind 必须是 ticket 或 bug".to_string());
    }
    let title = require_string(object, "title")?.trim().to_string();
    let body = object
        .get("body")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let requirement_id = requirement_id_of(object);
    let effort = if let Some(id) = requirement_id.as_deref() {
        let rows = super::requirements::load_rows(&project)?;
        let row = rows
            .iter()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
            .ok_or_else(|| format!("需求不存在：{id}"))?;
        row.get("effort")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("需求尚未分配 deck effort：{id}"))?
    } else {
        format!("{}-unassigned", project.slug)
    };
    let snapshot =
        tracker::snapshot(workbench, &project).unwrap_or_else(|_| json!({"efforts": []}));
    if kind == "ticket" && tracker::spec_doc_for(&snapshot, &effort).is_none() {
        workbench.tracker.issue_create(json!({
            "workspace": project.workspace.to_string_lossy(),
            "effort": effort,
            "kind": "spec",
            "title": if effort.ends_with("-unassigned") { "未归属开发" } else { "需求规格" },
            "body": Value::Null,
        }))?;
    }
    let mut create = json!({
        "workspace": project.workspace.to_string_lossy(),
        "effort": effort,
        "kind": if kind == "bug" { "bug" } else { "spec-ticket" },
        "title": title,
    });
    if let Some(body) = body {
        create["body"] = json!(body);
    }
    if kind == "ticket" {
        create["parentKey"] = json!(format!("{effort}/spec"));
    }
    let created = workbench.tracker.issue_create(create)?;
    commit(
        &project.workspace,
        &format!(
            "chore: create {} {}",
            if kind == "bug" { "bug" } else { "ticket" },
            title
        ),
    )?;
    Ok(json!({
        "project_id": project.id,
        "kind": kind,
        "effort": effort,
        "requirement_id": requirement_id,
        "created": created,
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}

/// 读取单张票据详情：列表快照只带摘要，正文/评论等完整内容按需从 deck 取。
pub fn get(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let effort = super::requirements::scope_effort(&project, object)?;
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let mut ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))?;
    let detail = tracker::ticket_detail_for_effort(workbench, &project, &effort, &ticket_id)?;
    if let Some(body) = detail.get("body").and_then(Value::as_str) {
        ticket["description"] = json!(body);
        ticket["body"] = json!(body);
    }
    let comment_items = detail
        .get("comments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    ticket["comment_count"] = json!(detail
        .get("commentCount")
        .and_then(Value::as_u64)
        .unwrap_or(comment_items.len() as u64));
    ticket["comment_items"] = json!(comment_items);
    if let Some(row) = super::requirements::load_rows(&project)
        .unwrap_or_default()
        .into_iter()
        .find(|row| row.get("effort").and_then(Value::as_str) == Some(effort.as_str()))
    {
        if let Some(id) = row.get("id").and_then(Value::as_str) {
            ticket["requirement_id"] = json!(id);
            ticket["requirement_title"] = row
                .get("title")
                .cloned()
                .unwrap_or_else(|| json!(id));
        }
    }
    ticket["attachments"] =
        json!(super::attachments::issue_attachments(&project, &effort, &ticket_id));
    Ok(json!({
        "project_id": project.id,
        "ticket": ticket,
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}
