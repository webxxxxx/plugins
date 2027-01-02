//! 单缺陷直接实施入口与 flow id。
//!
//! 需求级交付仍由 `webxui.workbench.delivery` 驱动；这里只处理一条
//! `kind=bug` 的票据，不读取关联需求状态，也不创建旧 execution/Decision。

use serde_json::{json, Value};

use super::flows;
use super::requirements;
use super::store::{project, require_complex, require_string};
use super::tasks::Workbench;
use super::tracker;
use super::FlowHost;

pub const BUGFIX_FLOW_ID: &str = "webxui.workbench.bugfix";

fn same_ticket(run: &Value, effort: &str, ticket_id: &str) -> bool {
    let Some(input) = run.get("input") else {
        return false;
    };
    input.get("effort").and_then(Value::as_str) == Some(effort)
        && input.get("ticket_id").and_then(Value::as_str) == Some(ticket_id)
}

fn response(
    started: bool,
    reason: Option<&str>,
    run: Option<Value>,
    project_id: &str,
    effort: &str,
    ticket_id: &str,
    requirement_id: &str,
) -> Value {
    let mut value = json!({
        "started": started,
        "flow": BUGFIX_FLOW_ID,
        "project_id": project_id,
        "effort": effort,
        "ticket_id": ticket_id,
        "requirement_id": requirement_id,
    });
    if let Some(reason) = reason {
        value["reason"] = json!(reason);
    }
    if let Some(run) = run {
        value["run"] = run;
    }
    value
}

/// 启动（或幂等重试）一条缺陷的直接实施 flow。
pub fn start(
    workbench: &Workbench,
    host: &dyn FlowHost,
    arguments: &Value,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.trim().to_string();
    let effort = require_string(object, "effort")?.trim().to_string();

    let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let ticket = tickets
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(ticket_id.as_str()))
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))?;
    if ticket.get("kind").and_then(Value::as_str) != Some("bug") {
        return Err(format!("只有缺陷票可以走缺陷实施：#{ticket_id}"));
    }
    let status = ticket
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if status == "done" {
        return Err(format!("缺陷 #{ticket_id} 已完成，无需实施"));
    }
    let open_blockers: Vec<String> = ticket
        .get("blocked_by")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|dependency| {
                    tickets
                        .iter()
                        .find(|row| {
                            row.get("id").and_then(Value::as_str) == Some(*dependency)
                        })
                        .is_some_and(|row| {
                            row.get("status").and_then(Value::as_str) != Some("done")
                        })
                })
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if !open_blockers.is_empty() {
        return Err(format!(
            "缺陷 #{ticket_id} 被未完成票据阻塞：{}",
            open_blockers.join("、")
        ));
    }
    let ticket_title = ticket
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(ticket_id.as_str())
        .to_string();
    let requirement_id = requirements::load_rows(&project)?
        .into_iter()
        .find(|row| row.get("effort").and_then(Value::as_str) == Some(effort.as_str()))
        .and_then(|row| row.get("id").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();

    if let Some(dir) = workbench.flows_dir() {
        flows::sync_directory(host, &dir)
            .map_err(|error| format!("工作台 flow 同步失败，未启动缺陷实施流程：{error}"))?;
    }
    if let Some(run) =
        flows::find_active_run(host, super::delivery::DELIVERY_FLOW_ID, &project.id, None)?
    {
        return Ok(response(
            false,
            Some("active_delivery_run"),
            Some(run),
            &project.id,
            &effort,
            &ticket_id,
            &requirement_id,
        ));
    }
    let active = flows::active_runs_for_project(host, BUGFIX_FLOW_ID, &project.id)?;
    if let Some(run) = active
        .iter()
        .find(|run| same_ticket(run, &effort, &ticket_id))
    {
        return Ok(response(
            false,
            Some("active_run"),
            Some(run.clone()),
            &project.id,
            &effort,
            &ticket_id,
            &requirement_id,
        ));
    }
    if let Some(run) = active.first() {
        return Ok(response(
            false,
            Some("project_busy"),
            Some(run.clone()),
            &project.id,
            &effort,
            &ticket_id,
            &requirement_id,
        ));
    }

    super::delivery::ensure_agent_project_for(workbench, &project, "缺陷实施流程")?;
    let run = host.start_run(json!({
        "flow": BUGFIX_FLOW_ID,
        "input": {
            "project_id": project.id,
            "requirement_id": requirement_id,
            "effort": effort,
            "workspace": project.workspace.to_string_lossy(),
            "ticket_id": ticket_id,
            "ticket_title": ticket_title,
        },
    }))?;
    Ok(response(
        true,
        None,
        Some(run),
        &project.id,
        &effort,
        &ticket_id,
        &requirement_id,
    ))
}
