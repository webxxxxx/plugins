//! agent 执行器与审批规则接入（票 08）。
//!
//! 工作台只负责执行记录、安全默认审批规则、审批轮询与 Decision 桥；不包装
//! `agent.chat`、不编排 flow、不切 active。创建会话用 S4 的 `session_new
//! active=false`（先 `project_open` 登记工作区），审批/交互/状态都按
//! `session_id` 寻址。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use svcd_plugin::{log_warn, Peer};

use super::agent_rules::{classify_approval, short_text};
use super::artifacts;
use super::decisions;
use super::store::{
    atomic_write, current_revision, now_ms, project, require_complex, require_string, Project,
};
use super::tasks::Workbench;
use super::wake::WakeResult;
use crate::components::Paths;

/// 宿主 agent 能力调用接缝（生产走插件桥 `agent.*`；测试可注入假实现）。
pub trait AgentHost: Send + Sync {
    fn call(&self, capability: &str, arguments: Value) -> Result<Value, String>;
}

pub struct PeerAgentHost {
    peer: Peer,
}

impl PeerAgentHost {
    pub fn new(peer: Peer) -> Self {
        PeerAgentHost { peer }
    }
}

impl AgentHost for PeerAgentHost {
    fn call(&self, capability: &str, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("agent", capability, arguments)
            .map_err(|error| format!("agent.{capability} 失败：{error}"))?;
        crate::peer_json(raw).map_err(|error| format!("agent.{capability} 失败：{error}"))
    }
}

#[cfg(test)]
pub struct NoopAgentHost;

#[cfg(test)]
impl AgentHost for NoopAgentHost {
    fn call(&self, capability: &str, _arguments: Value) -> Result<Value, String> {
        Err(format!(
            "agent 宿主未配置（测试替身不提供 {capability}）"
        ))
    }
}

fn executions_dir(paths: &Paths) -> PathBuf {
    paths.data.join("workbench").join("executions")
}

fn execution_path(paths: &Paths, id: &str) -> PathBuf {
    executions_dir(paths).join(format!("{id}.json"))
}

