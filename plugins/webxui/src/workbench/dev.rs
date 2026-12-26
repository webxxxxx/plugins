//! 开发阶段与验证（票 12）：票据驱动、blockers-first、一票一会话、TDD 提示、
//! 完成条件与失败 Decision。
//!
//! 验证结果由调用方（flow/开发执行）给出 `{build_ok, tests_ok}`；本票不直接
//! 调 template.build（宿主构建接线在票 13/端到端补齐，见 ADR）。

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use super::agent;
use super::artifacts;
use super::decisions;
use super::store::{now_ms, project, require_complex, require_string, Project};
use super::tasks::Workbench;
use crate::components::Paths;

fn ticket_of<'a>(tickets: &'a [Value], id: &str) -> Option<&'a Value> {
    tickets.iter().find(|row| row.get("id").and_then(Value::as_str) == Some(id))
}

fn done_ids(tickets: &[Value]) -> std::collections::BTreeSet<String> {
    tickets
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) == Some("done"))
        .filter_map(|row| row.get("id").and_then(Value::as_str).map(str::to_string))
        .collect()
}

fn is_ready(ticket: &Value, done: &std::collections::BTreeSet<String>) -> bool {
    ticket.get("status").and_then(Value::as_str) == Some("todo")
        && ticket
            .get("blocked_by")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .all(|blocker| done.contains(blocker))
            })
            .unwrap_or(true)
}

fn dev_prompt(project: &Project, ticket: &Value) -> String {
    let id = ticket.get("id").and_then(Value::as_str).unwrap_or("");
    let title = ticket.get("title").and_then(Value::as_str).unwrap_or("");
    let description = ticket
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("（无额外描述）");
    format!(
        "你在 WebXUI 交付工作台的开发阶段。\n工作区：{}\n当前票据：{id} {title}\n说明：{description}\n\n要求：\n1. 先写/运行会失败的测试，再实现到测试通过（TDD）；\n2. 只改当前票据范围内的文件，保持工作区干净可提交；\n3. 不要修改需求/规格/原型工件，不要自行结票（由工作台按验收更新票据）；\n4. 完成后在回复里给出验证命令与结果摘要。",
        project.workspace.display()
    )
}

fn git_dirty(workspace: &Path) -> bool {
    if !workspace.join(".git").is_dir() {
        return false;
    }
    let mut command = std::process::Command::new("git");
    command
        .args(["status", "--porcelain"])
        .current_dir(workspace)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .output()
        .map(|output| output.status.success() && !output.stdout.is_empty())
        .unwrap_or(false)
}

pub fn next_ticket(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let project = project(
        paths,
        require_string(
            arguments
                .as_object()
                .ok_or_else(|| "arguments must be a JSON object".to_string())?,
            "project_id",
        )?,
    )?;
    require_complex(&project)?;
    let listed = artifacts::tickets_list(paths, &json!({ "project_id": project.id }))?;
    let tickets = listed["tickets"].as_array().cloned().unwrap_or_default();
    let done = done_ids(&tickets);
    let next = tickets
        .iter()
        .find(|ticket| is_ready(ticket, &done))
        .cloned()
        .unwrap_or(Value::Null);
    Ok(json!({
        "project_id": project.id,
        "ticket": next,
        "done": done.len(),
        "total": tickets.len(),
        "revision": listed["revision"],
    }))
}

