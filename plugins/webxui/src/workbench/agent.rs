//! agent 执行器与审批规则接入（票 08）。
//!
//! 工作台只负责执行记录、安全默认审批规则、审批轮询与 Decision 桥；不包装
//! `agent.chat`、不编排 flow、不切 active。创建会话用 S4 的 `session_new
//! active=false`（先 `project_open` 登记工作区），审批/交互/状态都按
//! `session_id` 寻址。

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};
use svcd_plugin::Peer;

use super::agent_rules::{classify_approval, short_text};
use super::artifacts;
use super::decisions;
use super::store::{
    atomic_write, current_revision, now_ms, project, require_complex, require_string, Project,
};
use super::tasks::Workbench;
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

fn find_by_session(paths: &Paths, session_id: &str) -> Result<Option<Value>, String> {
    let dir = executions_dir(paths);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(None);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        if record.get("session_id").and_then(Value::as_str) == Some(session_id) {
            return Ok(Some(record));
        }
    }
    Ok(None)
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
        Some(session_id) => session_id.to_string(),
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
            let created = workbench.agent.call(
                "session_new",
                json!({ "project": name, "active": false, "title": title }),
            )?;
            created
                .get("session_id")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("agent.session_new 没有返回 session_id：{created}"))?
                .to_string()
        }
    };
    let now = now_ms();
    let record = json!({
        "id": id,
        "project_id": project.id,
        "stage": object.get("stage").cloned().unwrap_or(Value::Null),
        "ticket_id": object.get("ticket_id").cloned().unwrap_or(Value::Null),
        "requirement_id": object.get("requirement_id").cloned().unwrap_or(Value::Null),
        "effort": object.get("effort").cloned().unwrap_or(Value::Null),
        "purpose": object.get("purpose").cloned().unwrap_or(Value::Null),
        "session_id": session_id,
        "workspace": project.workspace.to_string_lossy(),
        "status": "open",
        "idempotency_key": idempotency_key,
        "revision": current_revision(&project.workspace),
        "approval_audit": [],
        "interaction_audit": [],
        "remembered": [],
        "created_at_ms": now,
        "updated_at_ms": now,
    });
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
        let (action, rule_id, reason) = classify_approval(&tool_name, &args, &project.workspace);
        let now = now_ms();
        let mut row = json!({
            "tool_call_id": tool_call_id,
            "tool_name": tool_name,
            "rule_id": rule_id,
            "reason": reason,
            "arguments_summary": short_text(&args, 240),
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
                Some((id, status)) => (id, Some(status)),
                None if apply => {
                    let opened = decisions::open(
                        paths,
                        &json!({
                            "project_id": project.id,
                            "question": format!("agent 请求执行 {tool_name}，是否批准？"),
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
                        }),
                    )?;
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
    let mut questions = Vec::new();
    let mut refs = Vec::new();
    for interaction in interactions {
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
        }));
        refs.push(format!("{kind}:{source_index}:{ordinal}:{interaction_id}"));
    }
    let mut decision_id = String::new();
    let mut action = "decision_needed";
    let mut changed = false;
    if !questions.is_empty() {
        let group_key = super::store::stable_hash(&format!(
            "{}|{}",
            session_id,
            refs.join("|")
        ))[..12]
            .to_string();
        let existing = find_interaction_group_decision(
            paths,
            &project,
            &session_id,
            &group_key,
            questions.as_slice(),
        )?;
        let (id, state) = match existing {
            Some((id, status)) => {
                let action = if status == "pending" {
                    "decision_pending"
                } else {
                    "decision_resolved"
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
                let opened = decisions::open(
                    paths,
                    &json!({
                        "project_id": project.id,
                        "question": question,
                        "options": options,
                        "questions": questions.clone(),
                        "allow_free_text": false,
                        "resolver": {"kind": "human", "auto": false},
                        "source": "agent.question",
                        "session_id": session_id,
                        "stage": stage.clone(),
                        "ticket_id": ticket_id.clone(),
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
        }
        decision_id = id;
        action = state;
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
    record["updated_at_ms"] = json!(now_ms());
    let execution_id = record["id"].as_str().unwrap_or("").to_string();
    save_execution(paths, &execution_id, &record)?;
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
    Ok(json!({
        "execution_id": execution_id,
        "execution": record,
        "results": results,
    }))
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
                if selected.is_empty() {
                    return Err(format!(
                        "Decision {decision_id} 的问题 {interaction_id} 没有可回写的选择"
                    ));
                }
                responses.push(json!({
                    "kind": kind,
                    "interactionId": interaction_id,
                    "sourceMessageIndex": source_index,
                    "selected": selected,
                }));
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
            if selected.is_empty() {
                return Err(format!("Decision {decision_id} 没有可回写的交互选择"));
            }
            responses.push(json!({
                "kind": kind,
                "interactionId": interaction_id,
                "sourceMessageIndex": source_index,
                "selected": selected,
            }));
        }
        if responses.is_empty() {
            return Err(format!("Decision {decision_id} 没有可回写的交互选择"));
        }
        let reply = workbench.agent.call(
            "chat",
            json!({
                "session_id": session_id,
                "prompt": "",
                "max_model_steps": 64,
                "interaction_responses": responses,
            }),
        )?;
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
pub fn recover_watches(workbench: &Workbench) -> Result<Value, String> {
    workbench
        .agent
        .call("status", json!({}))
        .map_err(|error| format!("agent.status 失败：{error}"))?;
    let mut recovered = Vec::new();
    let mut skipped = Vec::new();
    for record in list_executions(workbench.paths()) {
        if record.get("status").and_then(Value::as_str) != Some("open") {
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
        let running = status["session_status"]["running"] == json!(true);
        let pending = status["pending_approvals"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
            || status["pending_interactions"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty());
        if !running && !pending {
            continue;
        }
        match execution_watch(
            workbench,
            &json!({
                "project_id": project_id,
                "execution_id": execution_id,
                "interval_ms": 250,
                "max_rounds": 28800,
            }),
        ) {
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
        .unwrap_or(200)
        .max(1);
    let max_rounds = object
        .get("max_rounds")
        .and_then(Value::as_u64)
        .unwrap_or(600)
        .max(1);
    let session_for_task = load_execution(workbench.paths(), &execution_id)?
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let wb = workbench.clone();
    let project_for_task = project_id.clone();
    let execution_for_task = execution_id.clone();
    let task = workbench.spawn_task(
        "workbench.approval-watch",
        Some(&format!("watch:{execution_id}")),
        move |context| {
            let mut applied_decisions: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();
            for round in 1..=max_rounds {
                if Workbench::sleep_task(&context.cancel, interval) {
                    return Ok(json!({
                        "execution_id": execution_for_task,
                        "rounds": round,
                        "stopped": "cancelled",
                    }));
                }
                // Decision 被人工解决后先回写 agent（审批走 approve，提问走
                // chat.interaction_responses；否则代理会一直等审批/等回答）。
                // 必须先回写再检查 pending：否则人工刚解决、agent 尚未收到 approve 时，
                // 下一轮 approval_check 会为同一个 tool_call_id 再建一张重复 Decision。
                if let Ok(listed) = super::decisions::list(
                    wb.paths(),
                    &json!({ "project_id": project_for_task }),
                ) {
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
                        if !applied_decisions.insert(decision_id.to_string()) {
                            continue;
                        }
                        let _ = apply_decision(
                            &wb,
                            &json!({
                                "project_id": project_for_task,
                                "decision_id": decision_id,
                            }),
                        );
                    }
                }
                // agent 插件短暂不可用/重启时不要让 watch 任务直接失败退出；
                // 继续轮询，等 agent 回来后仍能桥接 pending approval/question。
                let _ = approval_check(
                    &wb,
                    &json!({
                        "project_id": project_for_task,
                        "execution_id": execution_for_task,
                        "apply": true
                    }),
                );
                let _ = interaction_check(
                    &wb,
                    &json!({
                        "project_id": project_for_task,
                        "execution_id": execution_for_task,
                        "apply": true
                    }),
                );
                let Ok(status) = execution_get(
                    &wb,
                    &json!({
                        "project_id": project_for_task,
                        "execution_id": execution_for_task
                    }),
                ) else {
                    continue;
                };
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
                    return Ok(json!({
                        "execution_id": execution_for_task,
                        "rounds": round,
                        "stopped": "idle",
                    }));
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