pub(super) fn load_execution(paths: &Paths, id: &str) -> Result<Value, String> {
    let path = execution_path(paths, id);
    let bytes = fs::read(&path).map_err(|error| format!("执行记录 {id} 不存在或不可读：{error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("执行记录 {id} 不是有效 JSON：{error}"))
}

pub(super) fn save_execution(paths: &Paths, id: &str, record: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(record).map_err(|error| error.to_string())?;
    atomic_write(&execution_path(paths, id), &bytes)
}

/// 列出全部执行记录（开发调度按 project/stage 过滤；记录量小，直接扫码）。
pub(super) fn list_executions(paths: &Paths) -> Vec<Value> {
    let dir = executions_dir(paths);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if let Ok(record) = serde_json::from_slice::<Value>(&bytes) {
            rows.push(record);
        }
    }
    rows.sort_by(|left, right| {
        let key = |value: &Value| {
            (
                value.get("created_at_ms").and_then(Value::as_u64).unwrap_or(0),
                value.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
            )
        };
        key(left).cmp(&key(right))
    });
    rows
}

/// 某项目/需求/阶段最近更新的执行记录；G2 自动确认用它确认对应 Agent
/// 会话当前空闲，避免在 Agent 还在写页面时抢先确认。
pub(super) fn latest_execution_for_stage(
    paths: &Paths,
    project_id: &str,
    stage: &str,
    requirement_id: &str,
) -> Option<Value> {
    list_executions(paths)
        .into_iter()
        .filter(|record| {
            record.get("project_id").and_then(Value::as_str) == Some(project_id)
                && record.get("stage").and_then(Value::as_str) == Some(stage)
                && record.get("requirement_id").and_then(Value::as_str) == Some(requirement_id)
        })
        .max_by_key(|record| {
            record
                .get("updated_at_ms")
                .or_else(|| record.get("created_at_ms"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExecutionSessionState {
    Idle,
    Busy,
    Missing,
    Unknown,
}

fn session_missing_error(error: &str, session_id: &str) -> bool {
    let error = error
        .trim()
        .strip_prefix("agent.session_status 失败：")
        .unwrap_or(error.trim());
    (error.starts_with("会话不存在") || error.starts_with("no session "))
        && error.contains(session_id)
}

/// 读取 Agent 实时会话状态；execution 文件里的 session_running/session_pending 可能是陈旧值。
pub(super) fn execution_session_state(
    workbench: &Workbench,
    record: &Value,
) -> ExecutionSessionState {
    let Some(session_id) = record
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return ExecutionSessionState::Missing;
    };
    let status = match workbench
        .agent
        .call("session_status", json!({ "session_id": session_id }))
    {
        Ok(status) => status,
        Err(error) if session_missing_error(&error, session_id) => {
            return ExecutionSessionState::Missing;
        }
        Err(_) => return ExecutionSessionState::Unknown,
    };
    match status.get("running").and_then(Value::as_bool) {
        Some(true) => return ExecutionSessionState::Busy,
        Some(false) => {}
        None => return ExecutionSessionState::Unknown,
    }
    let approvals = match workbench
        .agent
        .call("pending_approvals", json!({ "session_id": session_id }))
    {
        Ok(value) => value,
        Err(_) => return ExecutionSessionState::Unknown,
    };
    match approvals
        .get("pending_approvals")
        .and_then(Value::as_array)
    {
        Some(rows) if rows.is_empty() => {}
        Some(_) => return ExecutionSessionState::Busy,
        None => return ExecutionSessionState::Unknown,
    }
    let interactions = match workbench
        .agent
        .call("pending_interactions", json!({ "session_id": session_id }))
    {
        Ok(value) => value,
        Err(_) => return ExecutionSessionState::Unknown,
    };
    match interactions
        .get("pending_interactions")
        .and_then(Value::as_array)
    {
        Some(rows) if rows.is_empty() => ExecutionSessionState::Idle,
        Some(_) => ExecutionSessionState::Busy,
        None => ExecutionSessionState::Unknown,
    }
}

/// Agent 会话是否可安全自动确认/恢复：必须能读取且实时空闲、无待审批或待回答交互。
pub(super) fn execution_session_idle(workbench: &Workbench, record: &Value) -> bool {
    execution_session_state(workbench, record) == ExecutionSessionState::Idle
}

/// 同一 Agent 会话可能被串行开发的多个开发票 execution 共用。按 created_at_ms 升序
/// 排列后取最新一条，保证审批/提问/失败 Decision 与清理落到当前票据而不是旧票。
pub(super) fn list_by_session(paths: &Paths, session_id: &str) -> Vec<Value> {
    list_executions(paths)
        .into_iter()
        .filter(|record| record.get("session_id").and_then(Value::as_str) == Some(session_id))
        .collect()
}

pub(super) fn find_by_session(paths: &Paths, session_id: &str) -> Result<Option<Value>, String> {
    Ok(list_by_session(paths, session_id).pop())
}

fn load_for_args(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    if let Some(id) = object
        .get("execution_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        let project_id = require_string(object, "project_id")?;
        let record = load_execution(paths, id)?;
        if record.get("project_id").and_then(Value::as_str) != Some(project_id) {
            return Err(format!("执行记录 {id} 不属于项目 {project_id}"));
        }
        return Ok(record);
    }
    if let Some(session_id) = object
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        if let Some(record) = find_by_session(paths, session_id)? {
            return Ok(record);
        }
        return Err(format!("没有 session_id {session_id} 对应的执行记录"));
    }
    Err("需要 execution_id 或 session_id".to_string())
}

fn emit_event(kind: &str, project_id: &str, payload: Value) {
    svcd_plugin::emit(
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

fn title_excerpt(text: &str, max_chars: usize) -> Option<String> {
    let line = text
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(|ch| matches!(ch, '#' | '-' | '*' | ' '))
                .trim()
        })
        .find(|line| !line.is_empty())?;
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut title: String = collapsed.chars().take(max_chars).collect();
    if collapsed.chars().count() > max_chars {
        title.push('…');
    }
    Some(title)
}

/// 删除项目前清理工作台侧的 agent 资产：执行记录、关联 agent 会话和 agent 项目登记。
/// 工作区文件仍由调用方保留；若关联会话正在运行则拒绝删除，避免后台继续写入。
/// 清理某个需求关联的 agent 会话/执行记录。`archive_non_empty=false` 时只删
/// 空会话（供重试/重新实施前清理）；`remove_executions` 控制是否删除执行记录。
pub(super) fn cleanup_requirement_sessions(
    workbench: &Workbench,
    project_id: &str,
    requirement_id: &str,
    archive_non_empty: bool,
    remove_executions: bool,
    preserve_sessions: &BTreeSet<String>,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let records: Vec<Value> = list_executions(paths)
        .into_iter()
        .filter(|record| {
            record.get("project_id").and_then(Value::as_str) == Some(project_id)
                && record.get("requirement_id").and_then(Value::as_str) == Some(requirement_id)
        })
        .collect();
    let mut sessions: BTreeSet<String> = BTreeSet::new();
    for record in &records {
        if let Some(session_id) = record.get("session_id").and_then(Value::as_str) {
            sessions.insert(session_id.to_string());
        }
    }
    let mut deleted_sessions = Vec::new();
    let mut archived_sessions = Vec::new();
    for session_id in sessions {
        if preserve_sessions.contains(&session_id) {
            continue;
        }
        let empty = workbench
            .agent
            .call(
                "session_view",
                json!({ "session_id": session_id, "limit": 1 }),
            )
            .ok()
            .and_then(|view| view.get("messages_total").and_then(Value::as_u64))
            .is_some_and(|total| total == 0);
        if empty {
            let _ = workbench.agent.call(
                "session_delete",
                json!({ "session_id": session_id }),
            );
            deleted_sessions.push(session_id);
        } else if archive_non_empty {
            let _ = workbench.agent.call(
                "session_archive",
                json!({ "session_id": session_id }),
            );
            archived_sessions.push(session_id);
        }
    }
    let mut removed_executions = 0_u64;
    if remove_executions {
        for record in &records {
            if let Some(id) = record.get("id").and_then(Value::as_str) {
                if fs::remove_file(execution_path(paths, id)).is_ok() {
                    removed_executions += 1;
                }
            }
        }
    }
    Ok(json!({
        "deleted_sessions": deleted_sessions,
        "archived_sessions": archived_sessions,
        "executions": removed_executions,
    }))
}

pub(super) fn cleanup_project(workbench: &Workbench, project_id: &str) -> Result<Value, String> {
    let paths = workbench.paths();
    let records: Vec<Value> = list_executions(paths)
        .into_iter()
        .filter(|record| {
            record.get("project_id").and_then(Value::as_str) == Some(project_id)
        })
        .collect();
    let mut sessions: BTreeSet<String> = BTreeSet::new();
    for record in &records {
        if let Some(session_id) = record.get("session_id").and_then(Value::as_str) {
            sessions.insert(session_id.to_string());
        }
    }
    let project = project(paths, project_id)?;
    let agent_project_name = match workbench.agent.call(
        "project_open",
        json!({ "path": project.workspace.to_string_lossy() }),
    ) {
        Ok(opened) => {
            let name = opened
                .get("project")
                .and_then(|project| project.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string);
            // 除执行记录关联的会话外，同工作区手动创建的 agent 会话也一并清理。
            // 只按 workspace 路径匹配，避免按项目名误删其它路径下的同名项目会话。
            if let Ok(listed) = workbench.agent.call("sessions_list", json!({})) {
                let workspace = project.workspace.to_string_lossy();
                for row in listed
                    .get("sessions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let same_project = row.get("workspace").and_then(Value::as_str)
                        == Some(workspace.as_ref());
                    if same_project {
                        if let Some(session_id) = row.get("id").and_then(Value::as_str) {
                            sessions.insert(session_id.to_string());
                        }
                    }
                }
            }
            name
        }
        Err(_error) if records.is_empty() => {
            // 仅删除登记、没有工作台执行记录时，agent 不可用不阻塞删除。
            None
        }
        Err(error) => return Err(format!("准备清理 agent 项目失败：{error}")),
    };
    for session_id in &sessions {
        match workbench.agent.call(
            "session_status",
            json!({ "session_id": session_id }),
        ) {
            Ok(value)
                if value.get("running").and_then(Value::as_bool) == Some(true) =>
            {
                return Err(format!(
                    "agent 会话 {session_id} 正在运行，请先停止后再删除项目"
                ));
            }
            Ok(_) => {}
            Err(error)
                if error.contains("不存在") || error.contains("no session") => {}
            Err(error) => return Err(format!("检查 agent 会话失败：{error}")),
        }
    }
    let mut deleted_sessions = Vec::new();
    for session_id in &sessions {
        match workbench.agent.call(
            "session_delete",
            json!({ "session_id": session_id }),
        ) {
            Ok(_) => deleted_sessions.push(session_id.clone()),
            Err(error)
                if error.contains("不存在") || error.contains("no session") => {}
            Err(error) => return Err(format!("删除 agent 会话失败：{error}")),
        }
    }
    let mut project_cleanup_error = Value::Null;
    if let Some(name) = agent_project_name.as_deref() {
        if let Err(error) = workbench.agent.call(
            "project_delete",
            json!({ "name": name, "delete_scratch": false }),
        ) {
            project_cleanup_error = json!(error);
        }
    }
    let mut removed_executions = 0_u64;
    for record in &records {
        let Some(id) = record.get("id").and_then(Value::as_str) else {
            continue;
        };
        let path = execution_path(paths, id);
        if fs::remove_file(&path).is_ok() {
            removed_executions += 1;
        }
    }
    Ok(json!({
        "executions": removed_executions,
        "sessions": deleted_sessions,
        "project_cleanup_error": project_cleanup_error,
    }))
}

/// 项目显式开启 Agent 工具自动批准时，把会话级 auto_approve 设为 true。
/// 关闭时不下发 false，沿用 Agent 自身的全局/会话策略。
fn apply_project_tool_auto_approval(
    workbench: &Workbench,
    project: &Project,
    session_id: &str,
) -> Result<(), String> {
    let policy = super::store::auto_approval_for(workbench.paths(), &project.id);
    if policy
        .pointer("/tools/auto_approve")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Ok(());
    }
    workbench
        .agent
        .call(
            "session_set_options",
            json!({ "session_id": session_id, "auto_approve": true }),
        )
        .map(|_| ())
        .map_err(|error| format!("设置 Agent 工具自动审批失败：{error}"))
}

pub fn execution_open(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let idempotency_key = object
        .get("idempotency_key")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let id = match idempotency_key {
        Some(key) => format!(
            "exec-{}",
            &super::store::stable_hash(&format!("{}|{}", project.id, key))[..12]
        ),
        None => format!(
            "exec-{}-{}",
            now_ms(),
            &super::store::stable_hash(&format!(
                "{}|{}|{}",
                project.id,
                object.get("stage").and_then(Value::as_str).unwrap_or(""),
                object.get("ticket_id").and_then(Value::as_str).unwrap_or("")
            ))[..6]
        ),
    };
    let existing_path = execution_path(paths, &id);
    if existing_path.is_file() {
        let record = load_execution(paths, &id)?;
        if let Some(session_id) = record.get("session_id").and_then(Value::as_str) {
            apply_project_tool_auto_approval(workbench, &project, session_id)?;
        }
        return Ok(json!({ "execution": record, "created": false }));
    }
    let stage = object.get("stage").and_then(Value::as_str).unwrap_or("");
    let requirement_id = object
        .get("requirement_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let explicit_title = object
        .get("purpose")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    // 需求/原型标题取当前需求正文摘要，而不是写死项目名；重跑时内容变了标题也会变。
    let requirement_topic = requirement_id.and_then(|id| {
        super::requirements::load_rows(&project)
            .ok()?
            .into_iter()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|row| {
                row.get("body")
                    .and_then(Value::as_str)
                    .or_else(|| row.get("title").and_then(Value::as_str))
                    .and_then(|text| title_excerpt(text, 24))
            })
    });
    let content_topic = requirement_topic
        .or_else(|| {
            artifacts::artifact_text(&project, "requirement")
                .and_then(|text| title_excerpt(&text, 24))
        })
        .unwrap_or_else(|| project.title.clone());
    let title: String = explicit_title
        .unwrap_or_else(|| match stage {
            "requirement" => format!("需求拆解 · {content_topic}"),
            "prototype" => format!("原型生成 · {content_topic}"),
            "spec" => format!("规格复核 · {content_topic}"),
            "complete" => format!("完成核对 · {content_topic}"),
            _ => format!("{} {stage}", project.title),
        })
        .chars()
        .take(160)
        .collect();
    let session_id = match object
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        Some(session_id) => {
            let session_id = session_id.to_string();
            let owned = list_executions(paths).iter().any(|record| {
                record.get("project_id").and_then(Value::as_str) == Some(project.id.as_str())
                    && record.get("session_id").and_then(Value::as_str)
                        == Some(session_id.as_str())
            });
            if !owned {
                return Err(format!(
                    "session_id 不是该项目已有的 WebXUI 执行会话：{session_id}"
                ));
            }
            session_id
        }
        None => {
            // 重启需求/原型流程时旧会话保留为历史并自动归档，不删除；默认会话列表里
            // 不会再把旧 run 和新 run 显示成两个同名会话。
            if matches!(stage, "requirement" | "prototype" | "spec" | "complete") {
                for old in list_executions(paths) {
                    let same = old.get("project_id").and_then(Value::as_str)
                        == Some(project.id.as_str())
                        && old.get("stage").and_then(Value::as_str) == Some(stage)
                        && old.get("requirement_id").and_then(Value::as_str)
                            == requirement_id;
                    if same {
                        if let Some(old_session) = old.get("session_id").and_then(Value::as_str) {
                            let _ = workbench.agent.call(
                                "session_archive",
                                json!({ "session_id": old_session }),
                            );
                        }
                    }
                }
            }
            let opened = workbench.agent.call(
                "project_open",
                json!({ "path": project.workspace.to_string_lossy() }),
            )?;
            let name = opened
                .get("project")
                .and_then(|project| project.get("name"))
                .and_then(Value::as_str)
                .ok_or_else(|| format!("agent.project_open 没有返回项目名：{opened}"))?
                .to_string();
            let mut session_arguments = json!({
                "project": name,
                "active": false,
                "title": title,
                "preset": "webxui",
            });
            if let Some(workspace) = object
                .get("workspace")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                session_arguments["workspace"] = json!(workspace);
            }
            let created = workbench.agent.call("session_new", session_arguments)?;
            created
                .get("session_id")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("agent.session_new 没有返回 session_id：{created}"))?
                .to_string()
        }
    };
    apply_project_tool_auto_approval(workbench, &project, &session_id)?;
    let now = now_ms();
    let workspace_value = object
        .get("workspace")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| project.workspace.to_string_lossy().to_string());
    let mut record = json!({
        "id": id,
        "project_id": project.id,
        "stage": object.get("stage").cloned().unwrap_or(Value::Null),
        "ticket_id": object.get("ticket_id").cloned().unwrap_or(Value::Null),
        "run_id": object
            .get("run_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(|value| json!(value))
            .unwrap_or(Value::Null),
        "requirement_id": object.get("requirement_id").cloned().unwrap_or(Value::Null),
        "effort": object.get("effort").cloned().unwrap_or(Value::Null),
        "purpose": object.get("purpose").cloned().unwrap_or(Value::Null),
        "session_id": session_id,
        "workspace": workspace_value,
        "worktree_key": object.get("worktree_key").cloned().unwrap_or(Value::Null),
        "worktree_path": object.get("worktree_path").cloned().unwrap_or(Value::Null),
        "worktree_branch": object.get("worktree_branch").cloned().unwrap_or(Value::Null),
        "base_branch": object.get("base_branch").cloned().unwrap_or(Value::Null),
        "status": "open",
        "idempotency_key": idempotency_key,
        "revision": current_revision(&project.workspace),
        "approval_audit": [],
        "interaction_audit": [],
        "remembered": [],
        "created_at_ms": now,
        "updated_at_ms": now,
    });
    if object.get("serial_session").and_then(Value::as_bool) == Some(true) {
        record["serial_session"] = json!(true);
    }
    save_execution(paths, &id, &record)?;
    emit_event(
        "agent.execution.opened",
        &project.id,
        json!({ "execution_id": id, "session_id": record["session_id"], "stage": record["stage"] }),
    );
    Ok(json!({ "execution": record, "created": true }))
}

pub fn execution_get(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let record = load_for_args(paths, arguments)?;
    let session_id = record
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "执行记录缺少 session_id".to_string())?
        .to_string();
    let status = workbench
        .agent
        .call("session_status", json!({ "session_id": session_id }))?;
    let pending = workbench
        .agent
        .call("pending_approvals", json!({ "session_id": session_id }))?;
    let interactions = workbench
        .agent
        .call("pending_interactions", json!({ "session_id": session_id }))
        .unwrap_or_else(|_| json!({ "pending_interactions": [] }));
    Ok(json!({
        "execution": record,
        "session_status": status,
        "pending_approvals": pending.get("pending_approvals").cloned().unwrap_or(json!([])),
        "pending_interactions": interactions.get("pending_interactions").cloned().unwrap_or(json!([])),
    }))
}

