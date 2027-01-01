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

/// Agent 托管的 `managed_turn` 只把 workspace 解析到已登记项目；旧 pipeline 在
/// 创建会话前登记项目，新链路在真正启动 run 前补上同一幂等登记。
fn ensure_agent_project(workbench: &Workbench, project: &Project) -> Result<(), String> {
    let opened = workbench
        .agent
        .call(
            "project_open",
            json!({ "path": project.workspace.to_string_lossy() }),
        )
        .map_err(|error| format!("Agent 项目登记失败，未启动全链路流程：{error}"))?;
    if opened
        .get("project")
        .and_then(|project| project.get("name"))
        .and_then(Value::as_str)
        .is_none()
    {
        return Err(format!(
            "agent.project_open 没有返回项目名，未启动全链路流程：{opened}"
        ));
    }
    Ok(())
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
        super::flows::sync_directory(host, &dir)
            .map_err(|error| format!("工作台 flow 同步失败，未启动全链路流程：{error}"))?;
    }
    if let Some(run) = super::flows::find_active_run(
        host,
        DELIVERY_FLOW_ID,
        &project.id,
        Some(requirement_id.as_str()),
    )? {
        return Ok(json!({
            "project_id": project.id,
            "requirement_id": requirement_id,
            "started": false,
            "reason": "active_run",
            "run": run,
        }));
    }
    requirements::ensure_startable(workbench, host, &project, &requirement_id)?;
    ensure_agent_project(workbench, &project)?;
    let effort = requirements::assign_effort(paths, &project, &requirement_id)?;
    let run = host.start_run(json!({
        "flow": DELIVERY_FLOW_ID,
        "input": {
            "project_id": project.id,
            "requirement_id": requirement_id,
            "effort": effort,
            "workspace": project.workspace.to_string_lossy(),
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
                if !rows
                    .iter()
                    .any(|row| row.get("id").and_then(Value::as_str) == Some(id))
                {
                    return Err(format!("需求不存在：{id}"));
                }
            }
            if tracker::map_doc_for(&snapshot, &effort).is_none() {
                return Err(format!(
                    "需求阶段缺少 deck map：请先完成 .scratch/{effort}/map.md"
                ));
            }
            require_spec(&snapshot, &effort, "需求")?;
            Ok(json!({
                "ok": true,
                "stage": "requirement",
                "effort": effort,
                "artifacts": ["map", "spec"],
                "map_present": true,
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
        "development" => {
            require_spec(&snapshot, &effort, stage)?;
            let (total, done) = require_tickets(workbench, &project, &effort, stage)?;
            if done != total {
                return Err(format!("{stage} 阶段仍有 {} 张实施票未完成", total - done));
            }
            Ok(json!({
                "ok": true,
                "stage": stage,
                "tickets": {"total": total, "done": done},
                "revision": revision,
                "tracker": "deck",
            }))
        }
        "quality" => {
            require_spec(&snapshot, &effort, stage)?;
            let (total, done) = require_tickets(workbench, &project, &effort, stage)?;
            if done != total {
                return Err(format!("{stage} 阶段仍有 {} 张实施票未完成", total - done));
            }
            if !super::worktree::worktree_clean(&project.workspace)? {
                return Err("质量阶段结束前需要提交全部改动：主工作区仍有未提交文件".to_string());
            }
            Ok(json!({
                "ok": true,
                "stage": stage,
                "tickets": {"total": total, "done": done},
                "workspace_clean": true,
                "revision": revision,
                "tracker": "deck",
            }))
        }
        other => Err(format!(
            "stage 必须是 requirement/prototype/tickets/development/quality，收到 {other}"
        )),
    }
}