pub fn ticket_start(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let listed = artifacts::tickets_list(paths, &json!({ "project_id": project.id }))?;
    let tickets = listed["tickets"].as_array().cloned().unwrap_or_default();
    let ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("票据不存在：{ticket_id}"))?;
    match ticket.get("status").and_then(Value::as_str).unwrap_or("") {
        "todo" | "doing" => {}
        other => return Err(format!("票据 {ticket_id} 当前状态是 {other}，不能开始开发")),
    }
    let done = done_ids(&tickets);
    if ticket.get("status").and_then(Value::as_str) == Some("todo") && !is_ready(&ticket, &done) {
        return Err(format!("票据 {ticket_id} 还有未完成阻塞项，不能开始"));
    }
    // 以票据 id + 当前工作区修订作为幂等键：同一修订重复 start 复用执行记录。
    let idempotency_key = format!("dev:{}:{}", ticket_id, listed["revision"].as_str().unwrap_or(""));
    let execution = agent::execution_open(
        workbench,
        &json!({
            "project_id": project.id,
            "stage": "development",
            "ticket_id": ticket_id,
            "purpose": ticket.get("title").cloned().unwrap_or(Value::Null),
            "idempotency_key": idempotency_key
        }),
    )?;
    if ticket.get("status").and_then(Value::as_str) != Some("doing") {
        artifacts::ticket_update(
            paths,
            &json!({
                "project_id": project.id,
                "id": ticket_id,
                "status": "doing",
                "message": format!("chore: start ticket {ticket_id}")
            }),
        )?;
    }
    Ok(json!({
        "project_id": project.id,
        "ticket": ticket,
        "execution": execution["execution"],
        "execution_created": execution["created"],
        "prompt": dev_prompt(&project, &ticket),
        "agent_call_hint": {
            "capability": "chat",
            "arguments": {
                "session_id": execution["execution"]["session_id"],
                "prompt": dev_prompt(&project, &ticket)
            }
        }
    }))
}

pub fn ticket_complete(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let verification = object
        .get("verification")
        .and_then(Value::as_object)
        .ok_or_else(|| "wb_dev_ticket_complete 需要 verification 对象".to_string())?;
    let build_ok = verification.get("build_ok").and_then(Value::as_bool).unwrap_or(false);
    let tests_ok = verification.get("tests_ok").and_then(Value::as_bool).unwrap_or(false);
    if !build_ok || !tests_ok {
        return Err(format!(
            "票据 {ticket_id} 验证未通过：build_ok={build_ok}, tests_ok={tests_ok}"
        ));
    }
    if git_dirty(&project.workspace) {
        return Err(format!(
            "工作区还有未提交改动，先提交变更集再结票（票据 {ticket_id}）"
        ));
    }
    let listed = artifacts::tickets_list(paths, &json!({ "project_id": project.id }))?;
    let tickets = listed["tickets"].as_array().cloned().unwrap_or_default();
    let ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("票据不存在：{ticket_id}"))?;
    if ticket.get("status").and_then(Value::as_str) != Some("doing") {
        return Err(format!(
            "票据 {ticket_id} 不在 doing 状态，不能直接结票（当前 {}）",
            ticket.get("status").and_then(Value::as_str).unwrap_or("?")
        ));
    }
    let updated = artifacts::ticket_update(
        paths,
        &json!({
            "project_id": project.id,
            "id": ticket_id,
            "status": "done",
            "description": {
                "title": ticket.get("title"),
                "verification": verification,
                "completed_at_ms": now_ms(),
            },
            "message": format!("chore: complete ticket {ticket_id}")
        }),
    )?;
    let mut execution_updated = Value::Null;
    if let Some(execution_id) = object
        .get("execution_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        let mut record = agent::load_execution(paths, execution_id)?;
        record["status"] = json!("completed");
        record["verification"] = Value::Object(verification.clone());
        record["completed_at_ms"] = json!(now_ms());
        record["updated_at_ms"] = json!(now_ms());
        agent::save_execution(paths, execution_id, &record)?;
        execution_updated = record;
    }
    let progress = super::progress::progress_get(paths, &json!({ "project_id": project.id }))?;
    Ok(json!({
        "project_id": project.id,
        "ticket": ticket_id,
        "revision": updated["revision"],
        "execution": execution_updated,
        "progress": progress,
    }))
}