pub fn approval_check(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let mut record = load_for_args(paths, arguments)?;
    let apply = object.get("apply").and_then(Value::as_bool).unwrap_or(true);
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let session_id = record
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "执行记录缺少 session_id".to_string())?
        .to_string();
    let current = current_revision(&project.workspace);
    // 需求/工作区修订变化后，旧的 remember 记录失效。
    if let Some(remembered) = record.get_mut("remembered").and_then(Value::as_array_mut) {
        remembered.retain(|entry| entry.get("revision").and_then(Value::as_str) == Some(current.as_str()));
    }
    let pending = workbench
        .agent
        .call("pending_approvals", json!({ "session_id": session_id }))?;
    let approvals = pending
        .get("pending_approvals")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pending_ids: std::collections::BTreeSet<String> = approvals
        .iter()
        .filter_map(|approval| approval.get("tool_call_id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let mut results = Vec::new();
    let mut changed = false;
    let stage = record.get("stage").cloned().unwrap_or(Value::Null);
    let ticket_id = record.get("ticket_id").cloned().unwrap_or(Value::Null);
    for approval in approvals {
        let tool_call_id = approval
            .get("tool_call_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let tool_name = approval
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let args = approval.get("arguments").cloned().unwrap_or(Value::Null);
        let (tool_target, target_args) = approval_tool_context(&tool_name, &args);
        let context = approval_context(&tool_name, &tool_target, &target_args);
        let (action, rule_id, reason) = classify_approval(&tool_name, &args, &project.workspace);
        let now = now_ms();
        let mut row = json!({
            "tool_call_id": tool_call_id,
            "tool_name": tool_name,
            "tool_target": tool_target,
            "rule_id": rule_id,
            "reason": reason,
            "arguments_summary": short_text(&args, 240),
            "tool_arguments_summary": short_text(&target_args, 800),
        });
        if action == "auto_approve" {
            if apply {
                match workbench.agent.call(
                    "approve",
                    json!({
                        "session_id": session_id,
                        "tool_call_id": tool_call_id,
                        "decision": "approve",
                        "remember": false
                    }),
                ) {
                    Ok(_) => {
                        row["action"] = json!("auto_approved");
                        row["applied"] = json!(true);
                        changed = true;
                        push_audit(
                            &mut record,
                            json!({
                                "rule_id": rule_id,
                                "tool_name": tool_name,
                                "tool_call_id": tool_call_id,
                                "session_id": session_id,
                                "stage": stage,
                                "ticket_id": ticket_id,
                                "decision": "approved",
                                "source": "rule",
                                "revision": current,
                                "at_ms": now,
                            }),
                        );
                    }
                    Err(error) => {
                        row["action"] = json!("approve_failed");
                        row["error"] = json!(error);
                        changed = true;
                    }
                }
            } else {
                row["action"] = json!("auto_approve");
                row["applied"] = json!(false);
            }
        } else {
            let existing = find_approval_decision(paths, &project, &session_id, &tool_call_id)?;
            let (decision_id, existing_status) = match existing {
                Some((id, status)) => {
                    if status == "pending" {
                        let mut update = context.clone();
                        update["project_id"] = json!(project.id);
                        update["id"] = json!(id);
                        if decisions::set_tool_context(paths, &update)
                            .is_ok_and(|value| value.get("changed").and_then(Value::as_bool) == Some(true))
                        {
                            changed = true;
                        }
                    }
                    (id, Some(status))
                }
                None if apply => {
                    let mut open = json!({
                        "project_id": project.id,
                        "question": approval_question(&tool_name, &tool_target),
                        "options": [
                            {"id": "approve", "label": "批准"},
                            {"id": "deny", "label": "拒绝"}
                        ],
                        "allow_free_text": false,
                        "resolver": {"kind": "human", "auto": false},
                        "source": "agent.approval",
                        "session_id": session_id,
                        "tool_call_id": tool_call_id,
                        "stage": stage.clone(),
                        "ticket_id": ticket_id.clone(),
                        "node": format!("approval:{tool_call_id}")
                    });
                    if let Some(open_object) = open.as_object_mut() {
                        if let Some(context_object) = context.as_object() {
                            for (key, value) in context_object {
                                open_object.insert(key.clone(), value.clone());
                            }
                        }
                    }
                    let opened = decisions::open(paths, &open)?;
                    let id = opened["decision"]["id"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    push_audit(
                        &mut record,
                        json!({
                            "rule_id": rule_id,
                            "tool_name": tool_name,
                            "tool_call_id": tool_call_id,
                            "session_id": session_id,
                            "stage": stage,
                            "ticket_id": ticket_id,
                            "decision": "decision_opened",
                            "decision_id": id,
                            "source": "rule",
                            "revision": current,
                            "at_ms": now,
                        }),
                    );
                    changed = true;
                    (id, Some("pending".to_string()))
                }
                None => (String::new(), None),
            };
            row["action"] = json!(if decision_id.is_empty() {
                "decision_needed"
            } else if existing_status.as_deref() == Some("resolved") {
                "decision_resolved"
            } else {
                "decision_pending"
            });
            row["decision_id"] = json!(decision_id);
        }
        results.push(row);
    }
    sync_agent_ui_approvals(
        workbench,
        paths,
        &project,
        &session_id,
        &pending_ids,
        &mut record,
        &mut changed,
    )?;
    record["updated_at_ms"] = json!(now_ms());
    save_execution(paths, &record["id"].as_str().unwrap_or("").to_string(), &record)?;
    let execution_id = record["id"].as_str().unwrap_or("").to_string();
    // 轮询本身不是变化：只有真的新开审批/自动放行/回写失败才发事件，
    // 否则 UI 会被每轮 checked 事件持续触发整页刷新。
    if changed {
        emit_event(
            "agent.approval.checked",
            &project.id,
            json!({ "execution_id": execution_id, "session_id": session_id, "results": results }),
        );
    }
    Ok(json!({
        "execution_id": execution_id,
        "execution": record,
        "results": results,
    }))
}

/// agent 事件入口：审批出现/解决/超时时由 agent 主动调用，替代后台轮询。
pub fn approval_event(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let session_id = require_string(object, "session_id")?;
    let event = require_string(object, "event")?;
    let Some(record) = find_by_session(paths, session_id)? else {
        return Ok(json!({ "ignored": "unknown_session" }));
    };
    let execution_id = record
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "执行记录缺少 id".to_string())?
        .to_string();
    let project_id = record
        .get("project_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "执行记录缺少 project_id".to_string())?
        .to_string();
    let project = project(paths, &project_id)?;
    require_complex(&project)?;
    if event == "requested" {
        let checked = approval_check(
            workbench,
            &json!({
                "project_id": project_id,
                "execution_id": execution_id,
                "apply": true,
            }),
        )?;
        if let Err(error) = ensure_event_watch(workbench, &project_id, &execution_id) {
            log_warn!("为审批事件启动 watcher 失败：{error}");
        }
        return Ok(checked);
    }
    if event != "resolved" {
        return Ok(json!({ "ignored": "unknown_event" }));
    }
    let tool_call_id = require_string(object, "tool_call_id")?;
    let decision = require_string(object, "decision")?;
    if !matches!(decision, "approve" | "deny") {
        return Err("decision 必须是 approve 或 deny".to_string());
    }
    let listed = decisions::list(paths, &json!({ "project_id": project_id }))?;
    let pending = listed["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|decision_row| {
            decision_row.get("status").and_then(Value::as_str) == Some("pending")
                && decision_row.get("source").and_then(Value::as_str) == Some("agent.approval")
                && decision_row["links"]["session_id"].as_str() == Some(session_id)
                && decision_row["links"]["tool_call_id"].as_str() == Some(tool_call_id)
        })
        .cloned();
    let Some(pending) = pending else {
        return Ok(json!({ "resolved": false, "ignored": "no_pending_decision" }));
    };
    let decision_id = pending
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "Decision 缺少 id".to_string())?
        .to_string();
    let timed_out = object.get("reason").and_then(Value::as_str) == Some("timeout");
    let rationale = match (decision, timed_out) {
        ("approve", _) => "已在 agent 中批准",
        (_, true) => "agent 审批超时，自动拒绝",
        _ => "已在 agent 中拒绝",
    };
    let resolved = decisions::resolve(
        paths,
        &json!({
            "project_id": project_id,
            "id": decision_id,
            "answer": { "optionId": decision },
            "source": if timed_out { "rule" } else { "human" },
            "rationale": rationale,
        }),
    )?;
    let mut record = record;
    let stage = record.get("stage").cloned().unwrap_or(Value::Null);
    let ticket_id = record.get("ticket_id").cloned().unwrap_or(Value::Null);
    push_audit(
        &mut record,
        json!({
            "rule_id": if timed_out { "agent_timeout" } else { "agent_ui" },
            "tool_name": pending.get("tool_name").cloned().unwrap_or(Value::Null),
            "tool_call_id": tool_call_id,
            "session_id": session_id,
            "stage": stage,
            "ticket_id": ticket_id,
            "decision": if decision == "approve" { "approved" } else { "denied" },
            "source": if timed_out { "timeout" } else { "agent_ui" },
            "decision_id": decision_id,
            "revision": resolved.get("revision").cloned().unwrap_or(Value::Null),
            "at_ms": now_ms(),
        }),
    );
    record["updated_at_ms"] = json!(now_ms());
    save_execution(paths, &execution_id, &record)?;
    emit_event(
        "agent.approval.checked",
        &project_id,
        json!({
            "execution_id": execution_id,
            "session_id": session_id,
            "results": [{ "action": "decision_resolved", "decision_id": decision_id }],
        }),
    );
    Ok(json!({
        "resolved": true,
        "decision_id": decision_id,
        "decision": decision,
    }))
}

/// 对所有已登记复杂项目做一次补查（WebXUI 启动、订阅 Reset 时）。
pub fn reconcile_all(workbench: &Workbench) -> Result<Value, String> {
    let listed = super::store::list_projects(workbench.paths())?;
    let mut projects = 0_u64;
    for project in listed["projects"].as_array().into_iter().flatten() {
        if project.get("kind").and_then(Value::as_str) != Some("complex") {
            continue;
        }
        let Some(id) = project.get("id").and_then(Value::as_str) else {
            continue;
        };
        let _ = reconcile_approvals(workbench, &json!({ "project_id": id }));
        projects += 1;
    }
    Ok(json!({ "projects": projects }))
}

/// question 事件入口：只触发一次按 execution 的对账，幂等。
pub fn question_event(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let session_id = require_string(object, "session_id")?;
    let requested = object.get("event").and_then(Value::as_str) == Some("requested");
    let Some(record) = find_by_session(paths, session_id)? else {
        return Ok(json!({ "ignored": "unknown_session" }));
    };
    let execution_id = record
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "执行记录缺少 id".to_string())?;
    let project_id = record
        .get("project_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "执行记录缺少 project_id".to_string())?;
    let checked = interaction_check(
        workbench,
        &json!({
            "project_id": project_id,
            "execution_id": execution_id,
            "apply": true,
        }),
    )?;
    if requested {
        if let Err(error) = ensure_event_watch(workbench, project_id, execution_id) {
            log_warn!("为提问事件启动 watcher 失败：{error}");
        }
    }
    Ok(checked)
}

/// 审批/问题事件到达时确保对应 execution 有幂等 watcher。事件线程只负责创建
/// 后台任务，不能同步等待整个 execution 结束。
fn ensure_event_watch(
    workbench: &Workbench,
    project_id: &str,
    execution_id: &str,
) -> Result<(), String> {
    let record = load_execution(workbench.paths(), execution_id)?;
    let status = record
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("");
    if is_terminal_execution_status(status) {
        return Ok(());
    }
    execution_watch(
        workbench,
        &json!({
            "project_id": project_id,
            "execution_id": execution_id,
            "interval_ms": 500,
            "max_rounds": 172800,
        }),
    )
    .map(|_| ())
}

/// 开发票据已关闭时，agent 收尾后的“下一张做哪张”之类提问不再代表待办阻塞。
fn development_ticket_done(workbench: &Workbench, project: &Project, record: &Value) -> bool {
    if record.get("stage").and_then(Value::as_str) != Some("development") {
        return false;
    }
    let Some(ticket_id) = record.get("ticket_id").and_then(Value::as_str) else {
        return false;
    };
    let effort = record
        .get("effort")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(project.slug.as_str());
    let Ok(tickets) = super::tracker::ticket_rows_for_effort(workbench, project, effort) else {
        return false;
    };
    tickets.iter().any(|ticket| {
        ticket.get("id").and_then(Value::as_str) == Some(ticket_id)
            && ticket.get("status").and_then(Value::as_str) == Some("done")
    })
}

/// 从提问前的 assistant 正文提取诊断：截到 question fence 之前，避免把选项 JSON 当诊断。
fn interaction_diagnosis(
    workbench: &Workbench,
    session_id: &str,
    questions: &[Value],
) -> Option<String> {
    let source = questions
        .iter()
        .filter_map(|question| question.get("source_message_index").and_then(Value::as_u64))
        .min()?;
    // session_view 从持久化 transcript 读取，后台/未加载会话也能取到提问前正文。
    let view = workbench
        .agent
        .call(
            "session_view",
            json!({ "session_id": session_id, "offset": source, "limit": 1 }),
        )
        .ok()?;
    let messages = view.get("messages")?.as_array()?;
    let content = messages
        .first()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("assistant"))
        .and_then(|message| message.get("content").and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())?
        .to_string();
    let fence = ["```question", "~~~question"]
        .iter()
        .filter_map(|marker| content.find(marker))
        .min();
    let diagnosis = fence.map(|index| &content[..index]).unwrap_or(&content).trim();
    if diagnosis.is_empty() {
        return None;
    }
    let mut text: String = diagnosis.chars().take(12000).collect();
    if diagnosis.chars().count() > 12000 {
        text.push_str("\n\n[诊断过长，已截断]");
    }
    Some(text)
}

