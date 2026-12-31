//! flow run 停止传播与 agent 回合中断协调。
//!
//! 宿主事件只是失效提示：`service.flow_run_changed` 到达后按 run_id 回查权威 run，
//! 再取消关联 watch/dev_run、agent 会话与 pending Decision，并标记执行记录；工作区
//! 半成品保留不自动回滚。停止路径全部幂等，迟到事件不会重复应用。

use std::collections::BTreeSet;

use serde_json::{json, Value};
use svcd_plugin::{emit, log_warn};

use super::agent;
use super::decisions;
use super::store::{now_ms, project};
use super::tasks::Workbench;

/// 用户可见的 agent 回合中断原因；同时作为 execution stop_reason、flow 取消
/// reason 与失败票据 Decision 的说明，避免与用户手动取消混在一起。
pub(super) const AGENT_INTERRUPTED_REASON: &str = "agent 回合中断";

fn emit_stop_event(kind: &str, project_id: &str, payload: Value) {
    emit(
        "notifications/message",
        json!({
            "type": "workbench/event",
            "event": kind,
            "project_id": project_id,
            "payload": payload,
            "at_ms": now_ms(),
        }),
    );
}

fn execution_status(record: &Value) -> &str {
    record.get("status").and_then(Value::as_str).unwrap_or("")
}

fn is_active_execution(record: &Value) -> bool {
    !agent::is_terminal_execution_status(execution_status(record))
}

/// 由宿主状态映射停止类执行终态；正常 gate/wait 暂停与成功 run 不在停止事件范围内。
pub(super) fn stop_status_for_run(run: &Value) -> Option<&'static str> {
    match run.get("status").and_then(Value::as_str) {
        Some("cancelled") => Some("cancelled"),
        Some("failed") => Some("failed"),
        Some("paused")
            if run.get("pause_reason").and_then(Value::as_str) == Some("interrupted") =>
        {
            Some("interrupted")
        }
        _ => None,
    }
}

