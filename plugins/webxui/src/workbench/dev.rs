//! 开发阶段与验证（票 12）：票据驱动、blockers-first、默认一票一会话；
//! `workbench.serial_development` 开启时同一需求共享 worktree/会话、按票串行；
//! TDD 提示、完成条件与失败 Decision。
//!
//! 验证结果由调用方（flow/开发执行）给出 `{build_ok, tests_ok}`；本票不直接
//! 调 template.build（宿主构建接线在票 13/端到端补齐，见 ADR）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::{log_warn, TaskContext};

use super::agent;
use super::artifacts;
use super::decisions;
use super::FlowHost;
use super::store::{commit, current_revision, now_ms, project, require_complex, require_string, Project};
use super::tasks::Workbench;
use super::tracker;
use super::wake::WakeResult;
use super::worktree;

fn ticket_of<'a>(tickets: &'a [Value], id: &str) -> Option<&'a Value> {
    tickets.iter().find(|row| row.get("id").and_then(Value::as_str) == Some(id))
}

fn requirement_id_of(object: &serde_json::Map<String, Value>) -> Option<String> {
    object
        .get("requirement_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn ticket_has_label(ticket: &Value, label: &str) -> bool {
    ticket
        .get("labels")
        .and_then(Value::as_array)
        .is_some_and(|labels| labels.iter().any(|item| item.as_str() == Some(label)))
}

fn ticket_is_untriaged_bug(ticket: &Value) -> bool {
    ticket.get("kind").and_then(Value::as_str) == Some("bug")
        && ticket_has_label(ticket, "needs-triage")
}

const TRIAGE_FOLLOWUP_TASK: &str = "workbench.triage-followup";

fn triage_followup_prefix(project_id: &str, effort: &str, ticket_id: &str) -> String {
    format!("triage-followup:{project_id}:{effort}:{ticket_id}:")
}

pub(super) fn triage_followup_running(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    ticket_id: &str,
) -> bool {
    workbench.has_running_task_with_prefix(
        TRIAGE_FOLLOWUP_TASK,
        &triage_followup_prefix(project_id, effort, ticket_id),
    )
}



pub(super) fn dev_prompt(
    _workbench: &Workbench,
    project: &Project,
    ticket: &Value,
    execution_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
    workspace: &Path,
    serial: bool,
) -> Result<String, String> {
    let id = ticket.get("id").and_then(Value::as_str).unwrap_or("");
    let title = ticket.get("title").and_then(Value::as_str).unwrap_or("");
    let description = ticket
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("（无额外描述）");
    let code_review_instruction = if project.skip_review {
        "本项目已勾选跳过完成核对与 code review，不要加载或执行 code-review 技能。"
    } else {
        "完成后调用 Skill 工具加载 code-review，按 Standards + Spec 双轴审查本会话改动并修复。"
    };
    let worktree_variables = dev_worktree_prompt_variables(serial);
    super::prompts::render_text_for_project(
        Some(project.frontend.as_str()),
        &project.backend,
        "dev-ticket",
        &json!({
            "project_id": project.id,
            "workspace": workspace.display().to_string(),
            "ticket_id": id,
            "ticket_title": title,
            "ticket_description": description,
            "execution_id": execution_id,
            "requirement_id": requirement_id.unwrap_or(""),
            "effort": effort,
            "code_review_instruction": code_review_instruction,
            "worktree_kind": worktree_variables["worktree_kind"],
            "workspace_rule": worktree_variables["workspace_rule"],
            "finish_cleanup": worktree_variables["finish_cleanup"],
            "next_ticket_rule": worktree_variables["next_ticket_rule"],
        }),
        project.headless,
        project.self_hosted_ui,
    )
}

/// dev-ticket 模板的 worktree 措辞；`wb_prompt_render` 直接渲染旧调用方没传这四项时
/// 使用默认（一票一会话）措辞，避免把未替换变量发给模型。
pub(super) fn dev_worktree_prompt_variables(serial: bool) -> Value {
    let worktree_kind = if serial {
        "共享 git worktree 工作区（同一需求的串行会话共用）"
    } else {
        "独立 git worktree 工作区"
    };
    let workspace_rule = if serial {
        "你的工作区是同一需求串行会话共用的 git worktree（分支 ticket/*）；同一会话会按顺序处理该需求的全部票据，各票共用这份工作区和分支；不要新建或切换 worktree/分支"
    } else {
        "你的工作区就是该票据的独立 git worktree（分支 ticket/*）"
    };
    let finish_cleanup = if serial {
        "保留共享 worktree/分支供下一张票继续使用，全部票据完成后再统一清理"
    } else {
        "清理 worktree/分支"
    };
    let next_ticket_rule = if serial {
        "下一张票由工作台在同一会话内自动调度"
    } else {
        "下一张票由工作台 dev_run 自动调度"
    };
    json!({
        "worktree_kind": worktree_kind,
        "workspace_rule": workspace_rule,
        "finish_cleanup": finish_cleanup,
        "next_ticket_rule": next_ticket_rule,
    })
}

pub fn next_ticket(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let effort = super::requirements::scope_effort(&project, object)?;
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let done = tickets
        .iter()
        .filter(|ticket| ticket["status"] == json!("done"))
        .count();
    let next = tickets
        .iter()
        .find(|ticket| ticket["status"] == json!("todo") && ticket["ready"] == json!(true))
        .cloned()
        .unwrap_or(Value::Null);
    Ok(json!({
        "project_id": project.id,
        "ticket": next,
        "done": done,
        "total": tickets.len(),
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}

fn is_serial_session(record: &Value) -> bool {
    record.get("serial_session").and_then(Value::as_bool) == Some(true)
}

fn serial_worktree_key(project: &Project, effort: &str) -> Result<String, String> {
    worktree::worktree_key(&project.slug, effort, "serial-session")
}

/// 串行开发只允许推进票据顺序中的第一张未完成票；正在收尾或仍活动的旧会话也不能跳过。
fn ensure_serial_start_allowed(
    workbench: &Workbench,
    project: &Project,
    effort: &str,
    requirement_id: Option<&str>,
    ticket_id: &str,
    tickets: &[Value],
) -> Result<(), String> {
    let Some(first_open) = tickets
        .iter()
        .find(|ticket| ticket["status"].as_str() != Some("done"))
    else {
        return Err("串行开发里没有未完成票据".to_string());
    };
    let first_open_id = first_open["id"].as_str().unwrap_or("");
    if first_open_id != ticket_id {
        return Err(format!(
            "串行开发当前票据是 {first_open_id}，完成它之前不能开始 {ticket_id}"
        ));
    }
    for record in dev_executions_for(workbench, &project.id, effort, requirement_id) {
        let other_ticket = record["ticket_id"].as_str().unwrap_or("");
        if other_ticket.is_empty() || other_ticket == ticket_id {
            continue;
        }
        if execution_active(&record) {
            return Err(serial_busy_error(other_ticket, ticket_id));
        }
        match agent::execution_session_state(workbench, &record) {
            agent::ExecutionSessionState::Busy => {
                return Err(serial_busy_error(other_ticket, ticket_id));
            }
            agent::ExecutionSessionState::Unknown => {
                return Err(format!(
                    "无法确认串行开发会话是否空闲（票据 {other_ticket}），请稍后重试再开始 {ticket_id}"
                ));
            }
            agent::ExecutionSessionState::Idle | agent::ExecutionSessionState::Missing => {}
        }
    }
    Ok(())
}

fn serial_busy_error(other_ticket: &str, ticket_id: &str) -> String {
    format!("串行开发会话仍被票据 {other_ticket} 占用或收尾，完成后再开始 {ticket_id}")
}

fn serial_dispatch_enabled(workbench: &Workbench, project: &Project) -> bool {
    workbench.serial_development() || project.fast_mode
}

/// 串行会话的最近一条可复用记录；已清理、没有会话或没有 worktree 的记录不再作为下一张票的会话。
fn latest_serial_lane(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
) -> Option<Value> {
    dev_executions_for(workbench, project_id, effort, requirement_id)
        .into_iter()
        .filter(|record| {
            is_serial_session(record)
                && record.get("worktree_removed").and_then(Value::as_bool) != Some(true)
                && record
                    .get("session_id")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.trim().is_empty())
                && record
                    .get("worktree_path")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.trim().is_empty())
                && record
                    .get("worktree_branch")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.trim().is_empty())
                && record
                    .get("worktree_key")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.trim().is_empty())
        })
        .last()
}