/// 校验 Agent 给出的推荐选择：必须是当前题目里的选项 id，单选恰好一个，
/// 多选至少一个；畸形推荐还原成 null，题目本身仍保留为人工待办。
fn normalize_question_recommendation(interaction: &Value, multiple: bool) -> Option<Value> {
    let recommendation = interaction.get("recommendation")?.as_object()?;
    if recommendation
        .keys()
        .any(|key| key.as_str() != "selected")
    {
        return None;
    }
    let selected = recommendation.get("selected")?.as_array()?;
    if selected.is_empty() {
        return None;
    }
    let options = interaction.get("options")?.as_array()?;
    let mut ids = Vec::new();
    for item in selected {
        let id = item.as_str()?;
        if !options
            .iter()
            .any(|option| option.get("id").and_then(Value::as_str) == Some(id))
        {
            return None;
        }
        if ids.iter().any(|existing: &String| existing == id) {
            return None;
        }
        ids.push(id.to_string());
    }
    if !multiple && ids.len() != 1 {
        return None;
    }
    Some(json!({ "selected": ids }))
}

/// 项目策略允许当前阶段且本轮所有 question 都有合法推荐时，才生成
/// `ai_recommendation.answer.answers`；任一题缺推荐或非法都退回人工。
fn question_auto_plan(policy: &Value, stage: &Value, questions: &[Value]) -> (Value, Value) {
    let stage_enabled = stage.as_str().is_some_and(|stage| {
        policy
            .pointer("/questions/stages")
            .and_then(Value::as_array)
            .is_some_and(|rows| rows.iter().any(|row| row.as_str() == Some(stage)))
    });
    let answers = stage_enabled
        .then(|| {
            questions
                .iter()
                .map(|question| {
                    let selected = question
                        .pointer("/recommendation/selected")
                        .and_then(Value::as_array)?
                        .clone();
                    if selected.is_empty() {
                        return None;
                    }
                    Some(json!({
                        "key": question.get("key").cloned().unwrap_or(Value::Null),
                        "kind": question.get("kind").cloned().unwrap_or(json!("question")),
                        "interaction_id": question
                            .get("interaction_id")
                            .cloned()
                            .unwrap_or(Value::Null),
                        "source_message_index": question
                            .get("source_message_index")
                            .cloned()
                            .unwrap_or(json!(0)),
                        "ordinal": question.get("ordinal").cloned().unwrap_or(json!(1)),
                        "selected": selected,
                    }))
                })
                .collect::<Option<Vec<_>>>()
        })
        .flatten()
        .filter(|answers| !answers.is_empty());
    match answers {
        Some(answers) => (
            json!({ "kind": "ai", "auto": true }),
            json!({
                "answer": { "answers": answers },
                "rationale": "项目自动审批：按 Agent 推荐答案回答本轮全部 question",
                "confidence": 1.0,
            }),
        ),
        None => (
            json!({ "kind": "human", "auto": false }),
            Value::Null,
        ),
    }
}