pub fn ticket_fail(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let reason = require_string(object, "reason")?.to_string();
    let listed = artifacts::tickets_list(paths, &json!({ "project_id": project.id }))?;
    let tickets = listed["tickets"].as_array().cloned().unwrap_or_default();
    let ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("票据不存在：{ticket_id}"))?;
    if ticket.get("status").and_then(Value::as_str) == Some("done") {
        return Err(format!("票据 {ticket_id} 已完成，不能标记失败"));
    }
    artifacts::ticket_update(
        paths,
        &json!({
            "project_id": project.id,
            "id": ticket_id,
            "status": "blocked",
            "message": format!("chore: fail ticket {ticket_id}")
        }),
    )?;
    let execution_id = object
        .get("execution_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let session_id = match execution_id {
        Some(execution_id) => {
            let mut record = agent::load_execution(paths, execution_id)?;
            record["status"] = json!("failed");
            record["error"] = json!(reason);
            record["updated_at_ms"] = json!(now_ms());
            agent::save_execution(paths, execution_id, &record)?;
            record.get("session_id").cloned().unwrap_or(Value::Null)
        }
        None => Value::Null,
    };
    let opened = decisions::open(
        paths,
        &json!({
            "project_id": project.id,
            "question": format!("票据 {ticket_id} 失败：如何处理？原因：{reason}"),
            "options": [
                {"id": "retry", "label": "重试当前票据"},
                {"id": "ai", "label": "交给 AI 分析/修复后重试"},
                {"id": "back", "label": "退回上一阶段"},
                {"id": "cancel", "label": "取消"}
            ],
            "allow_free_text": true,
            "resolver": {"kind": "human", "auto": false},
            "source": "agent.failure",
            "ticket_id": ticket_id,
            "session_id": session_id,
            "stage": "development",
            "question_reason": reason
        }),
    )?;
    Ok(json!({
        "project_id": project.id,
        "ticket": ticket_id,
        "status": "blocked",
        "decision": opened["decision"],
        "revision": opened["revision"],
    }))
}

/// 阶段门禁检查：在进入人类门/编辑等待前校验工作区事实（工件/票据/原型 pages）。
pub fn stage_check(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let stage = require_string(object, "stage")?.to_string();
    match stage.as_str() {
        "requirement" => {
            for kind in ["requirement", "spec"] {
                artifacts::artifact_get(
                    paths,
                    &json!({ "project_id": project.id, "kind": kind }),
                )?;
            }
            let listed = artifacts::tickets_list(paths, &json!({ "project_id": project.id }))?;
            let tickets = listed["tickets"].as_array().cloned().unwrap_or_default();
            if tickets.is_empty() {
                return Err("需求阶段缺少票据：请先调用 webxui.wb_tickets_set 写入票据".to_string());
            }
            let open = tickets
                .iter()
                .filter(|ticket| {
                    matches!(
                        ticket.get("status").and_then(Value::as_str),
                        Some("todo") | Some("doing") | Some("blocked")
                    )
                })
                .count();
            if open == 0 {
                return Err("需求阶段票据全部已完成，但没有可开发的票据".to_string());
            }
            Ok(json!({
                "ok": true,
                "stage": "requirement",
                "artifacts": ["requirement", "spec"],
                "tickets": { "total": tickets.len(), "open": open },
                "revision": listed["revision"],
            }))
        }
        "prototype" => {
            let fetched = artifacts::artifact_get(
                paths,
                &json!({ "project_id": project.id, "kind": "prototype" }),
            )?;
            let content = &fetched["artifact"]["content"];
            let pages = content.get("pages").and_then(Value::as_array);
            if pages.map(|rows| rows.is_empty()).unwrap_or(true) {
                return Err("原型工件缺少 pages（需要 WebXUI 项目文件对象）".to_string());
            }
            Ok(json!({
                "ok": true,
                "stage": "prototype",
                "pages": pages.map(|rows| rows.len()).unwrap_or(0),
                "revision": fetched["revision"],
            }))
        }
        "development" => {
            let listed = artifacts::tickets_list(paths, &json!({ "project_id": project.id }))?;
            let tickets = listed["tickets"].as_array().cloned().unwrap_or_default();
            if tickets.is_empty() {
                return Err("开发阶段没有票据".to_string());
            }
            let open: Vec<String> = tickets
                .iter()
                .filter(|ticket| ticket.get("status").and_then(Value::as_str) != Some("done"))
                .filter_map(|ticket| ticket.get("id").and_then(Value::as_str).map(str::to_string))
                .collect();
            if !open.is_empty() {
                return Err(format!(
                    "开发阶段仍有未完成票据：{}",
                    open.join(", ")
                ));
            }
            Ok(json!({
                "ok": true,
                "stage": "development",
                "tickets": { "total": tickets.len(), "done": tickets.len() },
                "revision": listed["revision"],
            }))
        }
        other => Err(format!("stage 必须是 requirement/prototype/development，收到 {other}")),
    }
}