fn stop_reason_for(run: &Value, payload: &Value) -> String {
    if let Some(reason) = payload
        .get("reason")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        return reason.to_string();
    }
    match run.get("status").and_then(Value::as_str) {
        Some("cancelled") => "流程已取消".to_string(),
        Some("failed") => run
            .get("error")
            .and_then(|error| {
                error
                    .get("detail")
                    .or_else(|| error.get("message"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("流程执行失败")
            .to_string(),
        Some("paused") => "流程运行中断".to_string(),
        _ => "流程已停止".to_string(),
    }
}

/// 标记一个执行记录为停止/中断，取消其 watcher 并通知 agent 取消当前回合。
pub(super) fn stop_execution_by_id(
    workbench: &Workbench,
    execution_id: &str,
    status: &str,
    reason: &str,
    source: &str,
    cancel_agent: bool,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let mut record = agent::load_execution(paths, execution_id)?;
    if !is_active_execution(&record) {
        return Ok(json!({
            "execution_id": execution_id,
            "skipped": "already_stopped",
            "status": record["status"],
        }));
    }
    let session_id = record
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let now = now_ms();
    record["status"] = json!(status);
    record["stop_reason"] = json!(reason);
    record["stop_source"] = json!(source);
    record["stopped_at_ms"] = json!(now);
    record["updated_at_ms"] = json!(now);
    agent::save_execution(paths, execution_id, &record)?;
    workbench.cancel_tasks_with_prefix(
        "workbench.approval-watch",
        &format!("watch:{execution_id}"),
    );
    // 先落执行终态并停止 watcher，再通知 agent；即使 agent 桥响应慢，也不会让
    // watcher 继续把停止后的状态当正常空闲。
    if cancel_agent && !session_id.is_empty() {
        if let Err(error) = workbench.agent.call(
            "cancel",
            json!({ "session_id": session_id }),
        ) {
            if !error.contains("不在运行") && !error.contains("不存在") {
                log_warn!("取消 agent 会话 {session_id} 失败：{error}");
            }
        }
    }
    Ok(json!({
        "execution_id": execution_id,
        "status": status,
        "session_id": session_id,
    }))
}

fn cancel_pending_decisions(
    workbench: &Workbench,
    project_id: &str,
    run_id: Option<&str>,
    requirement_id: Option<&str>,
    sessions: &BTreeSet<String>,
    reason: &str,
) -> usize {
    let paths = workbench.paths();
    if let Err(error) = project(paths, project_id) {
        log_warn!("停止协调读取项目 {project_id} 失败：{error}");
        return 0;
    }
    let listed = match decisions::list(paths, &json!({ "project_id": project_id })) {
        Ok(listed) => listed,
        Err(error) => {
            log_warn!("停止协调读取 Decision 失败：{error}");
            return 0;
        }
    };
    let mut cancelled = 0;
    for decision in listed["decisions"].as_array().into_iter().flatten() {
        if decision.get("status").and_then(Value::as_str) != Some("pending") {
            continue;
        }
        let links = decision.get("links").cloned().unwrap_or(json!({}));
        let same_run = run_id.is_some_and(|run_id| {
            links.get("run_id").and_then(Value::as_str) == Some(run_id)
        });
        let same_session = links
            .get("session_id")
            .and_then(Value::as_str)
            .is_some_and(|session| sessions.contains(session));
        let same_requirement_failure = decision.get("source").and_then(Value::as_str)
            == Some("agent.failure")
            && requirement_id.is_some_and(|requirement_id| {
                links.get("requirement_id").and_then(Value::as_str) == Some(requirement_id)
            });
        if !same_run && !same_session && !same_requirement_failure {
            continue;
        }
        let Some(id) = decision.get("id").and_then(Value::as_str) else {
            continue;
        };
        if decisions::cancel(
            paths,
            &json!({
                "project_id": project_id,
                "id": id,
                "source": "stop",
                "reason": reason,
            }),
        )
        .is_ok()
        {
            cancelled += 1;
        }
    }
    cancelled
}

/// 处理 `service.flow_run_changed`：终态取消/失败或 paused(interrupted) 时停止关联
/// 的 watch、dev_run 与 agent 会话；不改工作区内容。
pub(super) fn handle_flow_event(workbench: &Workbench, payload: &Value) -> Result<Value, String> {
    let Some(run_id) = payload
        .get("run_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    else {
        return Ok(json!({ "ignored": "missing_run_id" }));
    };
    let status = payload.get("status").and_then(Value::as_str).unwrap_or("");
    let pause_reason = payload.get("pause_reason").and_then(Value::as_str);
    let stop = match (status, pause_reason) {
        ("cancelled", _) | ("failed", _) => true,
        ("paused", Some("interrupted")) => true,
        _ => false,
    };
    if !stop {
        return Ok(json!({ "ignored": "not_stop", "run_id": run_id }));
    }
    let run = match workbench.host_flow_run(run_id) {
        Ok(run) => run,
        Err(error) => {
            log_warn!("处理 flow run {run_id} 停止事件时读取 run 失败：{error}");
            return Ok(json!({
                "run_id": run_id,
                "ignored": "run_unavailable",
                "error": error,
            }));
        }
    };
    if run.get("flow").and_then(Value::as_str) != Some("webxui.workbench.pipeline") {
        return Ok(json!({ "run_id": run_id, "ignored": "other_flow" }));
    }
    apply_flow_stop(workbench, run_id, &run, payload)
}

/// 已按 run_id 取到权威 run 后的本地停止动作；测试可直接传入 run 视图。
pub(super) fn apply_flow_stop(
    workbench: &Workbench,
    run_id: &str,
    run: &Value,
    payload: &Value,
) -> Result<Value, String> {
    let input = run.get("input").cloned().unwrap_or(json!({}));
    let Some(project_id) = input
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    else {
        return Ok(json!({ "run_id": run_id, "ignored": "missing_project" }));
    };
    let requirement_id = input
        .get("requirement_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    let status = payload
        .get("status")
        .and_then(Value::as_str)
        .or_else(|| run.get("status").and_then(Value::as_str))
        .unwrap_or("");
    let target_status = if status == "cancelled" {
        "cancelled"
    } else if status == "failed" {
        "failed"
    } else {
        "interrupted"
    };
    let reason = stop_reason_for(run, payload);
    let cancelled_dev = workbench.cancel_tasks_with_prefix(
        "workbench.dev-run",
        &super::dev::dev_run_task_prefix(run_id),
    );
    let mut stopped = Vec::new();
    let mut decision_sessions = BTreeSet::new();
    let mut active_sessions = BTreeSet::new();
    for record in agent::list_executions(workbench.paths()) {
        if record.get("project_id").and_then(Value::as_str) != Some(project_id) {
            continue;
        }
        let record_run = record
            .get("run_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let derived_run = agent::derived_watch_signal(&record).map(|(id, _, _)| id);
        let run_matches = record_run == Some(run_id) || derived_run.as_deref() == Some(run_id);
        let record_requirement = record
            .get("requirement_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let legacy_matches = record_run.is_none()
            && derived_run.is_none()
            && match (requirement_id, record_requirement) {
                (Some(expected), Some(actual)) => expected == actual,
                (None, None) => true,
                _ => false,
            };
        if !run_matches && !legacy_matches {
            continue;
        }
        let active = is_active_execution(&record);
        if let Some(session) = record.get("session_id").and_then(Value::as_str) {
            if !session.is_empty() {
                decision_sessions.insert(session.to_string());
                if active {
                    active_sessions.insert(session.to_string());
                }
            }
        }
        if !active {
            continue;
        }
        let Some(execution_id) = record.get("id").and_then(Value::as_str) else {
            continue;
        };
        match stop_execution_by_id(
            workbench,
            execution_id,
            target_status,
            &reason,
            "flow",
            true,
        ) {
            Ok(result) if result.get("skipped").is_none() => stopped.push(result),
            Ok(_) => {}
            Err(error) => log_warn!("停止执行记录 {execution_id} 失败：{error}"),
        }
    }
    let cancelled_decisions = cancel_pending_decisions(
        workbench,
        project_id,
        Some(run_id),
        requirement_id,
        &decision_sessions,
        &reason,
    );
    let worktree_cleanup: Vec<Value> = if target_status == "cancelled" {
        active_sessions
            .iter()
            .filter_map(|session| {
                let cleanup = super::dev::cleanup_worktree_for_session(workbench, session);
                (!cleanup.is_null()).then_some(cleanup)
            })
            .collect()
    } else {
        Vec::new()
    };
    emit_stop_event(
        "flow.run.stopped",
        project_id,
        json!({
            "run_id": run_id,
            "status": target_status,
            "reason": reason,
            "executions": stopped,
            "cancelled_decisions": cancelled_decisions,
            "cancelled_dev_runs": cancelled_dev,
            "worktree_cleanup": worktree_cleanup,
        }),
    );
    Ok(json!({
        "run_id": run_id,
        "status": target_status,
        "stopped_executions": stopped.len(),
        "cancelled_decisions": cancelled_decisions,
        "cancelled_dev_runs": cancelled_dev,
        "worktree_cleanup": worktree_cleanup,
    }))
}

/// 把一个执行标记为 interrupted，并按阶段取消关联 flow run 或把开发票标失败。
pub(super) fn interrupt_execution_by_id(
    workbench: &Workbench,
    execution_id: &str,
    reason: &str,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let record = agent::load_execution(paths, execution_id)?;
    if !is_active_execution(&record) {
        return Ok(json!({
            "execution_id": execution_id,
            "skipped": "already_stopped",
            "status": record["status"],
        }));
    }
    let project_id = record
        .get("project_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let stage = record
        .get("stage")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let ticket_id = record
        .get("ticket_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let session_id = record
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let run_id = agent::derived_watch_signal(&record).map(|(run_id, _, _)| run_id);
    stop_execution_by_id(
        workbench,
        execution_id,
        "interrupted",
        reason,
        "agent",
        false,
    )?;
    let mut sessions = BTreeSet::new();
    if !session_id.is_empty() {
        sessions.insert(session_id.clone());
    }
    if !project_id.is_empty() {
        let requirement_id = record
            .get("requirement_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        cancel_pending_decisions(
            workbench,
            &project_id,
            run_id.as_deref(),
            requirement_id,
            &sessions,
            reason,
        );
    }
    if stage == "development" && !ticket_id.is_empty() {
        let arguments = json!({
            "project_id": record["project_id"],
            "ticket_id": record["ticket_id"],
            "effort": record["effort"],
            "requirement_id": record["requirement_id"],
            "reason": reason,
            "execution_id": execution_id,
            "execution_status": "interrupted",
        });
        if let Err(error) = super::dev::ticket_fail(workbench, &arguments) {
            log_warn!("agent 中断后标记票据 {ticket_id} 失败：{error}");
        }
    } else if let Some(run_id) = run_id {
        if let Err(error) = workbench.cancel_flow_run(&run_id, reason) {
            if !error.contains("已结束") && !error.contains("finished") {
                log_warn!("agent 中断后取消 flow run {run_id} 失败：{error}");
            }
        }
    }
    if !project_id.is_empty() {
        emit_stop_event(
            "agent.execution.interrupted",
            &project_id,
            json!({
                "execution_id": execution_id,
                "session_id": session_id,
                "stage": stage,
                "reason": reason,
            }),
        );
    }
    Ok(json!({
        "execution_id": execution_id,
        "status": "interrupted",
        "stage": stage,
        "ticket_id": ticket_id,
    }))
}

/// 处理 `agent.turn.interrupted`：按 session 找到执行记录并标记中断。
pub(super) fn handle_turn_interrupted(
    workbench: &Workbench,
    payload: &Value,
) -> Result<Value, String> {
    let Some(session_id) = payload
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    else {
        return Ok(json!({ "ignored": "missing_session_id" }));
    };
    let executions: Vec<Value> = agent::list_executions(workbench.paths())
        .into_iter()
        .filter(|record| {
            is_active_execution(record)
                && record.get("session_id").and_then(Value::as_str) == Some(session_id)
        })
        .collect();
    let mut interrupted = Vec::new();
    for record in executions {
        let Some(execution_id) = record.get("id").and_then(Value::as_str) else {
            continue;
        };
        match interrupt_execution_by_id(workbench, execution_id, AGENT_INTERRUPTED_REASON) {
            Ok(result) if result.get("skipped").is_none() => interrupted.push(result),
            Ok(_) => {}
            Err(error) => log_warn!("处理会话 {session_id} 中断失败：{error}"),
        }
    }
    Ok(json!({
        "session_id": session_id,
        "interrupted": interrupted,
    }))
}