/// 把 agent 当前未答的全部 question 交互聚合成 **一个** Decision：
/// session + 排序后的全部 interaction 引用作为幂等组键。一个 question 围栏对应
/// 一道题；一轮里的多道题只建一个 Decision，回写时一次提交全部 response。
pub fn interaction_check(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let mut record = load_for_args(paths, arguments)?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let apply = object.get("apply").and_then(Value::as_bool).unwrap_or(true);
    let session_id = record
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "执行记录缺少 session_id".to_string())?
        .to_string();
    let pending = workbench
        .agent
        .call("pending_interactions", json!({ "session_id": session_id }))?;
    let interactions = pending
        .get("pending_interactions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let stage = record.get("stage").cloned().unwrap_or(Value::Null);
    let ticket_id = record.get("ticket_id").cloned().unwrap_or(Value::Null);
    let effort_link = record.get("effort").cloned().unwrap_or(Value::Null);
    let requirement_link = record.get("requirement_id").cloned().unwrap_or(Value::Null);
    let execution_terminal = matches!(
        record.get("status").and_then(Value::as_str),
        Some("completed" | "failed" | "cancelled" | "interrupted")
    );
    let skip_questions = execution_terminal || development_ticket_done(workbench, &project, &record);
    let mut questions = Vec::new();
    let mut refs = Vec::new();
    for interaction in interactions {
        if skip_questions {
            break;
        }
        let kind = interaction
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("question")
            .to_string();
        let interaction_id = interaction
            .get("interactionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if interaction_id.is_empty() {
            continue;
        }
        let source_index = interaction
            .get("sourceMessageIndex")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let ordinal = interaction
            .get("ordinal")
            .and_then(Value::as_u64)
            .unwrap_or(questions.len() as u64 + 1);
        let multiple = interaction
            .get("multiple")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let title = interaction
            .get("title")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("agent 提问")
            .to_string();
        let key = format!("{source_index}:{ordinal}:{interaction_id}");
        let recommendation = normalize_question_recommendation(&interaction, multiple);
        questions.push(json!({
            "key": key,
            "kind": kind,
            "interaction_id": interaction_id,
            "source_message_index": source_index,
            "ordinal": ordinal,
            "title": title,
            "description": interaction.get("description").cloned().unwrap_or(Value::Null),
            "multiple": multiple,
            "options": interaction.get("options").cloned().unwrap_or(json!([])),
            "recommendation": recommendation,
        }));
        refs.push(format!("{kind}:{source_index}:{ordinal}:{interaction_id}"));
    }
    let group_key = if questions.is_empty() {
        None
    } else {
        Some(
            super::store::stable_hash(&format!("{}|{}", session_id, refs.join("|")))[..12]
                .to_string(),
        )
    };
    let mut changed = cancel_stale_question_decisions(
        workbench,
        paths,
        &project,
        &session_id,
        group_key.as_deref(),
        &questions,
    )?;
    let mut decision_id = String::new();
    let mut action = "decision_needed";
    let mut auto_resolved_now = false;
    if !questions.is_empty() {
        let group_key = group_key.clone().unwrap_or_default();
        let existing = find_interaction_group_decision(
            paths,
            &project,
            &session_id,
            &group_key,
            questions.as_slice(),
        )?;
        let mut opened_diagnosis: Option<String> = None;
        let (id, state) = match existing {
            Some((id, status)) => {
                let action = match status.as_str() {
                    "pending" => "decision_pending",
                    "skipped" => "decision_skipped",
                    _ => "decision_resolved",
                };
                (id, action)
            }
            None if apply => {
                let single = questions.len() == 1;
                let question = if single {
                    questions[0]["title"]
                        .as_str()
                        .unwrap_or("agent 提问")
                        .to_string()
                } else {
                    format!("请一次回答本轮 {} 个问题", questions.len())
                };
                let legacy = |key: &str, value: Value| -> Value {
                    if single {
                        questions[0].get(key).cloned().unwrap_or(value)
                    } else {
                        Value::Null
                    }
                };
                let legacy_key = |key: &str| -> Value {
                    if single {
                        questions[0].get(key).cloned().unwrap_or(Value::Null)
                    } else {
                        Value::Null
                    }
                };
                let legacy_interaction_id = if single {
                    Value::String(questions[0]["interaction_id"].as_str().unwrap_or("").to_string())
                } else {
                    Value::Null
                };
                let options = if single {
                    questions[0]["options"].clone()
                } else {
                    json!([])
                };
                let diagnosis = interaction_diagnosis(workbench, &session_id, &questions);
                let policy = super::store::auto_approval_for(paths, &project.id);
                let (resolver, ai_recommendation) =
                    question_auto_plan(&policy, &stage, &questions);
                let opened = decisions::open(
                    paths,
                    &json!({
                        "project_id": project.id,
                        "question": question,
                        "question_reason": diagnosis.clone(),
                        "options": options,
                        "questions": questions.clone(),
                        "allow_free_text": false,
                        "resolver": resolver,
                        "ai_recommendation": ai_recommendation,
                        "source": "agent.question",
                        "session_id": session_id,
                        "stage": stage.clone(),
                        "ticket_id": ticket_id.clone(),
                        "effort": effort_link.clone(),
                        "requirement_id": requirement_link.clone(),
                        "node": format!("interaction-group:{group_key}"),
                        "interaction_kind": legacy_key("kind"),
                        "interaction_id": legacy_interaction_id,
                        "source_message_index": legacy_key("source_message_index"),
                        "multiple": legacy("multiple", Value::Null),
                        "interaction_group_key": group_key,
                        "interactions": questions.iter().map(|q| json!({
                            "key": q.get("key"),
                            "kind": q.get("kind"),
                            "interaction_id": q.get("interaction_id"),
                            "source_message_index": q.get("source_message_index"),
                            "ordinal": q.get("ordinal"),
                            "multiple": q.get("multiple"),
                        })).collect::<Vec<_>>(),
                    }),
                )?;
                let id = opened["decision"]["id"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                auto_resolved_now =
                    opened["decision"]["status"].as_str() == Some("resolved");
                opened_diagnosis = diagnosis;
                (
                    id,
                    if opened["decision"]["status"].as_str() == Some("resolved") {
                        "decision_resolved"
                    } else {
                        "decision_opened"
                    },
                )
            }
            None => (String::new(), "decision_needed"),
        };
        if state == "decision_opened" {
            changed = true;
            if let Some(diagnosis) = opened_diagnosis.as_deref() {
                if let Some(ticket_id) = ticket_id.as_str().filter(|value| !value.is_empty()) {
                    let effort = record
                        .get("effort")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| project.slug.clone());
                    let _guard = super::worktree::lock();
                    let quoted = diagnosis
                        .lines()
                        .map(|line| format!("> {line}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    let comment = format!("workbench diagnosis:\n\n{quoted}");
                    match super::tracker::comment_ticket_for_effort(
                        workbench,
                        &project,
                        &effort,
                        ticket_id,
                        &comment,
                    ) {
                        Ok(_) => {
                            if let Err(error) = super::store::commit(
                                &project.workspace,
                                &format!("chore: record ticket {ticket_id} diagnosis"),
                            ) {
                                log_warn!("提交开发诊断到 deck 失败：{error}");
                            }
                        }
                        Err(error) => log_warn!("写入开发诊断到 deck 失败：{error}"),
                    }
                }
            }
        }
        decision_id = id;
        action = state;
    }
    if auto_resolved_now {
        changed = true;
    }
    let results: Vec<Value> = questions
        .iter()
        .map(|question| {
            json!({
                "kind": question.get("kind").cloned().unwrap_or(json!("question")),
                "interaction_id": question.get("interaction_id").cloned().unwrap_or(Value::Null),
                "source_message_index": question.get("source_message_index").cloned().unwrap_or(json!(0)),
                "decision_id": decision_id,
                "action": action,
                "group": !decision_id.is_empty(),
            })
        })
        .collect();
    let execution_id = record["id"].as_str().unwrap_or("").to_string();
    // 本函数可能在 watcher 回写 interaction_audit 的同时运行（例如 question.resolved
    // 对账）；保存前重读最新记录，只刷新 updated_at_ms，避免用开头的旧快照覆盖审计。
    let mut latest = load_execution(paths, &execution_id)?;
    latest["updated_at_ms"] = json!(now_ms());
    save_execution(paths, &execution_id, &latest)?;
    if changed {
        emit_event(
            "agent.interaction.checked",
            &project.id,
            json!({
                "execution_id": execution_id,
                "session_id": session_id,
                "results": results,
            }),
        );
    }
    // 自动定案后要等执行记录落盘再唤醒 watcher：否则 watcher 会先回写
    // interaction_audit，随后这里用创建 Decision 前的旧 record 覆盖掉审计。
    if auto_resolved_now {
        workbench.notify_wake();
    }
    Ok(json!({
        "execution_id": execution_id,
        "execution": latest,
        "results": results,
    }))
}

#[derive(Debug, Clone)]
struct AgentInteractionAnswer {
    selected: Vec<String>,
    free_text: String,
}

fn agent_interaction_responses(
    workbench: &Workbench,
    session_id: &str,
) -> std::collections::BTreeMap<(u64, String), AgentInteractionAnswer> {
    let mut found = std::collections::BTreeMap::new();
    let Ok(view) = workbench.agent.call(
        "session_view",
        json!({ "session_id": session_id }),
    ) else {
        return found;
    };
    for message in view["messages"].as_array().into_iter().flatten() {
        for response in message["interaction_responses"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(interaction_id) = response.get("interactionId").and_then(Value::as_str) else {
                continue;
            };
            let source = response
                .get("sourceMessageIndex")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let selected: Vec<String> = response
                .get("selected")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let free_text = response
                .get("freeText")
                .or_else(|| response.get("free_text"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if !selected.is_empty() || !free_text.is_empty() {
                found.insert(
                    (source, interaction_id.to_string()),
                    AgentInteractionAnswer {
                        selected,
                        free_text,
                    },
                );
            }
        }
    }
    found
}

/// agent 界面直接回答了 question 时，优先把 transcript 里的答案写回 Decision
/// （历史可显示勾选态）；transcript 没有完整答案时才取消旧 Decision。
fn question_answers_match(existing: &Value, actual: &[Value]) -> bool {
    let Some(rows) = existing.get("answers").and_then(Value::as_array) else {
        return false;
    };
    if rows.len() != actual.len() {
        return false;
    }
    rows.iter().zip(actual).all(|(old, new)| {
        let old_selected = old.get("selected").and_then(Value::as_array);
        let new_selected = new.get("selected").and_then(Value::as_array);
        let selected_same = old_selected
            .zip(new_selected)
            .is_some_and(|(old, new)| old == new);
        let old_free = old
            .get("free_text")
            .and_then(Value::as_str)
            .unwrap_or("");
        let new_free = new
            .get("free_text")
            .and_then(Value::as_str)
            .unwrap_or("");
        selected_same && old_free == new_free
    })
}

fn cancel_stale_question_decisions(
    workbench: &Workbench,
    paths: &Paths,
    project: &Project,
    session_id: &str,
    current_group_key: Option<&str>,
    questions: &[Value],
) -> Result<bool, String> {
    let responses = agent_interaction_responses(workbench, session_id);
    let listed = decisions::list(paths, &json!({ "project_id": project.id }))?;
    let mut changed = false;
    for decision in listed["decisions"].as_array().into_iter().flatten() {
        if decision.get("source").and_then(Value::as_str) != Some("agent.question") {
            continue;
        }
        let status = decision
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("");
        let cancelled_without_answer =
            status == "cancelled" && decision.get("answer").is_none_or(Value::is_null);
        let resolved_auto = status == "resolved"
            && decision
                .get("resolution")
                .and_then(|value| value.get("source"))
                .and_then(Value::as_str)
                == Some("ai");
        if status != "pending" && !cancelled_without_answer && !resolved_auto {
            continue;
        }
        let links = decision.get("links").cloned().unwrap_or(json!({}));
        if links.get("session_id").and_then(Value::as_str) != Some(session_id) {
            continue;
        }
        let same_group = current_group_key.is_some_and(|key| {
            links.get("interaction_group_key").and_then(Value::as_str) == Some(key)
        }) || (questions.len() == 1
            && links
                .get("interaction_group_key")
                .is_none_or(Value::is_null)
            && links.get("interaction_id").and_then(Value::as_str)
                == questions[0].get("interaction_id").and_then(Value::as_str)
            && links.get("source_message_index").and_then(Value::as_u64)
                == questions[0]
                    .get("source_message_index")
                    .and_then(Value::as_u64));
        if status == "pending" && same_group {
            continue;
        }
        let Some(id) = decision.get("id").and_then(Value::as_str) else {
            continue;
        };
        let decision_questions = decision
            .get("questions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let answers: Option<Vec<Value>> = decision_questions
            .iter()
            .map(|question| {
                let interaction_id = question.get("interaction_id").and_then(Value::as_str)?;
                let source = question
                    .get("source_message_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let answer = responses.get(&(source, interaction_id.to_string()))?;
                let mut row = json!({
                    "key": question.get("key"),
                    "interaction_id": interaction_id,
                    "selected": answer.selected.clone(),
                });
                if !answer.free_text.is_empty() {
                    row["free_text"] = json!(answer.free_text);
                }
                Some(row)
            })
            .collect();
        if let Some(answers) = answers {
            if resolved_auto {
                // 自动审批已经写入推荐答案，但用户随后在 Agent 面板直接回答：
                // 以 transcript 为准重开并回填 human 答案，避免 Decision 永久停留在错答案。
                if question_answers_match(
                    decision.get("answer").unwrap_or(&Value::Null),
                    &answers,
                ) {
                    continue;
                }
                if decisions::reopen(
                    paths,
                    &json!({ "project_id": project.id, "id": id }),
                )
                .is_err()
                {
                    continue;
                }
                if decisions::resolve(
                    paths,
                    &json!({
                        "project_id": project.id,
                        "id": id,
                        "source": "human",
                        "rationale": "在 agent 界面直接回答（覆盖自动审批）",
                        "answer": { "answers": answers },
                    }),
                )
                .is_ok()
                {
                    changed = true;
                }
                continue;
            }
            // 旧版本直接 cancel 的历史 Decision 没有 answer；agent transcript 现已
            // 有完整答案时重开并回填，保证 WebXUI 历史能看到勾选项。
            if status == "cancelled" {
                let reopened = decisions::reopen(
                    paths,
                    &json!({ "project_id": project.id, "id": id }),
                );
                if reopened.is_err() {
                    continue;
                }
            }
            let resolved = decisions::resolve(
                paths,
                &json!({
                    "project_id": project.id,
                    "id": id,
                    "source": "human",
                    "rationale": "在 agent 界面直接回答",
                    "answer": { "answers": answers },
                }),
            );
            if resolved.is_ok() {
                changed = true;
                continue;
            }
            if status == "cancelled" {
                continue;
            }
        }
        if resolved_auto {
            continue;
        }
        if status == "cancelled" {
            continue;
        }
        decisions::cancel(
            paths,
            &json!({
                "project_id": project.id,
                "id": id,
                "source": "agent",
                "reason": "question answered outside WebXUI",
            }),
        )?;
        changed = true;
    }
    Ok(changed)
}

fn find_interaction_group_decision(
    paths: &Paths,
    project: &Project,
    session_id: &str,
    group_key: &str,
    questions: &[Value],
) -> Result<Option<(String, String)>, String> {
    let listed = decisions::list(paths, &json!({ "project_id": project.id }))?;
    let found = listed["decisions"].as_array().and_then(|decisions| {
        decisions.iter().find_map(|decision| {
            if decision.get("source").and_then(Value::as_str) != Some("agent.question") {
                return None;
            }
            if !matches!(
                decision.get("status").and_then(Value::as_str),
                Some("pending" | "resolved" | "skipped")
            ) {
                return None;
            }
            let links = decision.get("links")?;
            if links.get("session_id").and_then(Value::as_str) != Some(session_id) {
                return None;
            }
            let matches = links.get("interaction_group_key").and_then(Value::as_str)
                == Some(group_key)
                || (questions.len() == 1
                    && links.get("interaction_group_key").is_none_or(Value::is_null)
                    && links.get("interaction_id").and_then(Value::as_str)
                        == questions[0].get("interaction_id").and_then(Value::as_str)
                    && links.get("source_message_index").and_then(Value::as_u64)
                        == questions[0].get("source_message_index").and_then(Value::as_u64));
            matches.then(|| {
                (
                    decision.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                    decision
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                )
            })
        })
    });
    Ok(found)
}

fn push_audit(record: &mut Value, entry: Value) {
    if let Some(audit) = record.get_mut("approval_audit").and_then(Value::as_array_mut) {
        audit.push(entry);
    }
}

/// 审批真正的工具名：`tools_call` 是代理入口，真正方法在 arguments.name。
fn approval_tool_context(tool_name: &str, args: &Value) -> (String, Value) {
    if tool_name == "tools_call" {
        if let Some(target) = args
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return (
                target.to_string(),
                args.get("arguments").cloned().unwrap_or_else(|| json!({})),
            );
        }
    }
    (tool_name.to_string(), args.clone())
}

fn approval_question(tool_name: &str, target: &str) -> String {
    if tool_name == "tools_call" && target != tool_name {
        format!("agent 请求调用 {target}，是否批准？")
    } else {
        format!("agent 请求执行 {tool_name}，是否批准？")
    }
}

fn approval_context(tool_name: &str, target: &str, target_args: &Value) -> Value {
    json!({
        "tool_name": tool_name,
        "tool_target": target,
        "tool_arguments_summary": short_text(target_args, 800),
    })
}

/// 当前 session 里仍 pending、但 agent 侧已经没有待审批项的 Decision。
fn stale_approval_decisions(
    paths: &Paths,
    project: &Project,
    session_id: &str,
    pending_ids: &std::collections::BTreeSet<String>,
) -> Result<Vec<Value>, String> {
    let listed = decisions::list(paths, &json!({ "project_id": project.id }))?;
    Ok(listed["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|decision| {
            decision.get("status").and_then(Value::as_str) == Some("pending")
                && decision.get("source").and_then(Value::as_str) == Some("agent.approval")
        })
        .filter(|decision| {
            let links = decision.get("links").cloned().unwrap_or(json!({}));
            links.get("session_id").and_then(Value::as_str) == Some(session_id)
                && links
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !pending_ids.contains(id))
        })
        .cloned()
        .collect())
}

/// 直接在 agent 界面批准/拒绝后，agent 的 pending approval 消失；用 session_audit
/// 里的 ToolAudit 决策把 WebXUI 的审批 Decision 回写为已处理。
fn sync_agent_ui_approvals(
    workbench: &Workbench,
    paths: &Paths,
    project: &Project,
    session_id: &str,
    pending_ids: &std::collections::BTreeSet<String>,
    record: &mut Value,
    changed: &mut bool,
) -> Result<(), String> {
    let stale = stale_approval_decisions(paths, project, session_id, pending_ids)?;
    if stale.is_empty() {
        return Ok(());
    }
    let audit = workbench
        .agent
        .call("session_audit", json!({ "session_id": session_id }))?;
    let entries = audit
        .get("entries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for decision in stale {
        let Some(decision_id) = decision.get("id").and_then(Value::as_str) else {
            continue;
        };
        let links = decision.get("links").cloned().unwrap_or(json!({}));
        let Some(tool_call_id) = links.get("tool_call_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(entry) = entries.iter().find(|entry| {
            entry.get("tool_call_id").and_then(Value::as_str) == Some(tool_call_id)
                && matches!(
                    entry.get("decision").and_then(Value::as_str),
                    Some("approve" | "deny")
                )
        }) else {
            continue;
        };
        let outcome = entry
            .get("decision")
            .and_then(Value::as_str)
            .unwrap_or("deny");
        let rationale = if outcome == "approve" {
            "已在 agent 中批准"
        } else {
            "已在 agent 中拒绝"
        };
        let resolved = match decisions::resolve(
            paths,
            &json!({
                "project_id": project.id,
                "id": decision_id,
                "answer": { "optionId": outcome },
                "source": "human",
                "rationale": rationale,
            }),
        ) {
            Ok(resolved) => resolved,
            // 用户可能同时在 WebXUI 处理；已不是 pending 就跳过，不让轮询失败。
            Err(_) => continue,
        };
        let now = now_ms();
        push_audit(
            record,
            json!({
                "rule_id": "agent_ui",
                "tool_name": entry.get("tool_name").cloned().unwrap_or(Value::Null),
                "tool_call_id": tool_call_id,
                "session_id": session_id,
                "stage": record.get("stage").cloned().unwrap_or(Value::Null),
                "ticket_id": record.get("ticket_id").cloned().unwrap_or(Value::Null),
                "decision": if outcome == "approve" { "approved" } else { "denied" },
                "source": "agent_ui",
                "decision_id": decision_id,
                "revision": resolved
                    .get("revision")
                    .cloned()
                    .unwrap_or(Value::Null),
                "at_ms": now,
            }),
        );
        *changed = true;
    }
    Ok(())
}

/// 每次刷新待办时对一次：给旧的审批 Decision 补工具上下文，并把已在 agent 界面
/// 直接批准/拒绝、或 watcher 已停止的审批回写成已处理。列表读取是只读能力的封装，
/// 但纠偏的是本地 Decision 文件；失败不影响列表返回。
pub fn reconcile_approvals(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    // 事件只是通知，可能丢失；刷新待办时对本项目 open execution 做一次补查，
    // 找回丢失的 requested 事件（自动批准规则/Decision 创建仍走 approval_check）。
    let mut checked_executions = 0_u64;
    for record in list_executions(paths) {
        if record.get("project_id").and_then(Value::as_str) != Some(project.id.as_str())
            || !matches!(
                record.get("status").and_then(Value::as_str),
                Some("open" | "running")
            )
        {
            continue;
        }
        let Some(execution_id) = record.get("id").and_then(Value::as_str) else {
            continue;
        };
        let args = json!({
            "project_id": project.id,
            "execution_id": execution_id,
            "apply": true,
        });
        let _ = interaction_check(workbench, &args);
        if approval_check(workbench, &args).is_ok() {
            checked_executions += 1;
        }
    }
    let listed = decisions::list(paths, &json!({ "project_id": project.id }))?;
    let rows: Vec<Value> = listed["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|decision| {
            decision.get("status").and_then(Value::as_str) == Some("pending")
                && decision.get("source").and_then(Value::as_str) == Some("agent.approval")
        })
        .cloned()
        .collect();
    if rows.is_empty() {
        return Ok(json!({
            "updated": 0,
            "resolved": 0,
            "checked_executions": checked_executions,
        }));
    }
    let mut by_session: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for decision in rows {
        if let Some(session_id) = decision["links"]["session_id"].as_str() {
            by_session
                .entry(session_id.to_string())
                .or_default()
                .push(decision);
        }
    }
    let mut updated = 0_u64;
    let mut resolved_count = 0_u64;
    for (session_id, decisions) in by_session {
        let approvals = workbench
            .agent
            .call("pending_approvals", json!({ "session_id": session_id }))
            .ok()
            .and_then(|value| value.get("pending_approvals").cloned())
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        let pending: BTreeMap<String, Value> = approvals
            .iter()
            .filter_map(|approval| {
                let id = approval.get("tool_call_id").and_then(Value::as_str)?;
                Some((id.to_string(), approval.clone()))
            })
            .collect();
        let mut audit_cache: Option<Vec<Value>> = None;
        for decision in decisions {
            let Some(decision_id) = decision.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(tool_call_id) = decision["links"]["tool_call_id"].as_str() else {
                continue;
            };
            if let Some(approval) = pending.get(tool_call_id) {
                let tool_name = approval
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let args = approval.get("arguments").cloned().unwrap_or(Value::Null);
                let (target, target_args) = approval_tool_context(tool_name, &args);
                let mut context = approval_context(tool_name, &target, &target_args);
                context["project_id"] = json!(project.id);
                context["id"] = json!(decision_id);
                if decisions::set_tool_context(paths, &context)
                    .is_ok_and(|value| value.get("changed").and_then(Value::as_bool) == Some(true))
                {
                    updated += 1;
                }
                continue;
            }
            let entries = audit_cache.get_or_insert_with(|| {
                workbench
                    .agent
                    .call("session_audit", json!({ "session_id": session_id }))
                    .ok()
                    .and_then(|value| value.get("entries").cloned())
                    .and_then(|value| value.as_array().cloned())
                    .unwrap_or_default()
            });
            let Some(entry) = entries.iter().find(|entry| {
                entry.get("tool_call_id").and_then(Value::as_str) == Some(tool_call_id)
                    && matches!(
                        entry.get("decision").and_then(Value::as_str),
                        Some("approve" | "deny")
                    )
            }) else {
                continue;
            };
            let outcome = entry
                .get("decision")
                .and_then(Value::as_str)
                .unwrap_or("deny");
            let rationale = if outcome == "approve" {
                "已在 agent 中批准"
            } else {
                "已在 agent 中拒绝"
            };
            if decisions::resolve(
                paths,
                &json!({
                    "project_id": project.id,
                    "id": decision_id,
                    "answer": { "optionId": outcome },
                    "source": "human",
                    "rationale": rationale,
                }),
            )
            .is_ok()
            {
                resolved_count += 1;
            }
        }
    }
    Ok(json!({
        "updated": updated,
        "resolved": resolved_count,
        "checked_executions": checked_executions,
    }))
}

fn find_approval_decision(
    paths: &Paths,
    project: &Project,
    session_id: &str,
    tool_call_id: &str,
) -> Result<Option<(String, String)>, String> {
    let listed = decisions::list(paths, &json!({ "project_id": project.id }))?;
    let found = listed["decisions"].as_array().and_then(|decisions| {
        decisions.iter().find_map(|decision| {
            let links = decision.get("links")?;
            let status = decision.get("status").and_then(Value::as_str).unwrap_or("");
            let matches = matches!(status, "pending" | "resolved")
                && links.get("session_id").and_then(Value::as_str) == Some(session_id)
                && links.get("tool_call_id").and_then(Value::as_str) == Some(tool_call_id);
            matches.then(|| {
                (
                    decision.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                    status.to_string(),
                )
            })
        })
    });
    Ok(found)
}

pub fn approve(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let mut record = load_for_args(paths, arguments)?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let session_id = record
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "执行记录缺少 session_id".to_string())?
        .to_string();
    let tool_call_id = require_string(object, "tool_call_id")?.to_string();
    let decision = require_string(object, "decision")?.to_string();
    if !matches!(decision.as_str(), "approve" | "deny") {
        return Err("decision 必须是 approve 或 deny".to_string());
    }
    let remember = object
        .get("remember")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let current = current_revision(&project.workspace);
    let agent_reply = workbench.agent.call(
        "approve",
        json!({
            "session_id": session_id,
            "tool_call_id": tool_call_id,
            "decision": decision,
            "remember": remember && decision == "approve",
        }),
    )?;
    let now = now_ms();
    let stage = record.get("stage").cloned().unwrap_or(Value::Null);
    let ticket_id = record.get("ticket_id").cloned().unwrap_or(Value::Null);
    push_audit(
        &mut record,
        json!({
            "rule_id": "manual",
            "tool_name": object.get("tool_name").cloned().unwrap_or(Value::Null),
            "tool_call_id": tool_call_id,
            "session_id": session_id,
            "stage": stage,
            "ticket_id": ticket_id,
            "decision": decision,
            "remember": remember,
            "source": object.get("source").and_then(Value::as_str).unwrap_or("human"),
            "rationale": object.get("rationale").cloned().unwrap_or(Value::Null),
            "revision": current,
            "at_ms": now,
        }),
    );
    if remember && decision == "approve" {
        if let Some(remembered) = record.get_mut("remembered").and_then(Value::as_array_mut) {
            remembered.push(json!({
                "session_id": session_id,
                "tool_call_id": tool_call_id,
                "revision": current,
                "at_ms": now,
            }));
        }
    }
    record["updated_at_ms"] = json!(now);
    let id = record["id"].as_str().unwrap_or("").to_string();
    save_execution(paths, &id, &record)?;
    Ok(json!({
        "execution_id": id,
        "execution": record,
        "agent": agent_reply,
    }))
}