pub fn ticket_start(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let effort = super::requirements::scope_effort(&project, object)?;
    let requirement_id = requirement_id_of(object);
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let mut ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))?;
    match ticket.get("status").and_then(Value::as_str).unwrap_or("") {
        "todo" | "doing" => {}
        other => return Err(format!("票据 {ticket_id} 当前状态是 {other}，不能开始开发")),
    }
    if ticket["status"] == json!("todo") && ticket["ready"] != json!(true) {
        return Err(format!("票据 {ticket_id} 还有未完成阻塞项，不能开始"));
    }
    if let Some(body) = tracker::ticket_body_for_effort(workbench, &project, &effort, &ticket_id)? {
        ticket["description"] = json!(body);
    }
    // 幂等键只用项目/effort + ticket id。ticket 状态更新本身会改工作区 revision，
    // 不能把 revision 放进键里，否则同一票会不断新建会话。
    let idempotency_key = if effort == project.slug {
        format!("dev:{ticket_id}")
    } else {
        format!("dev:{effort}:{ticket_id}")
    };
    let serial_enabled = serial_dispatch_enabled(workbench, &project);
    let existing = find_dev_execution(paths, &project, &effort, &ticket_id);
    let serial_session = match &existing {
        Some(record) => is_serial_session(record),
        None => serial_enabled,
    };
    if serial_session {
        ensure_serial_start_allowed(
            workbench,
            &project,
            &effort,
            requirement_id.as_deref(),
            &ticket_id,
            &tickets,
        )?;
    }
    let lane = if existing.is_some() {
        existing.clone()
    } else if serial_session {
        latest_serial_lane(
            workbench,
            &project.id,
            &effort,
            requirement_id.as_deref(),
        )
    } else {
        None
    };
    let recorded_key = existing
        .as_ref()
        .and_then(|record| record.get("worktree_key").and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            lane.as_ref()
                .and_then(|record| record.get("worktree_key").and_then(Value::as_str))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        });
    let worktree_key = match recorded_key {
        Some(key) => key,
        None if serial_session => serial_worktree_key(&project, &effort)?,
        None => worktree::worktree_key(&project.slug, &effort, &ticket_id)?,
    };
    let lane_session_id = lane
        .as_ref()
        .filter(|record| serial_session)
        .and_then(|record| record.get("session_id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let purpose = if serial_session {
        format!(
            "串行开发 {effort} · {ticket_id} {}",
            ticket.get("title").and_then(Value::as_str).unwrap_or("")
        )
    } else {
        format!(
            "{ticket_id} {}",
            ticket.get("title").and_then(Value::as_str).unwrap_or("")
        )
    };
    let worktree = {
        let _guard = worktree::lock();
        worktree::prepare_key(&project.workspace, &worktree_key)?
    };
    let mut execution_open_arguments = json!({
        "project_id": project.id,
        "stage": "development",
        "ticket_id": ticket_id,
        "run_id": object.get("run_id").cloned().unwrap_or(Value::Null),
        "requirement_id": requirement_id,
        "effort": effort,
        "purpose": purpose,
        "idempotency_key": idempotency_key,
        "workspace": worktree.path.to_string_lossy(),
        "worktree_key": worktree.key,
        "worktree_path": worktree.path.to_string_lossy(),
        "worktree_branch": worktree.branch,
        "base_branch": worktree.base_branch
    });
    if let Some(session_id) = lane_session_id {
        execution_open_arguments["session_id"] = json!(session_id);
    }
    if serial_session {
        execution_open_arguments["serial_session"] = json!(true);
    }
    let execution = agent::execution_open(
        workbench,
        &execution_open_arguments,
    )?;
    let execution_created = execution["created"].clone();
    let mut execution_record = execution["execution"].clone();
    if execution_record
        .get("worktree_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_none()
    {
        return Err(format!(
            "票据 {ticket_id} 的旧执行记录没有 worktree，共享工作区模式已停用；请重新派发该票据"
        ));
    }
    if serial_session && !is_serial_session(&execution_record) {
        execution_record["serial_session"] = json!(true);
        execution_record["updated_at_ms"] = json!(now_ms());
        if let Some(id) = execution_record.get("id").and_then(Value::as_str) {
            agent::save_execution(paths, id, &execution_record)?;
        }
    }
    let execution_id = execution_record["id"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let execution_worktree = execution_record["worktree_path"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| worktree.path.clone());
    let prompt = dev_prompt(
        workbench,
        &project,
        &ticket,
        &execution_id,
        &effort,
        requirement_id.as_deref(),
        &execution_worktree,
        serial_session,
    )?;
    let (hint_retry, hint_prompt, _) = execution_dispatch_choice(&execution_record, &prompt);
    if ticket.get("status").and_then(Value::as_str) != Some("doing") {
        tracker::mark_ticket_status_for_effort(workbench, &project, &effort, &ticket_id, "doing")?;
        commit(&project.workspace, &format!("chore: start ticket {ticket_id}"))?;
        ticket["status"] = json!("doing");
    }
    let session_id = execution_record["session_id"].clone();
    let hint_arguments = agent_turn_arguments(
        hint_retry,
        session_id.as_str().unwrap_or(""),
        hint_prompt.as_str(),
        workbench.max_model_steps(),
    );
    Ok(json!({
        "project_id": project.id,
        "ticket": ticket,
        "execution": execution_record,
        "execution_created": execution_created,
        "prompt": prompt.clone(),
        "agent_call_hint": {
            "capability": if hint_retry { "retry_turn" } else { "chat" },
            "arguments": hint_arguments,
        }
    }))
}

pub fn ticket_finish(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    finish_ticket(workbench, arguments, true, "wb_dev_ticket_finish")
}

pub fn ticket_complete(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    finish_ticket(workbench, arguments, false, "wb_dev_ticket_complete")
}

fn apply_worktree_cleanup(record: &mut Value, cleanup_json: &Value) {
    let removed = cleanup_json["removed"].as_bool().unwrap_or(false);
    record["worktree_cleanup"] = cleanup_json.clone();
    record["updated_at_ms"] = json!(now_ms());
    record["worktree_removed"] = json!(removed);
    if removed {
        if let Some(object) = record.as_object_mut() {
            object.remove("cleanup_error");
        }
    } else {
        record["cleanup_error"] = cleanup_json.get("reason").cloned().unwrap_or(Value::Null);
    }
}

/// 把一次 worktree 清理结果同步给共用同一 worktree 的所有 execution 记录。
/// 串行开发一个 session 对应多张票；只更新会话里最后一条会留下旧票
/// `worktree_removed=false`，完成补扫会反复处理同一份已不存在的目录。
fn persist_worktree_cleanup(
    paths: &crate::components::Paths,
    session_id: &str,
    worktree_path: &str,
    branch: &str,
    cleanup_json: &Value,
) -> usize {
    let mut updated = 0;
    for mut record in agent::list_by_session(paths, session_id) {
        let same_worktree = record
            .get("worktree_path")
            .and_then(Value::as_str)
            .map(str::trim)
            == Some(worktree_path.trim())
            && record
                .get("worktree_branch")
                .and_then(Value::as_str)
                .map(str::trim)
                == Some(branch.trim());
        if !same_worktree {
            continue;
        }
        apply_worktree_cleanup(&mut record, cleanup_json);
        let Some(execution_id) = record.get("id").and_then(Value::as_str) else {
            continue;
        };
        if let Err(error) = agent::save_execution(paths, execution_id, &record) {
            log_warn!("记录 worktree 清理结果失败：{error}");
        } else {
            updated += 1;
        }
    }
    updated
}

/// 显式取消/删除票据时安全清理 worktree：有未提交改动或未合并提交则保留并记录原因。
/// 同一 session 可能有多条串行 execution，清理一次后把结果同步给共享该 worktree 的记录。
pub(super) fn cleanup_worktree_for_session(workbench: &Workbench, session_id: &str) -> Value {
    let paths = workbench.paths();
    let records = agent::list_by_session(paths, session_id);
    let Some(record) = records.iter().rev().find(|record| {
        record
            .get("worktree_path")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
            && record
                .get("worktree_branch")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.trim().is_empty())
    }) else {
        return Value::Null;
    };
    let Some(worktree_path) = record
        .get("worktree_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::to_string)
    else {
        return Value::Null;
    };
    let Some(branch) = record
        .get("worktree_branch")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::to_string)
    else {
        return Value::Null;
    };
    let Some(project_id) = record.get("project_id").and_then(Value::as_str) else {
        return Value::Null;
    };
    let Ok(project) = project(paths, project_id) else {
        return Value::Null;
    };
    let cleanup = {
        let _guard = worktree::lock();
        worktree::cleanup_for_record(&project.workspace, &worktree_path, &branch)
    };
    let cleanup_json = worktree::cleanup_result_json(&cleanup);
    let updated = persist_worktree_cleanup(
        paths,
        session_id,
        &worktree_path,
        &branch,
        &cleanup_json,
    );
    if updated == 0 {
        log_warn!("worktree 清理结果没有可写回的 execution 记录：session={session_id}");
    }
    cleanup_json
}

/// 开发完成补扫：对项目/effort（及可选 requirement）下已完成票据的 worktree 清理再试一次。
/// 失败时只记录 warning，不覆盖 dev-run 的完成结果；dirty/unmerged 仍由 cleanup_if_safe 保护。
fn cleanup_finished_worktrees(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
) -> Vec<Value> {
    let mut cleaned = Vec::new();
    let mut seen = BTreeSet::new();
    for record in agent::list_executions(workbench.paths()) {
        if record.get("project_id").and_then(Value::as_str) != Some(project_id)
            || record.get("stage").and_then(Value::as_str) != Some("development")
            || record.get("effort").and_then(Value::as_str) != Some(effort)
            || record
                .get("ticket_id")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            || requirement_id.is_some_and(|id| {
                record.get("requirement_id").and_then(Value::as_str) != Some(id)
            })
            || record.get("worktree_removed").and_then(Value::as_bool) == Some(true)
            || record
                .get("worktree_path")
                .and_then(Value::as_str)
                .is_none_or(|path| path.trim().is_empty())
        {
            continue;
        }
        let Some(session_id) = record.get("session_id").and_then(Value::as_str) else {
            continue;
        };
        let worktree_path = record
            .get("worktree_path")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if !seen.insert((session_id.to_string(), worktree_path.clone())) {
            continue;
        }
        let cleanup = cleanup_worktree_for_session(workbench, session_id);
        if cleanup.is_null() {
            continue;
        }
        cleaned.push(json!({
            "ticket_id": record.get("ticket_id").cloned().unwrap_or(Value::Null),
            "session_id": session_id,
            "worktree_path": worktree_path,
            "cleanup": cleanup,
        }));
    }
    cleaned
}

fn find_dev_execution(
    paths: &crate::components::Paths,
    project: &Project,
    effort: &str,
    ticket_id: &str,
) -> Option<Value> {
    let mut matches: Vec<Value> = agent::list_executions(paths)
        .into_iter()
        .filter(|record| {
            record.get("project_id").and_then(Value::as_str) == Some(project.id.as_str())
                && record.get("stage").and_then(Value::as_str) == Some("development")
                && record.get("ticket_id").and_then(Value::as_str) == Some(ticket_id)
                && record.get("effort").and_then(Value::as_str) == Some(effort)
        })
        .collect();
    matches.sort_by_key(|record| {
        record
            .get("created_at_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    });
    matches.pop()
}

fn finish_ticket(
    workbench: &Workbench,
    arguments: &Value,
    auto_commit: bool,
    capability: &str,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let effort = super::requirements::scope_effort(&project, object)?;
    let verification = object
        .get("verification")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{capability} 需要 verification 对象"))?;
    let build_ok = verification.get("build_ok").and_then(Value::as_bool).unwrap_or(false);
    let tests_ok = verification.get("tests_ok").and_then(Value::as_bool).unwrap_or(false);
    if !build_ok || !tests_ok {
        return Err(format!(
            "票据 {ticket_id} 验证未通过：build_ok={build_ok}, tests_ok={tests_ok}"
        ));
    }
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))?;
    if ticket.get("status").and_then(Value::as_str) != Some("doing") {
        return Err(format!(
            "票据 {ticket_id} 不在 doing 状态，不能直接结票（当前 {}）",
            ticket.get("status").and_then(Value::as_str).unwrap_or("?")
        ));
    }
    let execution_id = object
        .get("execution_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            find_dev_execution(paths, &project, &effort, &ticket_id)
                .and_then(|record| record.get("id").and_then(Value::as_str).map(str::to_string))
        })
        .ok_or_else(|| format!("{capability} 找不到票据 {ticket_id} 的开发 execution"))?;
    let mut record = agent::load_execution(paths, &execution_id)?;
    let worktree_path = record
        .get("worktree_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "票据 {ticket_id} 的 execution 没有 worktree 记录，旧共享工作区模式不兼容；请重新派发该票据"
            )
        })?;
    let worktree_branch = record
        .get("worktree_branch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("票据 {ticket_id} 的 execution 缺少 worktree_branch"))?
        .to_string();
    let base_branch = record
        .get("base_branch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or(worktree::current_branch(&project.workspace)?);
    let worktree_path_buf = PathBuf::from(&worktree_path);
    if !worktree_path_buf.is_dir() {
        return Err(format!(
            "票据 {ticket_id} 的 worktree 不存在：{worktree_path}（不能集成；请检查是否被手工清理）"
        ));
    }
    let summary = verification
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let comment = format!(
        "workbench verification: build_ok=true, tests_ok=true{}",
        if summary.is_empty() {
            String::new()
        } else {
            format!("; {summary}")
        }
    );
    let _guard = worktree::lock();
    let commit_message = object
        .get("commit_message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("chore: finish ticket {ticket_id}"));
    let worktree_commit = if auto_commit {
        worktree::commit_worktree(&worktree_path_buf, &commit_message)?
    } else {
        if !worktree::worktree_clean(&worktree_path_buf)? {
            return Err(format!(
                "票据 {ticket_id} 的 worktree 还有未提交改动，先提交后再调用 {capability}"
            ));
        }
        None
    };
    let merge = worktree::merge_branch(
        &project.workspace,
        &worktree_branch,
        &base_branch,
        &ticket_id,
    )?;
    let pushed_remote = worktree::push_main(&project.workspace, &base_branch).map_err(|error| {
        format!(
            "票据分支已合并到主分支，但推送失败：{error}；worktree 与分支保留，修复远端后可重试 {capability}"
        )
    })?;
    tracker::close_ticket_for_effort(workbench, &project, &effort, &ticket_id, &comment)?;
    let revision = commit(
        &project.workspace,
        &format!("chore: complete ticket {ticket_id}"),
    )?;
    let remaining_tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let serial_waiting = is_serial_session(&record)
        && remaining_tickets
            .iter()
            .any(|ticket| ticket["status"].as_str() != Some("done"));
    let cleanup_json = if serial_waiting {
        json!({
            "removed": false,
            "branch_removed": false,
            "reason": "serial_session_waiting",
        })
    } else {
        let cleanup = worktree::cleanup_if_safe(
            &project.workspace,
            &worktree_path_buf,
            &worktree_branch,
            &base_branch,
        );
        worktree::cleanup_result_json(&cleanup)
    };
    let worktree_removed = cleanup_json["removed"].as_bool().unwrap_or(false);
    if !worktree_removed && !serial_waiting {
        log_warn!(
            "票据 {ticket_id} 已集成但 worktree 清理未完成：{}",
            cleanup_json
        );
    }
    let tracker_push = match worktree::push_main(&project.workspace, &base_branch) {
        Ok(Some(remote)) => json!({ "pushed": true, "remote": remote }),
        Ok(None) => json!({ "pushed": false, "remote": Value::Null }),
        Err(error) => json!({ "pushed": false, "remote": Value::Null, "error": error }),
    };
    drop(_guard);
    record["status"] = json!("completed");
    record["verification"] = Value::Object(verification.clone());
    record["completed_at_ms"] = json!(now_ms());
    record["updated_at_ms"] = json!(now_ms());
    record["integrated"] = json!(true);
    record["integration"] = merge.clone();
    record["pushed_remote"] = json!(pushed_remote);
    record["worktree_commit"] = json!(worktree_commit);
    record["worktree_cleanup"] = cleanup_json.clone();
    record["tracker_push"] = tracker_push.clone();
    record["worktree_removed"] = json!(worktree_removed);
    clear_recovery_fields(&mut record);
    agent::save_execution(paths, &execution_id, &record)?;
    if worktree_removed {
        if let Some(session_id) = record.get("session_id").and_then(Value::as_str) {
            let updated = persist_worktree_cleanup(
                paths,
                session_id,
                &worktree_path,
                &worktree_branch,
                &cleanup_json,
            );
            if updated == 0 {
                log_warn!("worktree 清理结果没有可写回的 execution 记录：{execution_id}");
            }
        }
    }
    workbench.notify_wake();
    let progress = super::progress::progress_get(workbench, &json!({ "project_id": project.id }))?;
    if progress
        .get("tickets")
        .and_then(|tickets| tickets.get("all_done"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        if let Err(error) = super::release::ensure_pending_record(workbench, &project) {
            log_warn!("票据完成后刷新待发布记录失败：{error}");
        }
    }
    Ok(json!({
        "project_id": project.id,
        "ticket": ticket_id,
        "status": "done",
        "revision": revision["revision"],
        "execution": record,
        "progress": progress,
        "tracker": "deck",
        "integration": merge,
        "pushed_remote": pushed_remote,
        "tracker_push": tracker_push,
        "worktree_cleanup": cleanup_json,
        "worktree_commit": worktree_commit,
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
    let effort = super::requirements::scope_effort(&project, object)?;
    let reason = require_string(object, "reason")?.to_string();
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))?;
    if ticket.get("status").and_then(Value::as_str) == Some("done") {
        return Err(format!("票据 {ticket_id} 已完成，不能标记失败"));
    }
    tracker::mark_ticket_status_for_effort(workbench, &project, &effort, &ticket_id, "blocked")?;
    tracker::comment_ticket_for_effort(
        workbench,
        &project,
        &effort,
        &ticket_id,
        &format!("workbench failure: {reason}"),
    )?;
    commit(
        &project.workspace,
        &format!("chore: fail ticket {ticket_id}"),
    )?;
    let execution_id = object
        .get("execution_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let session_id = match execution_id {
        Some(execution_id) => {
            let mut record = agent::load_execution(paths, execution_id)?;
            let status = object
                .get("execution_status")
                .and_then(Value::as_str)
                .filter(|value| matches!(*value, "failed" | "interrupted"))
                .unwrap_or("failed");
            record["status"] = json!(status);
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
            "question": format!("票据 {ticket_id} 失败：如何处理？"),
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
            "requirement_id": object.get("requirement_id").cloned().unwrap_or(Value::Null),
            "effort": effort,
            "stage": "development",
            "question_reason": reason
        }),
    )?;
    // Decision 已落盘后再唤醒 dev_run，避免它看到 stalled 却还查不到 pending Decision
    // 而提前把 flow 判失败。
    workbench.notify_wake();
    Ok(json!({
        "project_id": project.id,
        "ticket": ticket_id,
        "status": "blocked",
        "decision": opened["decision"],
        "revision": opened["revision"],
    }))
}

/// 需求阶段路线：初始需求（尚未同时产出 requirement/spec/票据）走 wayfinder；
/// 已有产物的后续需求由 AI 在 wayfinder 与 grill-with-docs 中判断。
pub fn requirement_mode(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let requirement_id = object
        .get("requirement_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let effort = super::requirements::scope_effort(&project, object)?;
    let kinds = artifacts::artifact_list(paths, &json!({ "project_id": project.id }))?;
    let has_kind = |kind: &str| {
        kinds["kinds"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|value| value.as_str() == Some(kind)))
    };
    let snapshot = tracker::snapshot(workbench, &project)?;
    let spec = tracker::spec_doc_for(&snapshot, &effort).is_some();
    let map = tracker::map_doc_for(&snapshot, &effort).is_some();
    let tickets = tracker::ticket_rows_for_slug(&snapshot, &effort);
    let requirement_row = requirement_id.and_then(|id| {
        super::requirements::load_rows(&project)
            .ok()?
            .into_iter()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
    });
    let requirement = requirement_row.is_some() || has_kind("requirement");
    let requirement_body = requirement_row
        .as_ref()
        .and_then(|row| row.get("body").and_then(Value::as_str))
        .map(str::to_string)
        .or_else(|| artifacts::artifact_text(&project, "requirement"))
        .unwrap_or_default();
    let attachments = if requirement_id.is_some() {
        requirement_row
            .as_ref()
            .and_then(|row| row.get("attachments").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    } else {
        artifacts::artifact_attachments(&project, "requirement")
    };
    // 初始/新增只看当前 effort 的 tracker：没有 spec 且没有实施票 = 初始；否则后续新增需求。
    let initial = !(spec || !tickets.is_empty());
    Ok(json!({
        "initial": initial,
        "mode": if initial { "wayfinder" } else { "ai_choice" },
        "effort": effort,
        "requirement_id": requirement_id,
        "requirement_body": requirement_body,
        "attachments": attachments,
        "existing": {
            "requirement": requirement,
            "spec": spec,
            "map": map,
            "tickets": tickets.len(),
        },
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}

/// 开发 tab 手动新增实施票/bug：写入 deck tracker，不建独立存储。
pub fn work_item_create(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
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
            .ok_or_else(|| format!("需求尚未实施，暂无 deck effort：{id}"))?
    } else {
        format!("{}-unassigned", project.slug)
    };
    let snapshot = tracker::snapshot(workbench, &project).unwrap_or_else(|_| json!({"efforts": []}));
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
        &format!("chore: create {} {}", if kind == "bug" { "bug" } else { "ticket" }, title),
    )?;
    workbench.notify_wake();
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
pub fn work_item_get(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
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
    ticket["triage_running"] = json!(triage_followup_running(
        workbench,
        &project.id,
        &effort,
        &ticket_id
    ));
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

/// 手动“实施”单张票：启动该票的单个 agent 会话；已认领/未解锁的票拒绝重复启动。
pub fn work_item_implement(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let effort = super::requirements::scope_effort(&project, object)?;
    let requirement_id = requirement_id_of(object);
    if triage_followup_running(workbench, &project.id, &effort, &ticket_id) {
        return Err(format!(
            "票据 {ticket_id} 正在自动分诊或等待自动继续实施，请等待当前任务结束"
        ));
    }
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))?;
    let status = ticket.get("status").and_then(Value::as_str).unwrap_or("");
    if status != "todo" {
        return Err(format!("票据 {ticket_id} 当前状态是 {status}，不能手动实施（已认领或非待实施）"));
    }
    if ticket.get("ready").and_then(Value::as_bool) != Some(true) {
        return Err(format!("票据 {ticket_id} 还有未完成阻塞项，不能实施"));
    }
    if ticket_is_untriaged_bug(&ticket) {
        return Err(format!(
            "缺陷票 {ticket_id} 需要先分诊，不能直接实施；请先调用 wb_work_item_triage"
        ));
    }
    implement_ticket(
        workbench,
        &project,
        &ticket_id,
        &effort,
        requirement_id.as_deref(),
    )
}

/// 内部实施入口：调用方已完成分诊门禁/重复任务检查。自动续跑必须走这里，
/// 否则会被仍在运行的 triage-followup 自己拦住。
fn implement_ticket(
    workbench: &Workbench,
    project: &Project,
    ticket_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let tickets = tracker::ticket_rows_for_effort(workbench, project, effort)?;
    let ticket = ticket_of(&tickets, ticket_id)
        .cloned()
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))?;
    let status = ticket.get("status").and_then(Value::as_str).unwrap_or("");
    if status != "todo" {
        return Err(format!(
            "票据 {ticket_id} 当前状态是 {status}，不能手动实施（已认领或非待实施）"
        ));
    }
    if ticket.get("ready").and_then(Value::as_bool) != Some(true) {
        return Err(format!("票据 {ticket_id} 还有未完成阻塞项，不能实施"));
    }
    if ticket_is_untriaged_bug(&ticket) {
        return Err(format!(
            "缺陷票 {ticket_id} 需要先分诊，不能直接实施；请先调用 wb_work_item_triage"
        ));
    }
    let started = ticket_start(
        workbench,
        &json!({
            "project_id": project.id,
            "ticket_id": ticket_id,
            "effort": effort,
            "requirement_id": requirement_id,
        }),
    )?;
    let execution_id = started["execution"]["id"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let session_id = started["execution"]["session_id"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let prompt = started["prompt"].as_str().unwrap_or("").to_string();
    let mut record = agent::load_execution(paths, &execution_id)?;
    match dispatch_agent_turn(workbench, &record, &session_id, &prompt) {
        Ok((_, dispatch_mode)) => {
            let now = now_ms();
            record["status"] = json!("running");
            record["dispatched"] = json!(true);
            record["session_running"] = json!(true);
            record["session_pending"] = json!(false);
            record["started_at_ms"] = json!(now);
            record["last_dispatch_mode"] = json!(dispatch_mode);
            record["last_dispatch_error"] = Value::Null;
            clear_recovery_fields(&mut record);
            record["updated_at_ms"] = json!(now);
            agent::save_execution(paths, &execution_id, &record)?;
            workbench.notify_wake();
            Ok(json!({
                "project_id": project.id,
                "ticket": ticket_id,
                "effort": effort,
                "execution": record,
                "dispatched": true,
            }))
        }
        Err(error) => {
            let _ = ticket_fail(
                workbench,
                &json!({
                    "project_id": project.id,
                    "ticket_id": ticket_id,
                    "effort": effort,
                    "requirement_id": requirement_id,
                    "reason": error,
                    "execution_id": execution_id,
                }),
            );
            Err(format!("启动票据 {ticket_id} 会话失败：{error}"))
        }
    }
}

fn triage_prompt(
    project: &Project,
    ticket: &Value,
    execution_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
) -> Result<String, String> {
    let mut text =
        plugin_tools::webxui_template::webxui_common_prompt("triage-ticket")?;
    let variables = [
        ("project_title", project.title.clone()),
        ("project_id", project.id.clone()),
        ("workspace", project.workspace.to_string_lossy().to_string()),
        ("effort", effort.to_string()),
        (
            "requirement_id",
            requirement_id
                .unwrap_or("（未关联需求）")
                .to_string(),
        ),
        (
            "ticket_id",
            ticket
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ),
        (
            "ticket_title",
            ticket
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ),
        (
            "ticket_description",
            ticket
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("（无额外描述）")
                .to_string(),
        ),
        ("execution_id", execution_id.to_string()),
    ];
    for (name, value) in variables {
        text = text.replace(&format!("{{{{{name}}}}}"), &value);
    }
    Ok(text)
}

fn archive_triage_session(
    workbench: &Workbench,
    triage_session: &str,
    handoff_session: Option<&str>,
) {
    if triage_session.is_empty() {
        return;
    }
    match workbench.agent.call(
        "session_status",
        json!({ "session_id": triage_session }),
    ) {
        Ok(status) if status["running"] == json!(true) => {
            log_warn!("分诊会话 {triage_session} 仍在运行，暂不归档");
            return;
        }
        Ok(_) => {}
        Err(error) => {
            log_warn!("查询分诊会话 {triage_session} 状态失败，跳过归档：{error}");
            return;
        }
    }
    let active = workbench
        .agent
        .call("sessions_list", json!({}))
        .ok()
        .and_then(|listed| {
            listed["sessions"]
                .as_array()
                .and_then(|rows| {
                    rows.iter()
                        .find(|row| row["id"].as_str() == Some(triage_session))
                })
                .and_then(|row| row["active"].as_bool())
        });
    if active == Some(true) {
        let Some(handoff) = handoff_session.filter(|session| {
            !session.is_empty() && *session != triage_session
        }) else {
            log_warn!("分诊会话 {triage_session} 仍是 Agent 活动会话，无法归档");
            return;
        };
        if let Err(error) = workbench.agent.call(
            "session_switch",
            json!({ "session_id": handoff }),
        ) {
            log_warn!(
                "分诊已转到开发会话 {handoff}，但切换 Agent 活动会话失败，暂不归档 {triage_session}：{error}"
            );
            return;
        }
    }
    if let Err(error) = workbench.agent.call(
        "session_archive",
        json!({ "session_id": triage_session }),
    ) {
        log_warn!("归档分诊会话 {triage_session} 失败：{error}");
    }
}

fn finish_triage_execution(
    workbench: &Workbench,
    execution_id: &str,
    status: &str,
    outcome: &str,
    error: Option<&str>,
    handoff_session: Option<&str>,
) -> Result<(), String> {
    let mut record = agent::load_execution(workbench.paths(), execution_id)?;
    let triage_session = record
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    record["status"] = json!(status);
    record["triage_outcome"] = json!(outcome);
    record["session_running"] = json!(false);
    record["session_pending"] = json!(false);
    if let Some(error) = error {
        record["last_dispatch_error"] = json!(error);
    }
    record["updated_at_ms"] = json!(now_ms());
    agent::save_execution(workbench.paths(), execution_id, &record)?;
    archive_triage_session(workbench, &triage_session, handoff_session);
    Ok(())
}

fn ensure_needs_triage_label(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    ticket_id: &str,
    reason: &str,
) {
    let Ok(project) = project(workbench.paths(), project_id) else {
        return;
    };
    let Ok(tickets) = tracker::ticket_rows_for_effort(workbench, &project, effort) else {
        return;
    };
    let Some(ticket) = ticket_of(&tickets, ticket_id) else {
        return;
    };
    if ticket_has_label(ticket, "needs-triage") {
        return;
    }
    // 分诊 Agent 只能按提示同时 remove/add；若它只移除了待分诊标签或异常结束，
    // 后端按契约恢复 needs-triage，保证票据仍可重新分诊。
    match workbench.tracker.issue_patch(json!({
        "workspace": project.workspace.to_string_lossy(),
        "effort": effort,
        "key": ticket_id,
        "addLabels": ["needs-triage"],
        "comment": format!("分诊未满足 ready-for-agent 条件，恢复 needs-triage 标签（{reason}），等待重新分诊。"),
    })) {
        Ok(_) => {
            if let Err(error) = commit(
                &project.workspace,
                &format!("chore: restore needs-triage for ticket {ticket_id}"),
            ) {
                log_warn!("提交分诊标签恢复失败（票据 {ticket_id}）：{error}");
            }
        }
        Err(error) => log_warn!("恢复票据 {ticket_id} 的 needs-triage 标签失败：{error}"),
    }
}

pub fn work_item_triage(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let effort = super::requirements::scope_effort(&project, object)?;
    let requirement_id = requirement_id_of(object);
    if triage_followup_running(workbench, &project.id, &effort, &ticket_id) {
        return Err(format!(
            "票据 {ticket_id} 正在自动分诊或等待自动继续实施，请等待当前任务结束"
        ));
    }
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
    let mut ticket = ticket_of(&tickets, &ticket_id)
        .cloned()
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))?;
    if ticket.get("kind").and_then(Value::as_str) != Some("bug") {
        return Err(format!("票据 {ticket_id} 不是缺陷票，不需要分诊"));
    }
    if !ticket_has_label(&ticket, "needs-triage") {
        return Err(format!("缺陷票 {ticket_id} 不在待分诊状态（缺少 needs-triage）"));
    }
    let status = ticket.get("status").and_then(Value::as_str).unwrap_or("");
    if status != "todo" {
        return Err(format!(
            "票据 {ticket_id} 当前状态是 {status}，不能分诊（已认领或非待实施）"
        ));
    }
    if ticket.get("ready").and_then(Value::as_bool) != Some(true) {
        return Err(format!("票据 {ticket_id} 还有未完成阻塞项，不能分诊"));
    }
    if let Some(body) = tracker::ticket_body_for_effort(workbench, &project, &effort, &ticket_id)? {
        ticket["description"] = json!(body);
    }
    let now = now_ms();
    let title = ticket.get("title").and_then(Value::as_str).unwrap_or("");
    let execution = agent::execution_open(
        workbench,
        &json!({
            "project_id": project.id,
            "stage": "triage",
            "ticket_id": ticket_id,
            "requirement_id": requirement_id,
            "effort": effort,
            "purpose": format!("缺陷分诊 {ticket_id} {title}"),
            "idempotency_key": format!("triage:{effort}:{ticket_id}:{now}"),
            "workspace": project.workspace.to_string_lossy(),
        }),
    )?;
    let execution_id = execution["execution"]["id"]
        .as_str()
        .ok_or_else(|| "分诊 execution 缺少 id".to_string())?
        .to_string();
    let session_id = execution["execution"]["session_id"]
        .as_str()
        .ok_or_else(|| "分诊 execution 缺少 session_id".to_string())?
        .to_string();
    let prompt = triage_prompt(
        &project,
        &ticket,
        &execution_id,
        &effort,
        requirement_id.as_deref(),
    )?;
    let mut record = agent::load_execution(paths, &execution_id)?;
    match dispatch_agent_turn(workbench, &record, &session_id, &prompt) {
        Ok((_, dispatch_mode)) => {
            record["status"] = json!("running");
            record["dispatched"] = json!(true);
            record["session_running"] = json!(true);
            record["session_pending"] = json!(false);
            record["started_at_ms"] = json!(now);
            record["last_dispatch_mode"] = json!(dispatch_mode);
            record["last_dispatch_error"] = Value::Null;
            record["triage_outcome"] = Value::Null;
            record["updated_at_ms"] = json!(now);
            agent::save_execution(paths, &execution_id, &record)?;
        }
        Err(error) => {
            record["status"] = json!("failed");
            record["session_running"] = json!(false);
            record["session_pending"] = json!(false);
            record["last_dispatch_error"] = json!(error);
            record["triage_outcome"] = json!("dispatch_failed");
            record["updated_at_ms"] = json!(now);
            let _ = agent::save_execution(paths, &execution_id, &record);
            return Err(format!("启动缺陷 {ticket_id} 分诊会话失败：{error}"));
        }
    }
    let task = ensure_triage_followup(
        workbench,
        &project.id,
        &effort,
        &ticket_id,
        requirement_id.as_deref(),
        &execution_id,
    )?;
    workbench.notify_wake();
    Ok(json!({
        "project_id": project.id,
        "ticket": ticket_id,
        "effort": effort,
        "execution": record,
        "task_id": task.id,
        "task": super::tasks::task_to_json(&task),
        "dispatched": true,
    }))
}

pub(super) fn ensure_triage_followup(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    ticket_id: &str,
    requirement_id: Option<&str>,
    triage_execution: &str,
) -> Result<svcd_plugin::TaskInfo, String> {
    let prefix = triage_followup_prefix(project_id, effort, ticket_id);
    if let Some(existing) = workbench.running_task_with_prefix(TRIAGE_FOLLOWUP_TASK, &prefix) {
        return Ok(existing);
    }
    let base_key = format!("{prefix}{triage_execution}");
    // Completed 的基础键会被 BackgroundRuntime 复用；分诊续跑已结束但
    // execution 又回到运行态时，必须开启新一代任务才真正执行。
    let task_key = if workbench.has_task_with_key(TRIAGE_FOLLOWUP_TASK, &base_key) {
        format!("{base_key}:{}", now_ms())
    } else {
        base_key
    };
    let task_wb = workbench.clone();
    let task_project = project_id.to_string();
    let task_effort = effort.to_string();
    let task_ticket = ticket_id.to_string();
    let task_requirement = requirement_id.map(str::to_string);
    let task_execution = triage_execution.to_string();
    workbench.spawn_task(
        TRIAGE_FOLLOWUP_TASK,
        Some(&task_key),
        move |context| {
            triage_followup_task(
                &task_wb,
                &task_project,
                &task_effort,
                &task_ticket,
                task_requirement.as_deref(),
                &task_execution,
                &context,
            )
        },
    )
}

fn triage_followup_task(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    ticket_id: &str,
    requirement_id: Option<&str>,
    triage_execution: &str,
    context: &TaskContext,
) -> Result<Value, String> {
    let started = Instant::now();
    let mut saw_busy = false;
    let mut wake_seen = workbench.wake_generation();
    for round in 1..=28800_u64 {
        if context.cancel.is_cancelled() {
            ensure_needs_triage_label(
                workbench,
                project_id,
                effort,
                ticket_id,
                "分诊任务被取消",
            );
            return Ok(json!({
                "outcome": "cancelled",
                "ticket": ticket_id,
                "triage_execution": triage_execution,
                "rounds": round,
            }));
        }
        let record = agent::load_execution(workbench.paths(), triage_execution)?;
        match agent::execution_session_state(workbench, &record) {
            agent::ExecutionSessionState::Busy => {
                saw_busy = true;
            }
            agent::ExecutionSessionState::Missing => {
                ensure_needs_triage_label(
                    workbench,
                    project_id,
                    effort,
                    ticket_id,
                    "分诊会话已不存在",
                );
                finish_triage_execution(
                    workbench,
                    triage_execution,
                    "failed",
                    "session_missing",
                    Some("分诊会话已不存在，无法继续等待"),
                    None,
                )?;
                return Ok(json!({
                    "outcome": "session_missing",
                    "ticket": ticket_id,
                    "triage_execution": triage_execution,
                    "rounds": round,
                }));
            }
            agent::ExecutionSessionState::Idle
                if saw_busy || started.elapsed() >= Duration::from_secs(2) =>
            {
                let project = project(workbench.paths(), project_id)?;
                let tickets = tracker::ticket_rows_for_effort(workbench, &project, effort)?;
                let Some(ticket) = ticket_of(&tickets, ticket_id) else {
                    finish_triage_execution(
                        workbench,
                        triage_execution,
                        "failed",
                        "missing_ticket",
                        Some("分诊结束后票据已不存在"),
                        None,
                    )?;
                    return Ok(json!({
                        "outcome": "missing_ticket",
                        "ticket": ticket_id,
                        "triage_execution": triage_execution,
                        "rounds": round,
                    }));
                };
                let ticket_status = ticket.get("status").and_then(Value::as_str).unwrap_or("");
                if ticket_status != "todo" {
                    if let Some(existing) = dev_execution_for_ticket(
                        workbench,
                        project_id,
                        effort,
                        requirement_id,
                        ticket_id,
                    ) {
                        let handoff = existing["session_id"].as_str();
                        finish_triage_execution(
                            workbench,
                            triage_execution,
                            "completed",
                            "implemented",
                            None,
                            handoff,
                        )?;
                        return Ok(json!({
                            "outcome": "implemented",
                            "ticket": ticket_id,
                            "triage_execution": triage_execution,
                            "implementation": {
                                "project_id": project_id,
                                "ticket": ticket_id,
                                "effort": effort,
                                "execution": existing,
                                "reused": true,
                            },
                            "rounds": round,
                        }));
                    }
                    finish_triage_execution(
                        workbench,
                        triage_execution,
                        "completed",
                        "already_handled",
                        Some("票据已不在待实施状态，无需继续实施"),
                        None,
                    )?;
                    return Ok(json!({
                        "outcome": "already_handled",
                        "ticket": ticket_id,
                        "triage_execution": triage_execution,
                        "rounds": round,
                    }));
                }
                let ready = ticket.get("kind").and_then(Value::as_str) == Some("bug")
                    && ticket_has_label(ticket, "ready-for-agent")
                    && !ticket_has_label(ticket, "needs-triage");
                if !ready {
                    ensure_needs_triage_label(
                        workbench,
                        project_id,
                        effort,
                        ticket_id,
                        "分诊结束未标记 ready",
                    );
                    finish_triage_execution(
                        workbench,
                        triage_execution,
                        "completed",
                        "needs-human",
                        None,
                        None,
                    )?;
                    return Ok(json!({
                        "outcome": "needs-human",
                        "ticket": ticket_id,
                        "triage_execution": triage_execution,
                        "labels": ticket.get("labels").cloned().unwrap_or(json!([])),
                        "rounds": round,
                    }));
                }
                let implemented =
                    implement_ticket(workbench, &project, ticket_id, effort, requirement_id);
                match implemented {
                    Ok(value) => {
                        let handoff = value["execution"]["session_id"].as_str();
                        finish_triage_execution(
                            workbench,
                            triage_execution,
                            "completed",
                            "implemented",
                            None,
                            handoff,
                        )?;
                        return Ok(json!({
                            "outcome": "implemented",
                            "ticket": ticket_id,
                            "triage_execution": triage_execution,
                            "implementation": value,
                            "rounds": round,
                        }));
                    }
                    Err(error) => {
                        finish_triage_execution(
                            workbench,
                            triage_execution,
                            "completed",
                            "implement_failed",
                            Some(&error),
                            None,
                        )?;
                        return Err(format!("分诊已通过但自动继续实施失败：{error}"));
                    }
                }
            }
            agent::ExecutionSessionState::Idle
            | agent::ExecutionSessionState::Unknown => {}
        }
        workbench.wait_for_wake(
            &mut wake_seen,
            &context.cancel,
            Duration::from_secs(10),
        );
    }
    ensure_needs_triage_label(
        workbench,
        project_id,
        effort,
        ticket_id,
        "分诊等待超时",
    );
    finish_triage_execution(
        workbench,
        triage_execution,
        "completed",
        "timeout",
        Some("分诊等待超过最大轮次"),
        None,
    )?;
    Ok(json!({
        "outcome": "timeout",
        "ticket": ticket_id,
        "triage_execution": triage_execution,
    }))
}

fn dev_executions_for(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
) -> Vec<Value> {
    agent::list_executions(workbench.paths())
        .into_iter()
        .filter(|record| {
            record.get("project_id").and_then(Value::as_str) == Some(project_id)
                && record.get("stage").and_then(Value::as_str) == Some("development")
                && record
                    .get("ticket_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty())
                && record.get("effort").and_then(Value::as_str) == Some(effort)
                && record.get("requirement_id").and_then(Value::as_str)
                    == requirement_id
        })
        .collect()
}

fn dev_execution_for_ticket(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
    ticket_id: &str,
) -> Option<Value> {
    dev_executions_for(workbench, project_id, effort, requirement_id)
        .into_iter()
        .filter(|record| record.get("ticket_id").and_then(Value::as_str) == Some(ticket_id))
        .max_by_key(|record| {
            record
                .get("created_at_ms")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        })
}

fn ticket_lookup(tickets: &[Value]) -> BTreeMap<String, Value> {
    tickets
        .iter()
        .filter_map(|ticket| {
            ticket
                .get("id")
                .and_then(Value::as_str)
                .map(|id| (id.to_string(), ticket.clone()))
        })
        .collect()
}

fn execution_active(record: &Value) -> bool {
    if matches!(
        record.get("status").and_then(Value::as_str),
        Some("completed" | "failed" | "cancelled" | "interrupted")
    ) {
        return false;
    }
    record.get("session_running").and_then(Value::as_bool) == Some(true)
        || record.get("session_pending").and_then(Value::as_bool) == Some(true)
        || (record.get("dispatched").and_then(Value::as_bool) == Some(true)
            && record.get("status").and_then(Value::as_str) == Some("running"))
}

fn execution_has_prior_dispatch(record: &Value) -> bool {
    record.get("dispatched").and_then(Value::as_bool) == Some(true)
        || record.get("started_at_ms").and_then(Value::as_u64).is_some()
}

fn execution_recovery_prompt(record: &Value) -> Option<String> {
    record
        .get("recovery_prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// 返回 (是否 retry_turn, 本次要发送的提示, 实际派发模式)。
fn execution_dispatch_choice(record: &Value, ticket_prompt: &str) -> (bool, String, &'static str) {
    if let Some(recovery_prompt) = execution_recovery_prompt(record) {
        return (false, recovery_prompt, "chat_recovery");
    }
    if execution_has_prior_dispatch(record) {
        (true, ticket_prompt.to_string(), "retry_turn")
    } else {
        (false, ticket_prompt.to_string(), "chat")
    }
}

fn retry_turn_has_no_user_input(error: &str) -> bool {
    error.contains("没有可重试的用户输入")
}

/// 失败票据上待派发的 AI 恢复提示。`handle_failure_decision` 写入，下一次
/// ticket_start/dispatch_ticket/work_item_implement 读取；成功派发后清除。
pub(super) fn failure_recovery_prompt(
    project: &Project,
    requirement_id: &str,
    ticket_id: &str,
    ticket_title: &str,
    failure_reason: &str,
) -> String {
    let reason = failure_reason.trim();
    let reason = if reason.is_empty() {
        "（上游未提供失败原因）"
    } else {
        reason
    };
    let title = ticket_title.trim();
    let ticket = if title.is_empty() {
        ticket_id.to_string()
    } else {
        format!("{ticket_id} {title}")
    };
    let requirement = if requirement_id.trim().is_empty() {
        "（未提供）"
    } else {
        requirement_id.trim()
    };
    format!(
        "【失败恢复：AI 分析/修复后重试】\n项目：{}（{}）\n需求：{}\n票据：{}\n\n上游记录的失败原因：\n{}\n\n请先分析上述失败原因，修复项目侧可修复的问题，然后继续完成这张票据，按要求重新验证并收尾（完成后调用 wb_dev_ticket_finish）。不要只复述错误或停在这里，也不要重复已经完成的代码工作；如果确实需要用户决定，按工作台 question 流程提出。若确认是平台/宿主工具缺陷且无法在项目内解决，不要在平台内部继续排查或逆向已安装插件，记录明确错误与证据并按工作台失败流程收尾。",
        project.title,
        project.id,
        requirement,
        ticket,
        reason
    )
}

fn clear_recovery_fields(record: &mut Value) {
    if let Some(object) = record.as_object_mut() {
        object.remove("recovery_prompt");
        object.remove("recovery_set_at_ms");
    }
}

fn apply_recovery_fields(record: &mut Value, prompt: Option<&str>) {
    match prompt.map(str::trim).filter(|value| !value.is_empty()) {
        Some(prompt) => {
            record["recovery_prompt"] = json!(prompt);
            record["recovery_set_at_ms"] = json!(now_ms());
        }
        None => clear_recovery_fields(record),
    }
}

/// 按 execution id 写入/清除待派发 AI 恢复提示；记录不存在返回 false。
pub(super) fn set_execution_recovery(
    workbench: &Workbench,
    execution_id: &str,
    prompt: Option<&str>,
) -> Result<bool, String> {
    let paths = workbench.paths();
    let Ok(mut record) = agent::load_execution(paths, execution_id) else {
        return Ok(false);
    };
    apply_recovery_fields(&mut record, prompt);
    record["updated_at_ms"] = json!(now_ms());
    agent::save_execution(paths, &execution_id, &record)?;
    Ok(true)
}

/// 写入或清除某票据 execution 的待派发 AI 恢复提示；找不到 execution 返回 false。
pub(super) fn set_ticket_recovery(
    workbench: &Workbench,
    project: &Project,
    effort: &str,
    ticket_id: &str,
    prompt: Option<&str>,
) -> Result<bool, String> {
    let Some(record) = find_dev_execution(workbench.paths(), project, effort, ticket_id) else {
        return Ok(false);
    };
    let Some(execution_id) = record.get("id").and_then(Value::as_str) else {
        return Ok(false);
    };
    set_execution_recovery(workbench, execution_id, prompt)
}

/// 显式“实施/重新启动流程”时恢复孤儿的 `doing + failed/interrupted/cancelled`
/// 票据：写入带原因的恢复提示、重排队为 todo，随后由正常 dev-run 用新 chat 派发。
/// 只在用户显式启动流程时调用，不在每轮 dev_tick 自动重试。
pub(super) fn requeue_stalled_tickets_for_restart(
    workbench: &Workbench,
    project: &Project,
    effort: &str,
    requirement_id: &str,
) -> Result<Vec<String>, String> {
    let paths = workbench.paths();
    let tickets = tracker::ticket_rows_for_effort(workbench, project, effort)?;
    let mut requeued = Vec::new();
    for ticket in tickets {
        if ticket["status"].as_str() != Some("doing") {
            continue;
        }
        let ticket_id = ticket["id"].as_str().unwrap_or("").to_string();
        let Some(record) = find_dev_execution(paths, project, effort, &ticket_id) else {
            continue;
        };
        if !matches!(
            record["status"].as_str(),
            Some("failed" | "interrupted" | "cancelled")
        ) {
            continue;
        }
        // 以 Agent 实时状态为准：流程取消后 execution 文件里的 session_running
        // 可能是陈旧 true，而会话实际已空闲；反过来正在跑的会话也不能被重排。
        if !agent::execution_session_idle(workbench, &record) {
            continue;
        }
        let Some(execution_id) = record["id"].as_str().map(str::to_string) else {
            continue;
        };
        let reason = record
            .get("error")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                record
                    .get("last_dispatch_error")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
            })
            .unwrap_or("票据上次运行未完成，需求流程重新启动");
        let title = ticket["title"].as_str().unwrap_or("");
        let prompt = failure_recovery_prompt(
            project,
            requirement_id,
            &ticket_id,
            title,
            reason,
        );
        set_execution_recovery(workbench, &execution_id, Some(&prompt))?;
        if let Err(error) = tracker::mark_ticket_status_for_effort(
            workbench,
            project,
            effort,
            &ticket_id,
            "todo",
        ) {
            // 票据状态未变时撤销恢复提示；若状态已重排、仅提交失败，保留提示供下次显式启动恢复。
            let _ = set_execution_recovery(workbench, &execution_id, None);
            return Err(error);
        }
        commit(
            &project.workspace,
            &format!("chore: requeue stalled ticket {ticket_id}"),
        )?;
        requeued.push(ticket_id);
    }
    if !requeued.is_empty() {
        workbench.notify_wake();
    }
    Ok(requeued)
}

/// 工作台 Agent 回合参数：首次 chat 带 prompt，已有的派发历史用 retry_turn 不带 prompt；
/// `max_model_steps` 按配置写入，配置为不限（0）时省略让 agent 使用缺省不限。
fn agent_turn_arguments(
    retry: bool,
    session_id: &str,
    prompt: &str,
    max_model_steps: Option<usize>,
) -> Value {
    let mut arguments = if retry {
        json!({ "session_id": session_id })
    } else {
        json!({ "session_id": session_id, "prompt": prompt })
    };
    if let Some(limit) = max_model_steps {
        arguments["max_model_steps"] = json!(limit);
    }
    arguments
}

/// 首次派发写入完整的 `/implement` 提示；已有派发历史的重试续接原会话，不重复追加用户消息。
fn call_agent_turn(
    workbench: &Workbench,
    retry: bool,
    session_id: &str,
    prompt: &str,
) -> Result<Value, String> {
    let arguments = agent_turn_arguments(
        retry,
        session_id,
        prompt,
        workbench.max_model_steps(),
    );
    workbench.agent.call(
        if retry { "retry_turn" } else { "chat" },
        arguments,
    )
}

/// 按 execution 状态派发：AI 恢复提示强制走新 chat；普通重试先用 retry_turn，
/// 若 Agent 明确表示没有可重试的用户输入，则回退到当前票据渲染 prompt 的 chat。
fn dispatch_agent_turn(
    workbench: &Workbench,
    record: &Value,
    session_id: &str,
    ticket_prompt: &str,
) -> Result<(Value, &'static str), String> {
    let (retry, prompt, mode) = execution_dispatch_choice(record, ticket_prompt);
    match call_agent_turn(workbench, retry, session_id, &prompt) {
        Ok(value) => Ok((value, mode)),
        Err(error) if retry && retry_turn_has_no_user_input(&error) => call_agent_turn(
            workbench,
            false,
            session_id,
            ticket_prompt,
        )
        .map(|value| (value, "chat_retry_fallback")),
        Err(error) => Err(error),
    }
}

/// 处理一个开发会话的审批、提问 Decision 与一次回写，返回宿主最新状态。
fn process_execution_step(
    workbench: &Workbench,
    project_id: &str,
    execution_id: &str,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let record = agent::load_execution(paths, execution_id)?;
    let session_id = record
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let listed = decisions::list(paths, &json!({ "project_id": project_id }))?;
    for decision in listed["decisions"].as_array().into_iter().flatten() {
        let source = decision.get("source").and_then(Value::as_str);
        if !matches!(source, Some("agent.approval" | "agent.question"))
            || decision.get("status").and_then(Value::as_str) != Some("resolved")
            || decision["links"]["session_id"].as_str() != Some(session_id.as_str())
        {
            continue;
        }
        let Some(decision_id) = decision.get("id").and_then(Value::as_str) else {
            continue;
        };
        let _ = agent::apply_decision(
            workbench,
            &json!({ "project_id": project_id, "decision_id": decision_id }),
        );
    }
    agent::execution_get(
        workbench,
        &json!({ "project_id": project_id, "execution_id": execution_id }),
    )
}

fn sync_execution(
    workbench: &Workbench,
    project_id: &str,
    mut record: Value,
    tickets: &BTreeMap<String, Value>,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let execution_id = record["id"].as_str().unwrap_or("").to_string();
    let ticket_id = record["ticket_id"].as_str().unwrap_or("").to_string();
    let ticket_status = tickets
        .get(&ticket_id)
        .and_then(|ticket| ticket.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let status = process_execution_step(workbench, project_id, &execution_id)?;
    let running = status["session_status"]["running"] == json!(true);
    let pending = status["pending_approvals"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
        || status["pending_interactions"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty());
    let now = now_ms();
    record["session_running"] = json!(running);
    record["session_pending"] = json!(pending);
    if ticket_status == "done" {
        // 票据已关：收尾后的“下一张票”提问不进入待办，也不阻塞 dev_run。
        let _ = agent::interaction_check(
            workbench,
            &json!({ "project_id": project_id, "execution_id": execution_id, "apply": true }),
        );
        if record["status"].as_str() != Some("completed") {
            record["status"] = json!("completed");
            record["completed_at_ms"] = json!(now);
        }
        record["error"] = Value::Null;
        record["session_pending"] = json!(false);
    } else if running || pending {
        if !matches!(
            record["status"].as_str(),
            Some("failed" | "completed" | "interrupted")
        ) {
            record["status"] = json!("running");
        }
    } else if record["dispatched"].as_bool() == Some(true)
        && !matches!(
            record["status"].as_str(),
            Some("failed" | "completed" | "interrupted")
        )
    {
        let started = record["started_at_ms"].as_u64().unwrap_or(0);
        if started > 0 && now.saturating_sub(started) > DEV_RUN_GRACE_MS {
            let reason = format!(
                "开发会话已结束但票据 {ticket_id} 尚未完成（agent 未调用 wb_dev_ticket_finish）"
            );
            let _ = ticket_fail(
                workbench,
                &json!({
                    "project_id": project_id,
                    "ticket_id": ticket_id,
                    "requirement_id": record.get("requirement_id").cloned().unwrap_or(Value::Null),
                    "effort": record.get("effort").cloned().unwrap_or(Value::Null),
                    "reason": reason,
                    "execution_id": execution_id,
                }),
            );
            record["status"] = json!("failed");
            record["error"] = json!(reason);
            record["session_running"] = json!(false);
            record["session_pending"] = json!(false);
        }
    }
    record["last_checked_at_ms"] = json!(now);
    record["updated_at_ms"] = json!(now);
    agent::save_execution(paths, &execution_id, &record)?;
    Ok(record)
}

pub(super) fn dev_run_task_prefix(run_id: &str) -> String {
    format!("dev-run:{run_id}:")
}

static ENSURE_DEV_RUN_LOCK: StdMutex<()> = StdMutex::new(());

fn dev_run_task_running(workbench: &Workbench, run_id: &str) -> bool {
    let prefix = dev_run_task_prefix(run_id);
    workbench
        .tasks_list()
        .ok()
        .and_then(|listed| listed["tasks"].as_array().cloned())
        .is_some_and(|rows| {
            rows.iter().any(|task| {
                task["kind"] == json!("workbench.dev-run")
                    && task["state"] == json!("running")
                    && task["idempotency_key"]
                        .as_str()
                        .is_some_and(|key| key.starts_with(&prefix))
            })
        })
}

/// 插件重启会中断 dev-run 后台任务，但 flow 仍暂停在 `dev_wait` 等
/// `development.done`；对这类活跃 run 重新拉起任务（等待 Decision 或继续派票）。
pub(super) fn ensure_dev_run_for_run(
    workbench: &Workbench,
    host: &dyn FlowHost,
    run_id: &str,
) -> Result<Option<Value>, String> {
    let _guard = ENSURE_DEV_RUN_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if dev_run_task_running(workbench, run_id) {
        return Ok(None);
    }
    let view = host.get_run(json!({ "id": run_id }))?;
    if super::stop::stop_status_for_run(&view).is_some() {
        return Ok(None);
    }
    if view.get("status").and_then(Value::as_str) != Some("paused")
        || view.get("pause_node").and_then(Value::as_str) != Some("dev_wait")
    {
        return Ok(None);
    }
    let input = view.get("input").cloned().unwrap_or(json!({}));
    let Some(project_id) = input.get("project_id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let mut arguments = json!({
        "project_id": project_id,
        "run_id": run_id,
        "interval_ms": 15000,
        "max_rounds": 28800,
    });
    if let Some(requirement_id) = input.get("requirement_id").and_then(Value::as_str) {
        arguments["requirement_id"] = json!(requirement_id);
    }
    if let Some(effort) = input.get("effort").and_then(Value::as_str) {
        arguments["effort"] = json!(effort);
    }
    let started = run(workbench, &arguments)?;
    Ok(Some(json!({
        "run_id": run_id,
        "task_id": started["task_id"],
        "state": started["state"],
    })))
}

/// 启动与 Decision 解决共用的 dev-run 恢复扫描：只处理暂停在 dev_wait 的 pipeline run。
pub fn recover_dev_runs(workbench: &Workbench, host: &dyn FlowHost) -> Result<Value, String> {
    let listed = host.list_runs(json!({ "flow": "webxui.workbench.pipeline", "limit": 1000 }))?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let mut recovered = Vec::new();
    let mut skipped = Vec::new();
    for row in runs {
        if row.get("status").and_then(Value::as_str) != Some("paused") {
            continue;
        }
        let Some(run_id) = row
            .get("run_id")
            .or_else(|| row.get("id"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        match ensure_dev_run_for_run(workbench, host, run_id) {
            Ok(Some(started)) => recovered.push(started),
            Ok(None) => {}
            Err(error) => skipped.push(json!({ "run_id": run_id, "error": error })),
        }
    }
    Ok(json!({ "recovered": recovered, "skipped": skipped }))
}

fn dev_run_task_key(run_id: &str) -> Option<String> {
    if run_id.is_empty() {
        None
    } else {
        Some(format!("{}{}", dev_run_task_prefix(run_id), now_ms()))
    }
}

fn awaiting_failure_decision(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
) -> Result<bool, String> {
    Ok(super::pending_failure_decisions(workbench, project_id)?
        .iter()
        .any(|row| {
            row.effort.as_deref() == Some(effort)
                && requirement_id
                    .is_none_or(|req| row.requirement_id.as_deref() == Some(req))
        }))
}

fn dispatch_ticket(
    workbench: &Workbench,
    project_id: &str,
    ticket: &Value,
    effort: &str,
    requirement_id: Option<&str>,
    run_id: Option<&str>,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let ticket_id = ticket["id"].as_str().unwrap_or("").to_string();
    let started = ticket_start(
        workbench,
        &json!({
            "project_id": project_id,
            "ticket_id": ticket_id,
            "effort": effort,
            "requirement_id": requirement_id,
            "run_id": run_id,
        }),
    )?;
    let execution_id = started["execution"]["id"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let session_id = started["execution"]["session_id"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let prompt = started["prompt"].as_str().unwrap_or("").to_string();
    let mut record = agent::load_execution(paths, &execution_id)?;
    record["status"] = json!("open");
    record["dispatched"] = json!(false);
    record["session_running"] = json!(false);
    record["session_pending"] = json!(false);
    if let Some(object) = record.as_object_mut() {
        object.remove("error");
        object.remove("completed_at_ms");
    }
    let now = now_ms();
    match dispatch_agent_turn(workbench, &record, &session_id, &prompt) {
        Ok((_, dispatch_mode)) => {
            record["status"] = json!("running");
            record["dispatched"] = json!(true);
            record["started_at_ms"] = json!(now);
            record["session_running"] = json!(true);
            record["dispatch_attempts"] = json!(0);
            record["last_dispatch_mode"] = json!(dispatch_mode);
            record["last_dispatch_error"] = Value::Null;
            clear_recovery_fields(&mut record);
            record["updated_at_ms"] = json!(now);
            agent::save_execution(paths, &execution_id, &record)?;
            Ok(json!({
                "ticket_id": ticket_id,
                "execution_id": execution_id,
                "session_id": session_id,
                "started": true,
            }))
        }
        Err(error) => {
            let concurrency_limited = error.contains("最大并发会话数")
                || error.contains("max concurrent")
                || error.contains("max_concurrent");
            let attempts = if concurrency_limited {
                record["dispatch_attempts"].as_u64().unwrap_or(0)
            } else {
                record["dispatch_attempts"].as_u64().unwrap_or(0) + 1
            };
            record["dispatch_attempts"] = json!(attempts);
            record["last_dispatch_error"] = json!(error);
            record["dispatched"] = json!(false);
            record["session_running"] = json!(false);
            record["session_pending"] = json!(false);
            if !concurrency_limited && attempts >= 20 {
                let reason = format!("开发会话启动失败（{attempts} 次）：{error}");
                let _ = ticket_fail(
                    workbench,
                    &json!({
                        "project_id": project_id,
                        "ticket_id": ticket_id,
                        "reason": reason,
                        "execution_id": execution_id,
                    }),
                );
                record["status"] = json!("failed");
                record["error"] = json!(reason);
            } else if record["status"].as_str() != Some("failed") {
                record["status"] = json!("open");
            }
            record["updated_at_ms"] = json!(now_ms());
            agent::save_execution(paths, &execution_id, &record)?;
            Ok(json!({
                "ticket_id": ticket_id,
                "execution_id": execution_id,
                "session_id": session_id,
                "started": false,
                "error": error,
                "concurrency_limited": concurrency_limited,
            }))
        }
    }
}

/// 开发调度的一轮：同步所有会话的审批/提问/回写，为已解锁票据启动独立会话。
pub(super) fn dev_tick_once(workbench: &Workbench, project_id: &str) -> Result<Value, String> {
    let project = project(workbench.paths(), project_id)?;
    dev_tick_for(workbench, project_id, &project.slug, None, None)
}

fn dev_tick_for(
    workbench: &Workbench,
    project_id: &str,
    effort: &str,
    requirement_id: Option<&str>,
    run_id: Option<&str>,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let project = project(paths, project_id)?;
    require_complex(&project)?;
    let initial_tickets = tracker::ticket_rows_for_effort(workbench, &project, effort)?;
    let initial_lookup = ticket_lookup(&initial_tickets);
    let serial = serial_dispatch_enabled(workbench, &project);
    let mut synced = Vec::new();
    let initial_records = dev_executions_for(workbench, project_id, effort, requirement_id);
    let latest_by_session: BTreeMap<String, String> = initial_records
        .iter()
        .filter_map(|record| {
            let session_id = record.get("session_id").and_then(Value::as_str)?;
            let execution_id = record.get("id").and_then(Value::as_str)?;
            Some((session_id.to_string(), execution_id.to_string()))
        })
        .collect();
    for record in initial_records {
        // 串行开发中一个 session 可能有多张票的 execution。只同步最新记录，
        // 避免旧票的“已完成”逻辑把新票正在等待的提问 Decision 当成过期项取消。
        if let Some(session_id) = record.get("session_id").and_then(Value::as_str) {
            if latest_by_session.get(session_id).map(String::as_str)
                != record.get("id").and_then(Value::as_str)
            {
                continue;
            }
        }
        synced.push(sync_execution(workbench, project_id, record, &initial_lookup)?);
    }
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, effort)?;
    let execution_by_ticket: BTreeMap<String, Value> = synced
        .iter()
        .filter_map(|record| {
            record["ticket_id"]
                .as_str()
                .map(|id| (id.to_string(), record.clone()))
        })
        .collect();
    let mut dispatched = BTreeSet::new();
    let mut dispatch_errors = Vec::new();
    let mut serial_blocked = false;
    let serial_session_busy = serial
        && synced.iter().any(|record| {
            record.get("session_running").and_then(Value::as_bool) == Some(true)
                || record.get("session_pending").and_then(Value::as_bool) == Some(true)
        });
    if serial {
        let any_active = synced.iter().any(execution_active);
        if let Some(ticket) = tickets
            .iter()
            .find(|ticket| ticket["status"].as_str() != Some("done"))
        {
            let ticket_id = ticket["id"].as_str().unwrap_or("").to_string();
            let status = ticket["status"].as_str().unwrap_or("");
            let ready = ticket["ready"].as_bool() == Some(true);
            let execution = execution_by_ticket.get(&ticket_id);
            let dispatchable = matches!(status, "todo" | "doing")
                && !(status == "todo" && !ready)
                && !(status == "doing"
                    && execution.is_some_and(|record| {
                        matches!(record["status"].as_str(), Some("failed" | "completed"))
                    }));
            if any_active || serial_session_busy || !dispatchable {
                // 当前票还在运行/收尾，或处于 blocked/未 ready/失败待恢复：
                // 严格停下，不越过它去派发后面的票。
                serial_blocked = !any_active && !serial_session_busy && !dispatchable;
            } else {
                match dispatch_ticket(
                    workbench,
                    project_id,
                    ticket,
                    effort,
                    requirement_id,
                    run_id,
                ) {
                    Ok(result) => {
                        if result["started"] != json!(true) {
                            if let Some(error) = result.get("error").and_then(Value::as_str) {
                                dispatch_errors
                                    .push(json!({ "ticket_id": ticket_id, "error": error }));
                            }
                        }
                        dispatched.insert(ticket_id);
                    }
                    Err(error) => {
                        dispatch_errors.push(json!({ "ticket_id": ticket_id, "error": error }));
                    }
                }
            }
        }
    } else {
        for ticket in &tickets {
            let ticket_id = ticket["id"].as_str().unwrap_or("").to_string();
            let status = ticket["status"].as_str().unwrap_or("");
            let ready = ticket["ready"].as_bool() == Some(true);
            if status != "todo" && status != "doing" {
                continue;
            }
            if status == "todo" && !ready {
                continue;
            }
            let execution = execution_by_ticket.get(&ticket_id);
            if execution.is_some_and(execution_active) {
                continue;
            }
            if status == "doing"
                && execution.is_some_and(|record| {
                    matches!(record["status"].as_str(), Some("failed" | "completed"))
                })
            {
                continue;
            }
            match dispatch_ticket(workbench, project_id, ticket, effort, requirement_id, run_id) {
                Ok(result) => {
                    if result["started"] != json!(true) {
                        if let Some(error) = result.get("error").and_then(Value::as_str) {
                            dispatch_errors.push(json!({ "ticket_id": ticket_id, "error": error }));
                        }
                    }
                    let concurrency_limited = result["concurrency_limited"] == json!(true);
                    dispatched.insert(ticket_id);
                    // 并发只由 agent 的 max_concurrent_sessions 控制；本轮的拒绝对
                    // 后续票同样成立，先停止派发，下一轮再重试。
                    if concurrency_limited {
                        break;
                    }
                }
                Err(error) => {
                    dispatch_errors.push(json!({ "ticket_id": ticket_id, "error": error }));
                }
            }
        }
    }
    let tickets = tracker::ticket_rows_for_effort(workbench, &project, effort)?;
    let execs = dev_executions_for(workbench, project_id, effort, requirement_id);
    let active_count = execs.iter().filter(|record| execution_active(record)).count();
    let ready_count = tickets
        .iter()
        .filter(|ticket| {
            ticket["status"].as_str() == Some("todo") && ticket["ready"].as_bool() == Some(true)
        })
        .count();
    let open_count = execs
        .iter()
        .filter(|record| {
            record["status"].as_str() == Some("open")
                && record["dispatched"].as_bool() != Some(true)
        })
        .count();
    let all_done = !tickets.is_empty()
        && tickets
            .iter()
            .all(|ticket| ticket["status"].as_str() == Some("done"));
    let done = all_done && active_count == 0;
    let stalled = if serial {
        !all_done
            && active_count == 0
            && open_count == 0
            && serial_blocked
            && !serial_session_busy
    } else {
        !all_done && active_count == 0 && ready_count == 0 && open_count == 0
    };
    let sessions: Vec<Value> = execs
        .iter()
        .map(|record| {
            json!({
                "ticket_id": record["ticket_id"],
                "execution_id": record["id"],
                "session_id": record["session_id"],
                "status": record["status"],
                "active": execution_active(record),
                "dispatched": record["dispatched"],
            })
        })
        .collect();
    Ok(json!({
        "done": done,
        "stalled": stalled,
        "all_done": all_done,
        "active": active_count,
        "ready": ready_count,
        "open": open_count,
        "serial": serial,
        "serial_session_busy": serial_session_busy,
        "tickets": {
            "total": tickets.len(),
            "done": tickets.iter().filter(|t| t["status"] == json!("done")).count(),
            "doing": tickets.iter().filter(|t| t["status"] == json!("doing")).count(),
            "blocked": tickets.iter().filter(|t| t["status"] == json!("blocked")).count(),
            "todo": tickets.iter().filter(|t| t["status"] == json!("todo")).count(),
        },
        "sessions": sessions,
        "dispatched": dispatched.into_iter().collect::<Vec<_>>(),
        "dispatch_errors": dispatch_errors,
    }))
}

const DEV_RUN_GRACE_MS: u64 = 2500;

/// `wb_dev_run`：后台循环调度已解锁票据（默认一票一会话、可并发；串行配置下同一
/// 需求共用一个 worktree/会话、一次一张），全部完成/卡住后
/// 向 flow 发 `development.done` 信号。flow 的 `dev_run -> dev_wait -> dev_check`
/// 保持等待/门禁语义。
pub fn run(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?.to_string();
    let project = project(paths, &project_id)?;
    require_complex(&project)?;
    let effort = super::requirements::scope_effort(&project, object)?;
    let requirement_id = requirement_id_of(object);
    let run_id = object
        .get("run_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let interval = object
        .get("interval_ms")
        .and_then(Value::as_u64)
        .unwrap_or(15_000)
        .clamp(50, 60_000);
    let max_rounds = object
        .get("max_rounds")
        .and_then(Value::as_u64)
        .unwrap_or(28_800)
        .clamp(1, 1_000_000);
    let signal_key = format!("{run_id}-development-done-{}", now_ms());
    let wb = workbench.clone();
    let project_for_task = project_id.clone();
    let effort_for_task = effort.clone();
    let requirement_for_task = requirement_id.clone();
    let run_for_task = run_id.clone();
    let task_key = dev_run_task_key(&run_id);
    let task = workbench.spawn_task(
        "workbench.dev-run",
        task_key.as_deref(),
        move |context| {
            let mut result: Result<Value, String> = Ok(json!({}));
            let mut finished = false;
            let mut last = json!({});
            let mut wake_seen = wb.wake_generation();
            let fallback = Duration::from_millis(interval);
            for round in 1..=max_rounds {
                if context.cancel.is_cancelled() {
                    result = Ok(json!({
                        "done": false,
                        "stalled": false,
                        "cancelled": true,
                        "rounds": round,
                        "last": last,
                    }));
                    finished = true;
                    break;
                }
                // 即使 flow 停止事件丢失/瞬时查询失败，也在每轮派发前回查 run；
                // 发现已停止就执行同一停止协调，避免继续为已取消 run 派票。
                if !run_for_task.is_empty() {
                    if let Ok(run) = wb.host_flow_run(&run_for_task) {
                        if super::stop::stop_status_for_run(&run).is_some() {
                            let _ = super::stop::apply_flow_stop(
                                &wb,
                                &run_for_task,
                                &run,
                                &json!({"run_id": run_for_task.as_str(), "status": run["status"].clone()}),
                            );
                            result = Ok(json!({
                                "done": false,
                                "stalled": false,
                                "cancelled": true,
                                "run_stopped": true,
                                "rounds": round,
                                "last": last,
                            }));
                            finished = true;
                            break;
                        }
                    }
                }
                match dev_tick_for(
                    &wb,
                    &project_for_task,
                    &effort_for_task,
                    requirement_for_task.as_deref(),
                    Some(run_for_task.as_str()),
                ) {
                    Ok(value) => {
                        last = value.clone();
                        if value["done"] == json!(true) {
                            result = Ok(value);
                            finished = true;
                            break;
                        }
                        if value["stalled"] == json!(true) {
                            match awaiting_failure_decision(
                                &wb,
                                &project_for_task,
                                &effort_for_task,
                                requirement_for_task.as_deref(),
                            ) {
                                Ok(true) => {
                                    // 失败票据待处理期间保持 dev_run 存活，flow 停在
                                    // dev_wait，等 Decision 解决后继续同一条 run。
                                    last["awaiting_decision"] = json!(true);
                                }
                                Ok(false) => {
                                    result = Ok(value);
                                    finished = true;
                                    break;
                                }
                                Err(error) => {
                                    // 读失败票据 Decision 瞬时失败时不能直接判 flow 失败；
                                    // 记 warning 后按等待处理，下一轮/兜底继续检查。
                                    log_warn!("检查失败票据 Decision 失败，继续等待：{error}");
                                    last["awaiting_decision"] = json!(true);
                                    last["decision_check_error"] = json!(error);
                                }
                            }
                        }
                    }
                    Err(error) => {
                        result = Err(error);
                        finished = true;
                        break;
                    }
                }
                if round == max_rounds {
                    break;
                }
                match wb.wait_for_wake(&mut wake_seen, &context.cancel, fallback) {
                    WakeResult::Woken | WakeResult::Timeout => {}
                    WakeResult::Cancelled => {
                        result = Ok(json!({
                            "done": false,
                            "stalled": false,
                            "cancelled": true,
                            "rounds": round,
                            "last": last,
                        }));
                        finished = true;
                        break;
                    }
                }
            }
            if !finished {
                result = Ok(json!({
                    "done": false,
                    "stalled": false,
                    "reason": "max_rounds",
                    "rounds": max_rounds,
                    "last": last,
                }));
            }
            if result
                .as_ref()
                .is_ok_and(|value| value.get("done").and_then(Value::as_bool) == Some(true))
            {
                let worktree_cleanup = cleanup_finished_worktrees(
                    &wb,
                    &project_for_task,
                    &effort_for_task,
                    requirement_for_task.as_deref(),
                );
                if !worktree_cleanup.is_empty() {
                    let unresolved: Vec<Value> = worktree_cleanup
                        .iter()
                        .filter(|row| row["cleanup"]["removed"].as_bool() != Some(true))
                        .cloned()
                        .collect();
                    if !unresolved.is_empty() {
                        log_warn!(
                            "开发完成后补扫 worktree 仍有 {} 项未清理：{}",
                            unresolved.len(),
                            json!(unresolved)
                        );
                    }
                    if let Ok(value) = result.as_mut() {
                        if let Some(object) = value.as_object_mut() {
                            object.insert(
                                "worktree_cleanup".to_string(),
                                json!(worktree_cleanup),
                            );
                        }
                    }
                }
                if let Ok(project_record) = super::store::project(&wb.paths(), &project_for_task) {
                    if let Err(error) =
                        super::release::ensure_pending_record(&wb, &project_record)
                    {
                        log_warn!("开发完成后刷新待发布记录失败：{error}");
                    }
                }
            }
            if !run_for_task.is_empty() {
                let payload = match &result {
                    Ok(value) => json!({
                        "signal": "development.done",
                        "key": signal_key,
                        "source": "workbench.dev_run",
                        "ok": value["done"] == json!(true),
                        "stalled": value["stalled"] == json!(true),
                        "reason": value["reason"],
                        "last": value,
                    }),
                    Err(error) => json!({
                        "signal": "development.done",
                        "key": signal_key,
                        "source": "workbench.dev_run",
                        "ok": false,
                        "error": error,
                    }),
                };
                let _ = wb.signal_run(
                    &run_for_task,
                    "development.done",
                    &signal_key,
                    payload,
                );
            }
            result
        },
    )?;
    Ok(json!({
        "accepted": true,
        "task_id": task.id,
        "state": task.state,
        "project_id": project_id,
        "interval_ms": interval,
        "max_rounds": max_rounds,
    }))
}

/// 阶段门禁检查：在进入人类门/编辑等待前校验工作区事实（工件/票据/原型 pages）。
pub fn stage_check(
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
    let stage = require_string(object, "stage")?.to_string();
    let effort = super::requirements::scope_effort(&project, object)?;
    let requirement_id = requirement_id_of(object);
    match stage.as_str() {
        "requirement" => {
            if let Some(id) = requirement_id.as_deref() {
                let rows = super::requirements::load_rows(&project)?;
                if !rows.iter().any(|row| row.get("id").and_then(Value::as_str) == Some(id)) {
                    return Err(format!("需求不存在：{id}"));
                }
            } else {
                artifacts::artifact_get(
                    paths,
                    &json!({ "project_id": project.id, "kind": "requirement" }),
                )?;
            }
            let snapshot = tracker::snapshot(workbench, &project)?;
            if tracker::spec_doc_for(&snapshot, &effort).is_none() {
                return Err(
                    "需求阶段缺少 deck spec：请在项目 deck tracker 的 spec.md 写规格".to_string(),
                );
            }
            Ok(json!({
                "ok": true,
                "stage": "requirement",
                "effort": effort,
                "requirement_id": requirement_id,
                "artifacts": ["requirement", "spec"],
                "revision": current_revision(&project.workspace),
                "tracker": "deck",
            }))
        }
        "spec" => {
            if requirement_id.is_none() {
                artifacts::artifact_get(
                    paths,
                    &json!({ "project_id": project.id, "kind": "requirement" }),
                )?;
            }
            let snapshot = tracker::snapshot(workbench, &project)?;
            if tracker::spec_doc_for(&snapshot, &effort).is_none() {
                return Err(
                    "规格复核阶段缺少 deck spec：请先修复并写入 spec.md".to_string(),
                );
            }
            let tickets = tracker::ticket_rows_for_slug(&snapshot, &effort);
            if tickets.is_empty() {
                return Err(
                    "规格复核后还没有 deck 实施票：请用 to-tickets 建 spec-ticket".to_string(),
                );
            }
            let open = tickets
                .iter()
                .filter(|ticket| ticket.get("status").and_then(Value::as_str) != Some("done"))
                .count();
            if open == 0 {
                return Err("规格复核后票据全部已完成，但没有可开发的票据".to_string());
            }
            Ok(json!({
                "ok": true,
                "stage": "spec",
                "artifacts": ["requirement", "spec"],
                "tickets": { "total": tickets.len(), "open": open },
                "revision": current_revision(&project.workspace),
                "tracker": "deck",
            }))
        }
        "prototype" => {
            let pages = super::source_baseline::pages(&project.workspace)?;
            if pages.is_empty() {
                return Err("webxui/pages 里没有 Svelte 页面；原型阶段需要写 webxui/pages/*.svelte".to_string());
            }
            let invalid = crate::svelte_components::invalid_components(&project.workspace)?;
            if !invalid.is_empty() {
                return Err(format!(
                    "组件清单校验失败：{} 个组件缺少或非法 component.json",
                    invalid.len()
                ));
            }
            let page_source_hash = super::source_baseline::page_source_hash(&project.workspace)?;
            let mut confirmed = requirement_id
                .as_deref()
                .map(|id| super::prototype::has_confirmation_for(&project, id))
                .unwrap_or_else(|| super::prototype::has_confirmation(&project));
            let mut auto_confirm = Value::Null;
            if !confirmed && !project.skips_prototype() {
                if let Some(requirement_id) = requirement_id.as_deref() {
                    let policy = super::store::auto_approval_for(paths, &project.id);
                    if policy.pointer("/gates/G2").and_then(Value::as_bool) == Some(true) {
                        match agent::latest_execution_for_stage(
                            paths,
                            &project.id,
                            "prototype",
                            requirement_id,
                        ) {
                            Some(execution)
                                if agent::execution_session_idle(workbench, &execution) =>
                            {
                                match super::source_baseline::auto_confirm_requirement(
                                    workbench,
                                    host,
                                    paths,
                                    &project,
                                    requirement_id,
                                ) {
                                    Ok(result) => {
                                        confirmed =
                                            result.get("confirmed").and_then(Value::as_bool)
                                                == Some(true);
                                        auto_confirm = json!({
                                            "attempted": true,
                                            "ok": confirmed,
                                            "auto_confirmed_pages": result
                                                .get("auto_confirmed_pages")
                                                .cloned()
                                                .unwrap_or(Value::Null),
                                        });
                                    }
                                    Err(error) => {
                                        log_warn!("G2 自动确认失败，保持人工处理：{error}");
                                        auto_confirm = json!({
                                            "attempted": true,
                                            "ok": false,
                                            "error": error,
                                        });
                                    }
                                }
                            }
                            Some(_) => {
                                auto_confirm = json!({
                                    "attempted": false,
                                    "reason": "agent_session_not_idle",
                                });
                            }
                            None => {
                                auto_confirm = json!({
                                    "attempted": false,
                                    "reason": "prototype_execution_not_found",
                                });
                            }
                        }
                    }
                }
            }
            Ok(json!({
                "ok": true,
                "stage": "prototype",
                "pages": pages.len(),
                "pageSourceHash": page_source_hash,
                "confirmed": confirmed,
                "auto_confirm": auto_confirm,
                "revision": current_revision(&project.workspace),
            }))
        }
        "development" => {
            let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
            if tickets.is_empty() {
                return Err("开发阶段没有 deck 实施票".to_string());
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
                "revision": current_revision(&project.workspace),
                "tracker": "deck",
            }))
        }
        other => Err(format!("stage 必须是 requirement/spec/prototype/development，收到 {other}")),
    }
}
