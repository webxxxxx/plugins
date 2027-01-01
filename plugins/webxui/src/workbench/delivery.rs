//! WebXUI 全链路交付 flow 的入口与阶段硬产物检查（ADR-0190）。
//!
//! flow 负责阶段顺序、durable activity 与 Request；这里只做领域入口和只读校验，
//! 不创建旧 execution、Decision 或 watcher 状态。

use serde_json::{json, Value};

use super::flows::FlowHost;
use super::requirements;
use super::store::{current_revision, project, require_complex, require_string, Project};
use super::tasks::Workbench;
use super::tracker;

pub const DELIVERY_FLOW_ID: &str = "webxui.workbench.delivery";

fn listed_runs(host: &dyn FlowHost) -> Result<Vec<Value>, String> {
    let listed = host.list_runs(json!({
        "flow": DELIVERY_FLOW_ID,
        "limit": 1000,
    }))?;
    Ok(listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default())
}

fn active_run(
    host: &dyn FlowHost,
    project_id: &str,
    requirement_id: &str,
) -> Result<Option<Value>, String> {
    for run in listed_runs(host)? {
        let status = run.get("status").and_then(Value::as_str).unwrap_or("");
        if !matches!(status, "queued" | "running" | "paused" | "parked") {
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
        if input.get("project_id").and_then(Value::as_str) == Some(project_id)
            && input.get("requirement_id").and_then(Value::as_str) == Some(requirement_id)
        {
            return Ok(Some(full));
        }
    }
    Ok(None)
}

/// 启动（或幂等重试）一条需求的全链路 flow；已有活跃 run 时返回该 run。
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
    let requirement_id = require_string(object, "requirement_id")?.to_string();
    let rows = requirements::load_rows(&project)?;
    if !rows
        .iter()
        .any(|row| row.get("id").and_then(Value::as_str) == Some(requirement_id.as_str()))
    {
        return Err(format!("需求不存在：{requirement_id}"));
    }
    if let Some(dir) = workbench.flows_dir() {
        super::flows::sync_directory_with_limit(host, &dir, workbench.max_model_steps())
            .map_err(|error| format!("工作台 flow 同步失败，未启动全链路流程：{error}"))?;
    }
    if let Some(run) = active_run(host, &project.id, &requirement_id)? {
        return Ok(json!({
            "project_id": project.id,
            "requirement_id": requirement_id,
            "started": false,
            "reason": "active_run",
            "run": run,
        }));
    }
    let effort = requirements::assign_effort(paths, &project, &requirement_id)?;
    let reason = object
        .get("reason")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("delivery_start");
    let run = host.start_run(json!({
        "flow": DELIVERY_FLOW_ID,
        "input": {
            "project_id": project.id,
            "requirement_id": requirement_id,
            "effort": effort,
            "workspace": project.workspace.to_string_lossy(),
            "reason": reason,
            "skip_review": project.skip_review,
        },
    }))?;
    let requirement = requirements::get(
        workbench,
        host,
        &json!({
            "project_id": project.id,
            "requirement_id": requirement_id,
        }),
    )?;
    Ok(json!({
        "project_id": project.id,
        "requirement_id": requirement_id,
        "requirement": requirement["requirement"].clone(),
        "effort": effort,
        "run": run,
        "started": true,
        "retry": rows
            .iter()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(requirement_id.as_str()))
            .and_then(|row| row.get("effort"))
            .is_some_and(|value| value.as_str().is_some_and(|text| !text.trim().is_empty())),
    }))
}

fn require_spec(snapshot: &Value, effort: &str, stage: &str) -> Result<(), String> {
    if tracker::spec_doc_for(snapshot, effort).is_none() {
        return Err(format!(
            "{stage} 阶段缺少 deck spec：请先完成 .scratch/{effort}/spec.md"
        ));
    }
    Ok(())
}

fn require_tickets(
    workbench: &Workbench,
    project: &Project,
    effort: &str,
    stage: &str,
) -> Result<(usize, usize), String> {
    let tickets = tracker::ticket_rows_for_effort(workbench, project, effort)?;
    if tickets.is_empty() {
        return Err(format!("{stage} 阶段还没有 deck 实施票"));
    }
    let done = tickets
        .iter()
        .filter(|ticket| ticket.get("status").and_then(Value::as_str) == Some("done"))
        .count();
    Ok((tickets.len(), done))
}

/// flow 任务节点读取的阶段硬产物检查；不读取旧 execution/Decision/watcher。
pub fn check(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let effort = requirements::scope_effort(&project, object)?;
    let stage = require_string(object, "stage")?;
    let snapshot = tracker::snapshot(workbench, &project)?;
    let revision = current_revision(&project.workspace);
    match stage {
        "requirement" => {
            if let Some(id) = object.get("requirement_id").and_then(Value::as_str) {
                let rows = requirements::load_rows(&project)?;
                if !rows.iter().any(|row| row.get("id").and_then(Value::as_str) == Some(id)) {
                    return Err(format!("需求不存在：{id}"));
                }
            }
            require_spec(&snapshot, &effort, "需求")?;
            Ok(json!({
                "ok": true,
                "stage": "requirement",
                "effort": effort,
                "artifacts": ["spec"],
                "map_present": tracker::map_doc_for(&snapshot, &effort).is_some(),
                "revision": revision,
                "tracker": "deck",
            }))
        }
        "prototype" => {
            let pages = super::source_baseline::pages(&project.workspace)?;
            if pages.is_empty() {
                return Err(
                    "webxui/pages 里没有 Svelte 页面；原型阶段需要写 webxui/pages/*.svelte"
                        .to_string(),
                );
            }
            let invalid = crate::svelte_components::invalid_components(&project.workspace)?;
            if !invalid.is_empty() {
                return Err(format!(
                    "组件清单校验失败：{} 个组件缺少或非法 component.json",
                    invalid.len()
                ));
            }
            Ok(json!({
                "ok": true,
                "stage": "prototype",
                "pages": pages.len(),
                "revision": revision,
            }))
        }
        "tickets" => {
            require_spec(&snapshot, &effort, "拆票")?;
            let (total, done) = require_tickets(workbench, &project, &effort, "拆票")?;
            if total == done {
                return Err("拆票阶段没有可开发的未完成实施票".to_string());
            }
            Ok(json!({
                "ok": true,
                "stage": "tickets",
                "tickets": {"total": total, "open": total - done},
                "revision": revision,
                "tracker": "deck",
            }))
        }
        "development" | "quality" => {
            require_spec(&snapshot, &effort, stage)?;
            let (total, done) = require_tickets(workbench, &project, &effort, stage)?;
            if done != total {
                return Err(format!(
                    "{stage} 阶段仍有 {} 张实施票未完成",
                    total - done
                ));
            }
            Ok(json!({
                "ok": true,
                "stage": stage,
                "tickets": {"total": total, "done": done},
                "revision": revision,
                "tracker": "deck",
            }))
        }
        other => Err(format!(
            "stage 必须是 requirement/prototype/tickets/development/quality，收到 {other}"
        )),
    }
}