pub fn apply_decision(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let decision_id = require_string(object, "decision_id")?;
    let fetched = decisions::get(
        paths,
        &json!({ "project_id": project.id, "id": decision_id }),
    )?;
    let decision = fetched["decision"].clone();
    if decision.get("status").and_then(Value::as_str) != Some("resolved") {
        return Err(format!("Decision {decision_id} 尚未解决，不能回写 agent"));
    }
    let links = decision.get("links").cloned().unwrap_or(json!({}));
    let session_id = links
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("Decision {decision_id} 没有关联 session_id"))?
        .to_string();
    let mut record = find_by_session(paths, &session_id)?
        .ok_or_else(|| format!("没有 session_id {session_id} 对应的执行记录"))?;
    if decision.get("source").and_then(Value::as_str) == Some("agent.question") {
        let already_applied = record
            .get("interaction_audit")
            .and_then(Value::as_array)
            .is_some_and(|rows| {
                rows.iter().any(|row| {
                    row.get("decision_id").and_then(Value::as_str) == Some(decision_id)
                        && row.get("applied").and_then(Value::as_bool) == Some(true)
                })
            });
        if already_applied {
            let id = record["id"].as_str().unwrap_or("").to_string();
            return Ok(json!({
                "execution_id": id,
                "execution": record,
                "already_applied": true,
            }));
        }
        let answer = decision.get("answer").cloned().unwrap_or(json!({}));
        let mut responses: Vec<Value> = Vec::new();
        if let Some(answers) = answer.get("answers").and_then(Value::as_array) {
            for item in answers {
                let kind = item
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("question")
                    .to_string();
                let interaction_id = item
                    .get("interaction_id")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        format!("Decision {decision_id} 的 answers 项缺少 interaction_id")
                    })?
                    .to_string();
                let source_index = item
                    .get("source_message_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let selected: Vec<String> = item
                    .get("selected")
                    .and_then(Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let free_text = item
                    .get("free_text")
                    .or_else(|| item.get("freeText"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if selected.is_empty() && free_text.is_empty() {
                    return Err(format!(
                        "Decision {decision_id} 的问题 {interaction_id} 没有可回写的选择或自由填写"
                    ));
                }
                let mut response = json!({
                    "kind": kind,
                    "interactionId": interaction_id,
                    "sourceMessageIndex": source_index,
                    "selected": selected,
                });
                if !free_text.is_empty() {
                    response["freeText"] = json!(free_text);
                }
                responses.push(response);
            }
        } else {
            // 兼容旧单题 Decision（没有 answer.answers，只有 links 的单题字段）。
            let kind = links
                .get("interaction_kind")
                .and_then(Value::as_str)
                .unwrap_or("question")
                .to_string();
            let interaction_id = links
                .get("interaction_id")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("Decision {decision_id} 没有关联 interaction_id"))?
                .to_string();
            let source_index = links
                .get("source_message_index")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let selected: Vec<String> = if let Some(values) =
                answer.get("values").and_then(Value::as_array)
            {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            } else {
                answer
                    .get("value")
                    .and_then(Value::as_str)
                    .map(|value| vec![value.to_string()])
                    .unwrap_or_default()
            };
            let free_text = answer
                .get("free_text")
                .or_else(|| answer.get("freeText"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if selected.is_empty() && free_text.is_empty() {
                return Err(format!(
                    "Decision {decision_id} 没有可回写的交互选择或自由填写"
                ));
            }
            let mut response = json!({
                "kind": kind,
                "interactionId": interaction_id,
                "sourceMessageIndex": source_index,
                "selected": selected,
            });
            if !free_text.is_empty() {
                response["freeText"] = json!(free_text);
            }
            responses.push(response);
        }
        if responses.is_empty() {
            return Err(format!(
                "Decision {decision_id} 没有可回写的交互选择或自由填写"
            ));
        }
        let pending = workbench.agent.call(
            "pending_interactions",
            json!({ "session_id": session_id }),
        )?;
        let pending_rows = pending
            .get("pending_interactions")
            .and_then(Value::as_array)
            .ok_or_else(|| "agent.pending_interactions 返回格式不正确".to_string())?;
        responses.retain(|response| {
            let interaction_id = response["interactionId"].as_str().unwrap_or("");
            let source = response["sourceMessageIndex"].as_u64().unwrap_or(0);
            pending_rows.iter().any(|row| {
                row["interactionId"].as_str() == Some(interaction_id)
                    && row["sourceMessageIndex"].as_u64().unwrap_or(0) == source
            })
        });
        if responses.is_empty() {
            let id = record["id"].as_str().unwrap_or("").to_string();
            return Ok(json!({
                "execution_id": id,
                "execution": record,
                "already_applied": true,
            }));
        }
        let mut chat_arguments = json!({
            "session_id": session_id,
            "prompt": "",
            "interaction_responses": responses,
        });
        if let Some(limit) = workbench.max_model_steps() {
            chat_arguments["max_model_steps"] = json!(limit);
        }
        let reply = workbench.agent.call("chat", chat_arguments)?;
        let current = current_revision(&project.workspace);
        let now = now_ms();
        if let Some(audit) = record
            .get_mut("interaction_audit")
            .and_then(Value::as_array_mut)
        {
            for response in &responses {
                audit.push(json!({
                    "decision_id": decision_id,
                    "session_id": session_id,
                    "kind": response.get("kind").cloned().unwrap_or(json!("question")),
                    "interaction_id": response.get("interactionId").cloned().unwrap_or(Value::Null),
                    "source_message_index": response.get("sourceMessageIndex").cloned().unwrap_or(json!(0)),
                    "selected": response.get("selected").cloned().unwrap_or(json!([])),
                    "free_text": response.get("freeText").cloned().unwrap_or(Value::Null),
                    "applied": true,
                    "source": "decision",
                    "revision": current,
                    "at_ms": now,
                }));
            }
        }
        record["updated_at_ms"] = json!(now);
        let id = record["id"].as_str().unwrap_or("").to_string();
        save_execution(paths, &id, &record)?;
        return Ok(json!({
            "execution_id": id,
            "execution": record,
            "agent": reply,
        }));
    }
    let value = decision
        .get("answer")
        .and_then(|answer| answer.get("value"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !matches!(value, "approve" | "deny") {
        return Err(format!("Decision {decision_id} 的答案不是 approve/deny：{value}"));
    }
    let tool_call_id = links
        .get("tool_call_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("Decision {decision_id} 没有关联 tool_call_id"))?
        .to_string();
    let reply = workbench.agent.call(
        "approve",
        json!({
            "session_id": session_id,
            "tool_call_id": tool_call_id,
            "decision": value,
            "remember": false
        }),
    )?;
    let current = current_revision(&project.workspace);
    push_audit(
        &mut record,
        json!({
            "rule_id": "decision",
            "tool_call_id": tool_call_id,
            "session_id": session_id,
            "decision": value,
            "decision_id": decision_id,
            "source": "decision",
            "revision": current,
            "at_ms": now_ms(),
        }),
    );
    record["updated_at_ms"] = json!(now_ms());
    let id = record["id"].as_str().unwrap_or("").to_string();
    save_execution(paths, &id, &record)?;
    Ok(json!({ "execution_id": id, "execution": record, "agent": reply }))
}

/// 插件重启后恢复仍活跃执行的审批/提问 watch：只恢复 agent 仍在运行或
/// 仍有 pending approval/interaction 的 open execution，避免 question 只出现在
/// agent 面板、WebXUI 永远不生成 Decision。
/// 从执行记录反推 flow 完成信号；恢复 watcher 时必须带上，否则会话空闲后
/// 只会结束任务而不会唤醒正在 wait 的 flow 节点。
pub(super) fn is_terminal_execution_status(status: &str) -> bool {
    matches!(status, "completed" | "failed" | "cancelled" | "interrupted")
}

/// 中断会话或关联 run 已停止时收口执行记录；`Ok(None)` 表示仍应继续正常对账。
fn handle_dead_execution(
    workbench: &Workbench,
    execution_id: &str,
    status: &Value,
    run_id: Option<&str>,
) -> Result<Option<(&'static str, Option<&'static str>)>, String> {
    if status["session_status"]["interrupted"] == json!(true) {
        super::stop::interrupt_execution_by_id(
            workbench,
            execution_id,
            super::stop::AGENT_INTERRUPTED_REASON,
        )?;
        return Ok(Some(("interrupted", None)));
    }
    let Some(run_id) = run_id else {
        return Ok(None);
    };
    let Ok(run) = workbench.host_flow_run(run_id) else {
        return Ok(None);
    };
    let Some(target) = super::stop::stop_status_for_run(&run) else {
        return Ok(None);
    };
    super::stop::stop_execution_by_id(
        workbench,
        execution_id,
        target,
        "流程已停止",
        "flow",
        true,
    )?;
    Ok(Some(("run_stopped", Some(target))))
}

pub(super) fn derived_watch_signal(record: &Value) -> Option<(String, String, String)> {
    let stage = record.get("stage").and_then(Value::as_str)?;
    let (signal, suffix) = match stage {
        "requirement" => ("requirement.done", "-requirement-done"),
        "prototype" => ("prototype.generated", "-prototype-generated"),
        "spec" => ("spec.reviewed", "-spec-reviewed"),
        "complete" => ("completion.checked", "-completion-checked"),
        _ => return None,
    };
    let idempotency = record.get("idempotency_key").and_then(Value::as_str)?;
    let run_id = idempotency.strip_suffix(&format!("-{stage}"))?;
    if run_id.is_empty() {
        return None;
    }
    Some((
        run_id.to_string(),
        signal.to_string(),
        format!("{run_id}{suffix}"),
    ))
}

fn question_decision_still_pending(
    decision: &Value,
    pending: &std::collections::BTreeSet<(u64, String)>,
) -> bool {
    let mut checked = false;
    if let Some(rows) = decision.get("questions").and_then(Value::as_array) {
        for row in rows {
            let Some(interaction_id) = row.get("interaction_id").and_then(Value::as_str) else {
                continue;
            };
            checked = true;
            let source = row
                .get("source_message_index")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if pending.contains(&(source, interaction_id.to_string())) {
                return true;
            }
        }
    }
    if checked {
        return false;
    }
    let links = decision.get("links").cloned().unwrap_or(json!({}));
    let Some(interaction_id) = links.get("interaction_id").and_then(Value::as_str) else {
        return false;
    };
    let source = links
        .get("source_message_index")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    pending.contains(&(source, interaction_id.to_string()))
}

pub fn recover_watches(workbench: &Workbench) -> Result<Value, String> {
    workbench
        .agent
        .call("status", json!({}))
        .map_err(|error| format!("agent.status 失败：{error}"))?;
    let mut recovered = Vec::new();
    let mut skipped = Vec::new();
    for record in list_executions(workbench.paths()) {
        if !matches!(
            record.get("status").and_then(Value::as_str),
            Some("open" | "running")
        ) {
            continue;
        }
        let Some(project_id) = record.get("project_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(execution_id) = record.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Ok(status) = execution_get(
            workbench,
            &json!({ "project_id": project_id, "execution_id": execution_id }),
        ) else {
            continue;
        };
        let signal = derived_watch_signal(&record);
        let run_id = signal.as_ref().map(|(run_id, _, _)| run_id.as_str());
        match handle_dead_execution(workbench, execution_id, &status, run_id) {
            Ok(Some(_)) => continue,
            Ok(None) => {}
            Err(error) => {
                log_warn!("恢复 watcher 时检查执行 {execution_id} 停止状态失败：{error}");
                continue;
            }
        }
        if record.get("status").and_then(Value::as_str) == Some("running")
            && record.get("stage").and_then(Value::as_str) == Some("triage")
        {
            if let (Some(effort), Some(ticket_id)) = (
                record.get("effort").and_then(Value::as_str),
                record.get("ticket_id").and_then(Value::as_str),
            ) {
                let requirement_id = record.get("requirement_id").and_then(Value::as_str);
                match super::dev::ensure_triage_followup(
                    workbench,
                    project_id,
                    effort,
                    ticket_id,
                    requirement_id,
                    execution_id,
                ) {
                    Ok(task) => recovered.push(json!({
                        "execution_id": execution_id,
                        "followup_task_id": task.id,
                        "state": task.state,
                    })),
                    Err(error) => skipped.push(json!({
                        "execution_id": execution_id,
                        "error": error,
                    })),
                }
            }
        }
        let running = status["session_status"]["running"] == json!(true);
        let pending = status["pending_approvals"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
            || status["pending_interactions"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty());
        if !running && !pending {
            // 插件重启可能发生在 watcher 已空闲、但 flow 信号还没发出的窗口；
            // 对暂停在 wait 节点的旧 run 补发一次，避免永久卡住。
            if let Some((run_id, signal_name, signal_key)) = signal {
                let signaled = workbench
                    .signal_run(
                        &run_id,
                        &signal_name,
                        &signal_key,
                        json!({
                            "source": "agent.watch.recover",
                            "execution_id": execution_id,
                        }),
                    )
                    .is_ok();
                if signaled {
                    recovered.push(json!({
                        "execution_id": execution_id,
                        "task_id": Value::Null,
                        "state": "signaled",
                    }));
                }
            }
            continue;
        }
        let mut arguments = json!({
            "project_id": project_id,
            "execution_id": execution_id,
            "max_rounds": 28800,
        });
        if let Some((run_id, signal_name, signal_key)) = signal {
            arguments["run_id"] = json!(run_id);
            arguments["signal"] = json!(signal_name);
            arguments["signal_key"] = json!(signal_key);
        }
        match execution_watch(workbench, &arguments) {
            Ok(started) => recovered.push(json!({
                "execution_id": execution_id,
                "task_id": started["task_id"],
                "state": started["state"],
            })),
            Err(error) => skipped.push(json!({
                "execution_id": execution_id,
                "error": error,
            })),
        }
    }
    Ok(json!({ "recovered": recovered, "skipped": skipped }))
}

pub fn execution_watch(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?.to_string();
    let execution_id = require_string(object, "execution_id")?.to_string();
    let _ = load_execution(workbench.paths(), &execution_id)?;
    let interval = object
        .get("interval_ms")
        .and_then(Value::as_u64)
        .unwrap_or(15_000)
        .max(1);
    let max_rounds = object
        .get("max_rounds")
        .and_then(Value::as_u64)
        .unwrap_or(600)
        .max(1);
    let record = load_execution(workbench.paths(), &execution_id)?;
    let derived = derived_watch_signal(&record);
    let run_id = object
        .get("run_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| derived.as_ref().map(|(run_id, _, _)| run_id.clone()));
    let signal = object
        .get("signal")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| derived.as_ref().map(|(_, signal, _)| signal.clone()));
    let signal_key = object
        .get("signal_key")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| derived.as_ref().map(|(_, _, key)| key.clone()));
    let session_for_task = record
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    const WATCH_KIND: &str = "workbench.approval-watch";
    let base_key = format!("watch:{execution_id}");
    if let Some(existing) = workbench.running_task_with_prefix(WATCH_KIND, &base_key) {
        return Ok(json!({
            "accepted": true,
            "task_id": existing.id,
            "state": existing.state,
            "execution_id": execution_id,
            "reused": true,
        }));
    }
    // BackgroundRuntime 会复用 Completed 任务；基础键已完成后，新问题/审批
    // 必须开启下一代 watcher，否则同一 execution 的后续交互永远不会被回写。
    let task_key = if workbench.has_task_with_key(WATCH_KIND, &base_key) {
        format!("{base_key}:{}", now_ms())
    } else {
        base_key
    };
    let wb = workbench.clone();
    let project_for_task = project_id.clone();
    let execution_for_task = execution_id.clone();
    let task = workbench.spawn_task(
        WATCH_KIND,
        Some(&task_key),
        move |context| {
            let mut applied_decisions: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();
            let mut wake_seen = wb.wake_generation();
            let fallback = Duration::from_millis(interval);
            for round in 1..=max_rounds {
                // Decision 被人工解决后先回写 agent（审批走 approve，提问走
                // chat.interaction_responses；否则代理会一直等审批/等回答）。
                // 必须先回写再检查 pending：否则人工刚解决、agent 尚未收到 approve 时，
                // 下一轮 approval_check 会为同一个 tool_call_id 再建一张重复 Decision。
                if let Ok(listed) = super::decisions::list(
                    wb.paths(),
                    &json!({ "project_id": project_for_task }),
                ) {
                    let pending_interactions: Option<std::collections::BTreeSet<(u64, String)>> = wb
                        .agent
                        .call(
                            "pending_interactions",
                            json!({ "session_id": session_for_task }),
                        )
                        .ok()
                        .and_then(|value| {
                            value
                                .get("pending_interactions")
                                .and_then(Value::as_array)
                                .map(|rows| {
                                    rows.iter()
                                        .filter_map(|row| {
                                            let interaction_id = row
                                                .get("interactionId")
                                                .and_then(Value::as_str)?
                                                .to_string();
                                            let source = row
                                                .get("sourceMessageIndex")
                                                .and_then(Value::as_u64)
                                                .unwrap_or(0);
                                            Some((source, interaction_id))
                                        })
                                        .collect()
                                })
                        });
                    for decision in listed["decisions"].as_array().into_iter().flatten() {
                        if !matches!(
                            decision.get("source").and_then(Value::as_str),
                            Some("agent.approval" | "agent.question")
                        ) || decision.get("status").and_then(Value::as_str) != Some("resolved")
                        {
                            continue;
                        }
                        if decision["links"]["session_id"].as_str() != Some(session_for_task.as_str()) {
                            continue;
                        }
                        let Some(decision_id) = decision.get("id").and_then(Value::as_str) else {
                            continue;
                        };
                        if applied_decisions.contains(decision_id) {
                            continue;
                        }
                        let source = decision
                            .get("source")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if source == "agent.question" {
                            let Some(pending) = &pending_interactions else {
                                // 查询 pending 失败时本轮不投递，下一轮重试；宁可延迟，
                                // 也不能把已经在 Agent 面板回答过的旧答案重复发一遍。
                                continue;
                            };
                            if !question_decision_still_pending(decision, pending) {
                                // 已在 Agent 面板回答（或已由另一条路径消费）的旧提问，
                                // 不再重复投递 interaction_responses。
                                applied_decisions.insert(decision_id.to_string());
                                continue;
                            }
                        }
                        // agent.chat 可能因为会话正在运行而暂时失败；成功才记已回写，
                        // 失败留到下一轮重试，避免 Decision 已 resolve 但 agent 永远收不到答案。
                        if apply_decision(
                            &wb,
                            &json!({
                                "project_id": project_for_task,
                                "decision_id": decision_id,
                            }),
                        )
                        .is_ok()
                        {
                            applied_decisions.insert(decision_id.to_string());
                        }
                    }
                }
                // 审批/提问由宿主事件驱动，这里只处理已验证的 Decision 回写与生命周期状态。
                if let Ok(status) = execution_get(
                    &wb,
                    &json!({
                        "project_id": project_for_task,
                        "execution_id": execution_for_task
                    }),
                ) {
                    let execution_state = status["execution"]["status"]
                        .as_str()
                        .unwrap_or("");
                    if is_terminal_execution_status(execution_state) {
                        return Ok(json!({
                            "execution_id": execution_for_task,
                            "rounds": round,
                            "stopped": "execution_stopped",
                            "status": execution_state,
                        }));
                    }
                    match handle_dead_execution(
                        &wb,
                        &execution_for_task,
                        &status,
                        run_id.as_deref(),
                    ) {
                        Ok(Some((stopped, target))) => {
                            return Ok(json!({
                                "execution_id": execution_for_task,
                                "rounds": round,
                                "stopped": stopped,
                                "status": target,
                            }));
                        }
                        Ok(None) => {}
                        Err(error) => {
                            log_warn!(
                                "检查执行 {execution_for_task} 停止状态失败：{error}"
                            );
                            return Ok(json!({
                                "execution_id": execution_for_task,
                                "rounds": round,
                                "stopped": "stop_failed",
                                "error": error,
                            }));
                        }
                    }
                    let running = status["session_status"]["running"] == json!(true);
                    let pending = status["pending_approvals"]
                        .as_array()
                        .map(|rows| !rows.is_empty())
                        .unwrap_or(false)
                        || status["pending_interactions"]
                            .as_array()
                            .map(|rows| !rows.is_empty())
                            .unwrap_or(false);
                    if !running && !pending {
                        let mut signaled = false;
                        if let (Some(run_id), Some(signal), Some(signal_key)) =
                            (run_id.as_deref(), signal.as_deref(), signal_key.as_deref())
                        {
                            signaled = wb
                                .signal_run(
                                    run_id,
                                    signal,
                                    signal_key,
                                    json!({
                                        "source": "agent.watch",
                                        "execution_id": execution_for_task,
                                        "rounds": round,
                                    }),
                                )
                                .ok()
                                .is_some_and(|value| {
                                    value.get("ok").and_then(Value::as_bool) != Some(false)
                                });
                        }
                        return Ok(json!({
                            "execution_id": execution_for_task,
                            "rounds": round,
                            "stopped": "idle",
                            "signaled": signaled,
                        }));
                    }
                }
                if round == max_rounds {
                    break;
                }
                match wb.wait_for_wake(&mut wake_seen, &context.cancel, fallback) {
                    WakeResult::Woken | WakeResult::Timeout => {}
                    WakeResult::Cancelled => {
                        return Ok(json!({
                            "execution_id": execution_for_task,
                            "rounds": round,
                            "stopped": "cancelled",
                        }));
                    }
                }
            }
            Ok(json!({
                "execution_id": execution_for_task,
                "rounds": max_rounds,
                "stopped": "max_rounds",
            }))
        },
    )?;
    Ok(json!({
        "accepted": true,
        "task_id": task.id,
        "state": task.state,
        "execution_id": execution_id,
    }))
}
