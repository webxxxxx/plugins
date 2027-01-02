//! 项目级需求记录（多需求工作台）：原始输入、阻塞依赖与派生状态。
//!
//! 事实源放在 `<workspace>/.workbench/requirements.json`；deck 仍是每个需求
//! effort 的 map/spec/ticket 事实源，流程唯一事实源是该需求最近的
//! `webxui.workbench.delivery` run。需求状态不落盘，由该 run 的节点状态投影。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::flows::FlowHost;
use super::store::{
    atomic_write, commit, current_revision, now_ms, project, require_complex, require_string,
    Project,
};
use super::tasks::Workbench;
use super::tracker;
use crate::components::Paths;

fn store_path(project: &Project) -> PathBuf {
    project.workspace.join(".workbench").join("requirements.json")
}

fn load_store(project: &Project) -> Result<Value, String> {
    let path = store_path(project);
    match fs::read(&path) {
        Ok(bytes) => {
            let value: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))?;
            if value.get("requirements").and_then(Value::as_array).is_none() {
                return Err(format!("{} 缺少 requirements 数组", path.display()));
            }
            Ok(value)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(json!({
            "version": 1,
            "next_id": 1,
            "requirements": []
        })),
        Err(error) => Err(format!("读取需求记录失败：{error}")),
    }
}

fn write_store(project: &Project, store: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(store).map_err(|error| error.to_string())?;
    atomic_write(&store_path(project), &bytes)
}

fn save_store(project: &Project, store: &Value, message: &str) -> Result<Value, String> {
    write_store(project, store)?;
    commit(&project.workspace, message)
}

fn rows(store: &Value) -> Vec<Value> {
    store
        .get("requirements")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn find_row<'a>(rows: &'a [Value], id: &str) -> Option<&'a Value> {
    rows.iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id))
}

fn string_list(value: Option<&Value>, field: &str) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let array = value
        .as_array()
        .ok_or_else(|| format!("{field} 必须是需求 id 数组"))?;
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    for item in array {
        let id = item
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| format!("{field} 只能包含非空需求 id"))?;
        if !seen.insert(id.to_string()) {
            return Err(format!("{field} 包含重复需求 id：{id}"));
        }
        rows.push(id.to_string());
    }
    Ok(rows)
}

fn title_from_body(body: &str) -> String {
    let line = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("需求");
    let mut out = String::new();
    for ch in line.chars() {
        if out.chars().count() >= 40 {
            break;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

fn validate_dependencies(
    rows: &[Value],
    current_id: Option<&str>,
    blocked_by: &[String],
) -> Result<(), String> {
    let known: BTreeSet<String> = rows
        .iter()
        .filter_map(|row| row.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    for blocker in blocked_by {
        if Some(blocker.as_str()) == current_id {
            return Err("需求不能阻塞自己".to_string());
        }
        if !known.contains(blocker) {
            return Err(format!("blocked_by 引用了不存在的需求：{blocker}"));
        }
    }
    let Some(current_id) = current_id else {
        return Ok(());
    };
    // 新边 current_id → blocker；检查 blocker 是否已经（直接/间接）依赖 current_id。
    let graph: BTreeMap<String, Vec<String>> = rows
        .iter()
        .filter_map(|row| {
            let id = row.get("id").and_then(Value::as_str)?.to_string();
            let deps = row
                .get("blocked_by")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Some((id, deps))
        })
        .collect();
    for blocker in blocked_by {
        let mut seen = BTreeSet::new();
        let mut queue = vec![blocker.clone()];
        while let Some(id) = queue.pop() {
            if id == current_id {
                return Err(format!("blocked_by 会形成循环依赖：{current_id} ↔ {blocker}"));
            }
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(next) = graph.get(&id) {
                queue.extend(next.iter().cloned());
            }
        }
    }
    Ok(())
}

fn effort_slug(project: &Project, requirement_id: &str) -> String {
    format!("{}-{}", project.slug, requirement_id)
}

fn effort_of<'a>(snapshot: &'a Value, slug: &str) -> Option<&'a Value> {
    snapshot
        .get("efforts")
        .and_then(Value::as_array)?
        .iter()
        .find(|effort| effort.get("slug").and_then(Value::as_str) == Some(slug))
}

fn issue_is_wayfinder(issue: &Value) -> bool {
    issue
        .get("labels")
        .and_then(Value::as_array)
        .is_some_and(|labels| {
            labels
                .iter()
                .filter_map(Value::as_str)
                .any(|label| label.starts_with("wayfinder:"))
        })
}

fn issue_kind(issue: &Value) -> &'static str {
    if issue.get("type").and_then(Value::as_str) == Some("bug") {
        return "bug";
    }
    let labels = issue
        .get("labels")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    if labels.iter().any(|label| *label == "bug") {
        "bug"
    } else {
        "ticket"
    }
}

fn issue_key(issue: &Value) -> String {
    issue
        .get("number")
        .and_then(Value::as_u64)
        .map(|number| number.to_string())
        .or_else(|| issue.get("slug").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

fn related_tickets(snapshot: &Value, slug: &str) -> Vec<Value> {
    let Some(effort) = effort_of(snapshot, slug) else {
        return Vec::new();
    };
    effort
        .get("issues")
        .and_then(Value::as_array)
        .map(|issues| {
            issues
                .iter()
                .filter(|issue| !issue_is_wayfinder(issue))
                .map(|issue| {
                    json!({
                        "id": issue_key(issue),
                        "title": issue.get("title").cloned().unwrap_or(Value::Null),
                        "kind": issue_kind(issue),
                        "open": issue.get("isOpen").and_then(Value::as_bool).unwrap_or(true),
                        "status": issue.get("status").cloned().unwrap_or(Value::Null),
                        "labels": issue.get("labels").cloned().unwrap_or(json!([])),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

struct Derived {
    rows: BTreeMap<String, Value>,
    snapshot: Value,
    statuses: BTreeMap<String, (String, bool, Vec<String>)>,
    active: BTreeSet<String>,
    flow_errors: BTreeMap<String, Value>,
    flow_runs: BTreeMap<String, Value>,
    recoveries: BTreeMap<String, RecoveryOverlay>,
}

#[derive(Clone)]
pub(super) struct RecoveryOverlay {
    pub(super) stage: String,
    pub(super) session_id: String,
}

struct FlowStepDef {
    id: &'static str,
    label: &'static str,
    nodes: &'static [&'static str],
}

const FLOW_STEPS: [FlowStepDef; 7] = [
    FlowStepDef {
        id: "requirement",
        label: "需求与 G1",
        nodes: &[
            "agent_prompt",
            "delivery_policy",
            "require_prompt",
            "require",
            "require_check",
            "route",
        ],
    },
    FlowStepDef {
        id: "prototype",
        label: "原型与 G2",
        nodes: &[
            "proto_prompt",
            "proto",
            "proto_check",
        ],
    },
    FlowStepDef {
        id: "tickets",
        label: "拆票",
        nodes: &["tickets_prompt", "tickets", "tickets_check"],
    },
    FlowStepDef {
        id: "development",
        label: "开发与集成",
        nodes: &[
            "commit",
            "dev_worktree",
            "dev_segments",
            "dev",
            "dev_commit",
            "integrate",
            "dev_check",
        ],
    },
    FlowStepDef {
        id: "quality",
        label: "质量与 G4",
        nodes: &["quality_prompt", "quality", "quality_check"],
    },
    FlowStepDef {
        id: "build",
        label: "构建",
        nodes: &["build"],
    },
    FlowStepDef {
        id: "release",
        label: "发布",
        nodes: &["publish"],
    },
];

fn node_state<'a>(
    nodes: Option<&'a serde_json::Map<String, Value>>,
    id: &str,
) -> Option<&'a str> {
    nodes
        .and_then(|map| map.get(id))
        .and_then(|node| node.get("state"))
        .and_then(Value::as_str)
}

/// 把单条权威 RunView 投影成工作台 7 步步骤条；调用方在需求没有 run 时返回 null。
pub(super) fn flow_run_view(run: &Value) -> Value {
    let status = run
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let pause_reason = run.get("pause_reason").and_then(Value::as_str);
    let pause_node = run.get("pause_node").and_then(Value::as_str);
    let parked_node = run.get("parked_node").and_then(Value::as_str);
    let nodes = run.get("nodes").and_then(Value::as_object);
    let failed_node = failed_top_level_node(run);
    let prototype_skipped = nodes
        .and_then(|map| map.get("route"))
        .and_then(|node| node.get("output"))
        .and_then(|output| output.get("next"))
        .and_then(Value::as_str)
        == Some("spec");
    let waiting_node = if status == "parked" {
        parked_node
    } else if status == "paused" {
        pause_node
    } else {
        None
    };
    let mut steps: Vec<(&'static str, &'static str, &'static str)> = FLOW_STEPS
        .iter()
        .map(|step| {
            let state = if step.id == "prototype" && prototype_skipped {
                "skipped"
            } else {
                let mut node_states = Vec::new();
                for node in step.nodes {
                    if let Some(state) = node_state(nodes, node) {
                        node_states.push(state);
                    }
                }
                let has = |target: &str| node_states.iter().any(|state| *state == target);
                let waiting_here =
                    waiting_node.is_some_and(|node| step.nodes.contains(&node));
                if has("failed") {
                    "failed"
                } else if has("cancelled") {
                    "cancelled"
                } else if waiting_here {
                    "waiting"
                } else if has("started") || has("pending") {
                    "active"
                } else if has("succeeded")
                    && node_states
                        .iter()
                        .all(|state| matches!(*state, "succeeded" | "skipped"))
                {
                    "done"
                } else if !node_states.is_empty()
                    && node_states.iter().all(|state| *state == "skipped")
                {
                    "skipped"
                } else {
                    "pending"
                }
            };
            (step.id, step.label, state)
        })
        .collect();
    let mut current = steps
        .iter()
        .position(|(_, _, state)| matches!(*state, "failed" | "waiting" | "active" | "cancelled"));
    if current.is_none() && matches!(status, "paused" | "parked") {
        if let Some(index) = steps.iter().position(|(_, _, state)| *state == "pending") {
            steps[index].2 = "waiting";
            current = Some(index);
        }
    }
    if current.is_none() && status == "running" {
        if let Some(index) = steps.iter().position(|(_, _, state)| *state == "pending") {
            steps[index].2 = "active";
            current = Some(index);
        }
    }
    if current.is_none() && status == "queued" {
        current = steps.iter().position(|(_, _, state)| *state == "pending");
    }
    let current_step = current.map(|index| steps[index].0);
    json!({
        "run_id": run.get("run_id").or_else(|| run.get("id")).cloned().unwrap_or(Value::Null),
        "status": status,
        "pause_reason": pause_reason,
        "pause_node": pause_node,
        "parked_node": parked_node,
        "failed_node": failed_node,
        "wait_id": run.get("wait_id").cloned().unwrap_or(Value::Null),
        "error": run.get("error").cloned().unwrap_or(Value::Null),
        "started_at": run.get("started_at").cloned().unwrap_or(Value::Null),
        "finished_at": run.get("finished_at").cloned().unwrap_or(Value::Null),
        "current_step": current_step,
        "steps": steps.iter().map(|(id, label, state)| json!({
            "id": id,
            "label": label,
            "state": state,
        })).collect::<Vec<_>>(),
    })
}

/// 失败节点必须能在宿主 `flow.runs.retry` 中按顶层节点重试；这里只从交付图的
/// 顶层节点里找，避免把嵌套/展示用 key 当成可重试节点。
fn failed_top_level_node(run: &Value) -> Option<&'static str> {
    let nodes = run.get("nodes").and_then(Value::as_object)?;
    FLOW_STEPS
        .iter()
        .flat_map(|step| step.nodes.iter().copied())
        .find(|node| {
            nodes
                .get(*node)
                .and_then(|entry| entry.get("state"))
                .and_then(Value::as_str)
                == Some("failed")
        })
}

fn run_error_detail(run: &Value) -> Option<&str> {
    let detail = match run.get("error") {
        Some(Value::String(message)) => Some(message.as_str()),
        Some(Value::Object(error)) => error
            .get("detail")
            .and_then(Value::as_str)
            .or_else(|| error.get("message").and_then(Value::as_str)),
        _ => None,
    };
    detail.map(str::trim).filter(|value| !value.is_empty())
}

fn run_cancel_detail(run: &Value) -> Option<&str> {
    run.get("error")
        .and_then(Value::as_object)
        .and_then(|error| error.get("detail"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn run_error_message(run: &Value) -> String {
    run_error_detail(run)
        .unwrap_or("流程执行失败")
        .to_string()
}

fn run_cancel_message(run: &Value) -> String {
    match run_cancel_detail(run) {
        Some(detail) => format!("流程已取消：{detail}"),
        None => "流程已取消".to_string(),
    }
}

/// 每个需求最近一条 flow run（不论状态），用于把 flow 失败原因同步到需求。 
pub(super) fn latest_runs_for_project(
    host: &dyn FlowHost,
    project_id: &str,
) -> Result<BTreeMap<String, Value>, String> {
    let mut latest: BTreeMap<String, (String, Value)> = BTreeMap::new();
    let listed = host.list_runs(json!({
        "flow": super::delivery::DELIVERY_FLOW_ID,
        "limit": 1000,
    }))?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    for run in runs {
        let Some(run_id) = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Ok(full) = host.get_run(json!({ "id": run_id })) else {
            continue;
        };
        let input = full.get("input").cloned().unwrap_or(Value::Null);
        if input.get("project_id").and_then(Value::as_str) != Some(project_id) {
            continue;
        }
        let Some(requirement_id) = input.get("requirement_id").and_then(Value::as_str) else {
            continue;
        };
        let started_at = full
            .get("started_at")
            .or_else(|| run.get("started_at"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let replace = latest
            .get(requirement_id)
            .is_none_or(|(previous, _)| started_at >= *previous);
        if replace {
            latest.insert(requirement_id.to_string(), (started_at, full));
        }
    }
    Ok(latest
        .into_iter()
        .map(|(id, (_, run))| (id, run))
        .collect())
}

/// 最新 run 已失败/取消，但属于该 run 的托管会话仍在运行：这是一次正在进行的
/// 恢复执行，不能继续把需求投影成“已停止/失败”。这里只读会话标识，不把会话
/// 内容带入工作台。
pub(super) fn active_recoveries(
    workbench: &Workbench,
    latest_runs: &BTreeMap<String, Value>,
) -> BTreeMap<String, RecoveryOverlay> {
    let failed_runs: Vec<(String, String)> = latest_runs
        .iter()
        .filter(|(_, run)| {
            matches!(
                run.get("status").and_then(Value::as_str),
                Some("failed" | "cancelled")
            )
        })
        .filter_map(|(requirement_id, run)| {
            let run_id = run
                .get("run_id")
                .or_else(|| run.get("id"))
                .and_then(Value::as_str)?
                .to_string();
            Some((requirement_id.clone(), run_id))
        })
        .collect();
    let mut overlays = BTreeMap::new();
    if failed_runs.is_empty() {
        return overlays;
    }
    let Ok(listed) = workbench.agent.call("sessions_list", json!({})) else {
        return overlays;
    };
    let sessions = listed
        .get("sessions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for session in sessions {
        if session.get("running").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let Some(unit) = session
            .get("managed_work_unit_id")
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(session_id) = session.get("id").and_then(Value::as_str) else {
            continue;
        };
        for (requirement_id, run_id) in &failed_runs {
            let prefix = format!("wu-{run_id}:");
            let Some(rest) = unit.strip_prefix(&prefix) else {
                continue;
            };
            let stage = rest.split(':').next().unwrap_or("").to_string();
            if stage.is_empty() {
                continue;
            }
            overlays
                .entry(requirement_id.clone())
                .or_insert_with(|| RecoveryOverlay {
                    stage,
                    session_id: session_id.to_string(),
                });
        }
    }
    overlays
}

fn step_for_node(node: &str) -> Option<&'static str> {
    FLOW_STEPS
        .iter()
        .find(|step| step.nodes.contains(&node))
        .map(|step| step.id)
}

/// 把 failed run 的步骤条改写成“恢复执行中”：真实 run 仍是 failed，恢复会话
/// 的 stage 对应步骤显示为进行中，后续步骤不显示为失败。操作入口由 recovering
/// 标记关闭，避免把 failed run 当成 active run 调用 pause/cancel。
fn flow_run_recovery_view(run: &Value, overlay: &RecoveryOverlay) -> Value {
    let mut view = flow_run_view(run);
    let target_step = step_for_node(&overlay.stage);
    view["status"] = json!("running");
    view["recovering"] = json!(true);
    view["recovery_stage"] = json!(overlay.stage);
    view["recovery_session_id"] = json!(overlay.session_id);
    view["error"] = Value::Null;
    view["retry_node"] = Value::Null;
    if let Some(target_step) = target_step {
        if let Some(steps) = view.get_mut("steps").and_then(Value::as_array_mut) {
            if let Some(target) = steps.iter().position(|step| {
                step.get("id").and_then(Value::as_str) == Some(target_step)
            }) {
                for (index, step) in steps.iter_mut().enumerate() {
                    let state = step.get("state").and_then(Value::as_str).unwrap_or("");
                    if index < target {
                        if matches!(state, "failed" | "active" | "waiting") {
                            step["state"] = json!("done");
                        }
                    } else if index == target {
                        step["state"] = json!("active");
                    } else if state != "skipped" {
                        step["state"] = json!("pending");
                    }
                }
                view["current_step"] = json!(target_step);
            }
        }
    }
    view
}

fn retry_target_node(snapshot: &Value, effort: &str, run: &Value) -> Option<&'static str> {
    let failed = failed_top_level_node(run)?;
    if failed == "dev_check"
        && node_state(
            run.get("nodes").and_then(Value::as_object),
            "dev",
        ) == Some("succeeded")
    {
        let has_open = tracker::ticket_rows_for_slug(snapshot, effort)
            .iter()
            .any(|ticket| {
                ticket.get("status").and_then(Value::as_str) != Some("done")
            });
        if has_open {
            // dev_check 只检查票据是否完成；票没完成说明真正缺失的是上游 dev 工作。
            return Some("dev");
        }
    }
    Some(failed)
}

/// 恢复会话正在 dev 阶段时，当前实际在做的票：已有 doing 保持；否则取第一张
/// ready 的未完成票，再不行取第一张未完成票。顺序与 tracker 的票序一致。
pub(super) fn active_dev_ticket_id(snapshot: &Value, effort: &str) -> Option<String> {
    let rows = tracker::ticket_rows_for_slug(snapshot, effort);
    if let Some(doing) = rows.iter().find(|row| {
        row.get("status").and_then(Value::as_str) == Some("doing")
    }) {
        return doing.get("id").and_then(Value::as_str).map(str::to_string);
    }
    rows.iter()
        .find(|row| {
            row.get("status").and_then(Value::as_str) != Some("done")
                && row.get("ready").and_then(Value::as_bool) == Some(true)
        })
        .or_else(|| {
            rows.iter()
                .find(|row| row.get("status").and_then(Value::as_str) != Some("done"))
        })
        .and_then(|row| row.get("id").and_then(Value::as_str).map(str::to_string))
}

fn derive(
    workbench: &Workbench,
    host: &dyn FlowHost,
    project: &Project,
) -> Result<Derived, String> {
    let store = load_store(project)?;
    let rows = rows(&store);
    let snapshot = tracker::snapshot(workbench, project).unwrap_or_else(|_| json!({"efforts": []}));
    let mut by_id = BTreeMap::new();
    for row in &rows {
        if let Some(id) = row.get("id").and_then(Value::as_str) {
            by_id.insert(id.to_string(), row.clone());
        }
    }
    // 最新 delivery run 是流程状态与完成度的唯一事实源。
    let latest_runs = latest_runs_for_project(host, &project.id).unwrap_or_default();
    let recoveries = active_recoveries(workbench, &latest_runs);
    let completed: BTreeSet<String> = by_id
        .keys()
        .filter(|id| {
            latest_runs
                .get(*id)
                .and_then(|run| run.get("status"))
                .and_then(Value::as_str)
                == Some("succeeded")
        })
        .cloned()
        .collect();
    let mut statuses = BTreeMap::new();
    let mut active = BTreeSet::new();
    let mut flow_errors = BTreeMap::new();
    let mut flow_runs = BTreeMap::new();
    for (id, row) in &by_id {
        let blocked_by: Vec<String> = row
            .get("blocked_by")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let unmet: Vec<String> = blocked_by
            .iter()
            .filter(|blocker| !completed.contains(*blocker))
            .cloned()
            .collect();
        let is_blocked = !unmet.is_empty();
        let run = latest_runs.get(id);
        let run_status = run
            .and_then(|run| run.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let recovery = recoveries.get(id);
        let running = matches!(run_status, "queued" | "running" | "paused" | "parked");
        if running || recovery.is_some() {
            active.insert(id.clone());
        }
        let status = if completed.contains(id) {
            "completed".to_string()
        } else if recovery.is_some() {
            "running".to_string()
        } else if running {
            if run_status == "parked" {
                "waiting".to_string()
            } else {
                run_status.to_string()
            }
        } else if is_blocked {
            "blocked".to_string()
        } else if matches!(run_status, "failed" | "cancelled") {
            "stopped_failed".to_string()
        } else {
            "pending".to_string()
        };
        statuses.insert(id.clone(), (status, is_blocked, unmet));
        let Some(run) = run else {
            continue;
        };
        if recovery.is_none() && matches!(run_status, "failed" | "cancelled") {
            let message = if run_status == "failed" {
                run_error_message(run)
            } else {
                run_cancel_message(run)
            };
            flow_errors.insert(
                id.clone(),
                json!({
                    "run_id": run.get("run_id").or_else(|| run.get("id")).cloned().unwrap_or(Value::Null),
                    "message": message,
                    "status": run_status,
                    "started_at": run.get("started_at").cloned().unwrap_or(Value::Null),
                    "finished_at": run.get("finished_at").cloned().unwrap_or(Value::Null),
                }),
            );
        }
        if let Some(effort) = row
            .get("effort")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            let view = if let Some(overlay) = recovery {
                flow_run_recovery_view(run, overlay)
            } else {
                let mut view = flow_run_view(run);
                view["retry_node"] =
                    json!(retry_target_node(&snapshot, effort, run));
                view
            };
            flow_runs.insert(id.clone(), view);
        }
    }
    Ok(Derived {
        rows: by_id,
        snapshot,
        statuses,
        active,
        flow_errors,
        flow_runs,
        recoveries,
    })
}

fn requirement_view(derived: &Derived, project: &Project, row: &Value) -> Value {
    let id = row.get("id").and_then(Value::as_str).unwrap_or("");
    let (status, blocked, unmet) = derived
        .statuses
        .get(id)
        .cloned()
        .unwrap_or_else(|| ("pending".to_string(), false, Vec::new()));
    let effort = row.get("effort").and_then(Value::as_str).map(str::to_string);
    let mut related = effort
        .as_deref()
        .map(|slug| related_tickets(&derived.snapshot, slug))
        .unwrap_or_default();
    if let (Some(slug), Some(overlay)) = (effort.as_deref(), derived.recoveries.get(id)) {
        if overlay.stage == "dev" {
            if let Some(active_id) = active_dev_ticket_id(&derived.snapshot, slug) {
                if let Some(ticket) = related.iter_mut().find(|ticket| {
                    ticket.get("id").and_then(Value::as_str) == Some(active_id.as_str())
                }) {
                    ticket["status"] = json!("doing");
                    ticket["open"] = json!(true);
                }
            }
        }
    }
    json!({
        "id": id,
        "title": row.get("title").cloned().unwrap_or(Value::Null),
        "body": row.get("body").cloned().unwrap_or(Value::Null),
        "blocked_by": row.get("blocked_by").cloned().unwrap_or(json!([])),
        "blocked": blocked,
        "blocked_by_unmet": unmet,
        "status": status,
        "effort": effort,
        "effort_default": effort_slug(project, id),
        "attachments": row.get("attachments").cloned().unwrap_or(json!([])),
        "created_at_ms": row.get("created_at_ms").cloned().unwrap_or(Value::Null),
        "updated_at_ms": row.get("updated_at_ms").cloned().unwrap_or(Value::Null),
        "related_tickets": related,
        "flow_active": derived.active.contains(id),
        "flow_run": derived.flow_runs.get(id).cloned().unwrap_or(Value::Null),
        "flow_error": derived.flow_errors.get(id).cloned().unwrap_or(Value::Null),
        "revision": current_revision(&project.workspace),
    })
}

fn list_views(workbench: &Workbench, host: &dyn FlowHost, project: &Project) -> Result<Vec<Value>, String> {
    let derived = derive(workbench, host, project)?;
    Ok(derived
        .rows
        .values()
        .map(|row| requirement_view(&derived, project, row))
        .collect())
}

fn view_for(
    workbench: &Workbench,
    host: &dyn FlowHost,
    project: &Project,
    id: &str,
) -> Result<Value, String> {
    let derived = derive(workbench, host, project)?;
    let row = derived
        .rows
        .get(id)
        .ok_or_else(|| format!("需求不存在：{id}"))?;
    Ok(requirement_view(&derived, project, row))
}

fn active_status(status: &str) -> bool {
    matches!(status, "queued" | "running" | "waiting" | "paused")
}

/// 启动全链路前的门槛：前置需求未完成或需求已完成时不能再起新 run。
pub(super) fn ensure_startable(
    workbench: &Workbench,
    host: &dyn FlowHost,
    project: &Project,
    id: &str,
) -> Result<(), String> {
    let derived = derive(workbench, host, project)?;
    let Some((status, _, unmet)) = derived.statuses.get(id) else {
        return Err(format!("需求不存在：{id}"));
    };
    if !unmet.is_empty() {
        return Err(format!("需求 {id} 被其他需求阻塞：{}", unmet.join("、")));
    }
    if status == "completed" {
        return Err(format!("需求 {id} 已完成，不能重新启动全链路流程"));
    }
    Ok(())
}

pub fn list(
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
    let rows = list_views(workbench, host, &project)?;
    Ok(json!({
        "project_id": project.id,
        "requirements": rows,
        "total": rows.len(),
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}

pub fn get(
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
    let id = require_string(object, "requirement_id")?;
    let requirement = view_for(workbench, host, &project, id)?;
    Ok(json!({
        "project_id": project.id,
        "requirement": requirement,
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}

pub fn create(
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
    let body = require_string(object, "body")?.trim().to_string();
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| title_from_body(&body));
    let blocked_by = string_list(object.get("blocked_by"), "blocked_by")?;
    let mut store = load_store(&project)?;
    let existing = rows(&store);
    validate_dependencies(&existing, None, &blocked_by)?;
    let next_id = store.get("next_id").and_then(Value::as_u64).unwrap_or(1);
    let id = format!("req-{next_id:04}");
    let now = now_ms();
    let record = json!({
        "id": id,
        "title": title,
        "body": body,
        "blocked_by": blocked_by,
        "effort": Value::Null,
        "attachments": [],
        "created_at_ms": now,
        "updated_at_ms": now,
    });
    if let Some(array) = store.get_mut("requirements").and_then(Value::as_array_mut) {
        array.push(record);
    }
    store["next_id"] = json!(next_id + 1);
    save_store(&project, &store, &format!("chore: create requirement {id}"))?;
    let requirement = view_for(workbench, host, &project, &id)?;
    let mut response = json!({
        "project_id": project.id,
        "requirement": requirement,
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    });
    if object.get("start_flow").and_then(Value::as_bool) == Some(true) {
        match super::delivery::start(
            workbench,
            host,
            &json!({
                "project_id": project.id,
                "requirement_id": id,
            }),
        ) {
            Ok(delivery) => {
                if let Some(view) = delivery.get("requirement") {
                    response["requirement"] = view.clone();
                }
                response["delivery"] = delivery;
            }
            Err(error) => response["flow_start_error"] = json!(error),
        }
    }
    Ok(response)
}

pub fn update(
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
    let id = require_string(object, "requirement_id")?.to_string();
    let mut store = load_store(&project)?;
    let existing_rows = rows(&store);
    if find_row(&existing_rows, &id).is_none() {
        return Err(format!("需求不存在：{id}"));
    }
    let blocked_by = if object.contains_key("blocked_by") {
        let next = string_list(object.get("blocked_by"), "blocked_by")?;
        validate_dependencies(&existing_rows, Some(&id), &next)?;
        Some(next)
    } else {
        None
    };
    if let Some(body) = object.get("body").and_then(Value::as_str) {
        if body.trim().is_empty() {
            return Err("需求正文不能为空".to_string());
        }
    }
    let array = store
        .get_mut("requirements")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "需求存储损坏".to_string())?;
    let row = array
        .iter_mut()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .ok_or_else(|| format!("需求不存在：{id}"))?;
    if let Some(body) = object.get("body").and_then(Value::as_str) {
        row["body"] = json!(body.trim());
    }
    if let Some(title) = object.get("title").and_then(Value::as_str) {
        let title = title.trim();
        if !title.is_empty() {
            row["title"] = json!(title);
        }
    }
    if let Some(blocked_by) = blocked_by {
        row["blocked_by"] = json!(blocked_by);
    }
    row["updated_at_ms"] = json!(now_ms());
    save_store(&project, &store, &format!("chore: update requirement {id}"))?;
    let requirement = view_for(workbench, host, &project, &id)?;
    Ok(json!({
        "project_id": project.id,
        "requirement": requirement,
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}

pub fn delete(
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
    let id = require_string(object, "requirement_id")?.to_string();
    let close_tickets = object
        .get("close_tickets")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut store = load_store(&project)?;
    let existing_rows = rows(&store);
    let Some(row) = find_row(&existing_rows, &id) else {
        return Err(format!("需求不存在：{id}"));
    };
    let view = view_for(workbench, host, &project, &id)?;
    let status = view.get("status").and_then(Value::as_str).unwrap_or("");
    if active_status(status) {
        return Err(format!("需求 {id} 正在流程中（{status}），不能删除"));
    }
    let dependents: Vec<String> = existing_rows
        .iter()
        .filter(|other| {
            other
                .get("blocked_by")
                .and_then(Value::as_array)
                .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(id.as_str())))
        })
        .filter_map(|other| other.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    if !dependents.is_empty() {
        return Err(format!(
            "需求 {id} 被其他需求阻塞引用，先清除依赖：{}",
            dependents.join("、")
        ));
    }
    let mut closed_tickets: Vec<Value> = Vec::new();
    if let Some(effort_slug) = row.get("effort").and_then(Value::as_str).map(str::to_string) {
        let snapshot = tracker::snapshot(workbench, &project).unwrap_or_else(|_| json!({"efforts": []}));
        if let Some(effort) = effort_of(&snapshot, &effort_slug) {
            let open: Vec<String> = effort
                .get("issues")
                .and_then(Value::as_array)
                .map(|issues| {
                    issues
                        .iter()
                        .filter(|issue| !issue_is_wayfinder(issue))
                        .filter(|issue| issue.get("isOpen").and_then(Value::as_bool).unwrap_or(true))
                        .map(issue_key)
                        .filter(|key| !key.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if !open.is_empty() {
                if !close_tickets {
                    return Err(format!(
                        "需求 {id} 还有未完成实施票，不能删除：{}",
                        open.join("、")
                    ));
                }
                for key in &open {
                    tracker::close_ticket_for_effort(
                        workbench,
                        &project,
                        &effort_slug,
                        key,
                        "需求已删除，关闭关联实施票",
                    )?;
                    closed_tickets.push(json!({ "key": key, "closed": true }));
                }
            }
        }
    }
    if let Some(array) = store.get_mut("requirements").and_then(Value::as_array_mut) {
        array.retain(|row| row.get("id").and_then(Value::as_str) != Some(id.as_str()));
    }
    let worktree_cleanup = match row.get("effort").and_then(Value::as_str) {
        Some(effort) => {
            let key = super::worktree::worktree_key(&project.slug, effort, "serial-session")?;
            let path = project.workspace.join(".worktrees").join(&key);
            if path.exists() {
                let branch = format!("ticket/{key}");
                let base = super::worktree::current_branch(&project.workspace)?;
                Some(super::worktree::cleanup_if_safe(
                    &project.workspace,
                    &path,
                    &branch,
                    &base,
                ))
            } else {
                None
            }
        }
        None => None,
    };
    save_store(&project, &store, &format!("chore: delete requirement {id}"))?;
    Ok(json!({
        "project_id": project.id,
        "deleted": id,
        "revision": current_revision(&project.workspace),
        "worktree_cleanup": worktree_cleanup
            .map(|cleanup| super::worktree::cleanup_result_json(&cleanup))
            .unwrap_or(Value::Null),
        "closed_tickets": closed_tickets,
        "note": "仅删除工作台需求记录，不退级或删除已有 deck effort/历史工件；未合并或脏的共享 worktree 会保留并在 worktree_cleanup 中说明",
    }))
}

/// 给需求挂图片/附件：文件复制到工作区附件区，元数据留在需求记录。
pub fn attach(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let id = require_string(object, "requirement_id")?.to_string();
    let mut store = load_store(&project)?;
    if find_row(&rows(&store), &id).is_none() {
        return Err(format!("需求不存在：{id}"));
    }
    let attached = super::attachments::store_attachment(
        paths,
        &json!({
            "project_id": project.id,
            "kind": "requirement",
            "name": require_string(object, "name")?,
            "mime": object.get("mime").and_then(Value::as_str),
            "blob": object.get("blob").cloned().unwrap_or(Value::Null),
        }),
    )?;
    let attachment = attached["attachment"].clone();
    let array = store
        .get_mut("requirements")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "需求存储损坏".to_string())?;
    let row = array
        .iter_mut()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .ok_or_else(|| format!("需求不存在：{id}"))?;
    let mut rows = row
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.push(attachment.clone());
    row["attachments"] = json!(rows);
    row["updated_at_ms"] = json!(now_ms());
    save_store(&project, &store, &format!("chore: attach file to requirement {id}"))?;
    Ok(json!({
        "project_id": project.id,
        "requirement_id": id,
        "attachment": attachment,
        "attachments": rows,
        "revision": current_revision(&project.workspace),
    }))
}

/// 删除需求附件：只移除需求记录里的引用；文件仍被其他需求/工件引用时保留。
pub fn remove_attachment(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let id = require_string(object, "requirement_id")?.to_string();
    let mut store = load_store(&project)?;
    let array = store
        .get_mut("requirements")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "需求存储损坏".to_string())?;
    let row = array
        .iter_mut()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .ok_or_else(|| format!("需求不存在：{id}"))?;
    let attachments = row
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let index = super::attachments::attachment_index(&attachments, arguments)?;
    let mut remaining = attachments;
    let removed = remaining.remove(index);
    row["attachments"] = json!(remaining);
    row["updated_at_ms"] = json!(now_ms());
    write_store(&project, &store)?;
    if let Some(path) = removed.get("path").and_then(Value::as_str) {
        super::attachments::remove_unreferenced_file(&project, path);
    }
    commit(
        &project.workspace,
        &format!("chore: remove attachment from requirement {id}"),
    )?;
    Ok(json!({
        "project_id": project.id,
        "requirement_id": id,
        "removed": removed,
        "attachments": remaining,
        "revision": current_revision(&project.workspace),
    }))
}

/// 对需求当前活跃流程执行暂停/继续/取消；校验 run 归属与状态后再调宿主。
pub fn run_action(
    workbench: &Workbench,
    host: &dyn FlowHost,
    arguments: &Value,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if !matches!(
            key.as_str(),
            "project_id" | "requirement_id" | "action" | "reason"
        ) {
            return Err(format!("unknown argument: {key}"));
        }
    }
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let requirement_id = require_string(object, "requirement_id")?.to_string();
    let action = require_string(object, "action")?.to_string();
    if !matches!(action.as_str(), "pause" | "continue" | "cancel" | "retry") {
        return Err(format!("不支持的流程操作：{action}"));
    }
    if action != "cancel" && object.get("reason").is_some() {
        return Err("只有取消流程支持 reason".to_string());
    }
    if action == "retry" {
        let run = latest_runs_for_project(host, &project.id)?
            .get(&requirement_id)
            .cloned()
            .ok_or_else(|| format!("需求 {requirement_id} 没有可重试的流程"))?;
        let run_id = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input = run.get("input").cloned().unwrap_or(json!({}));
        if input.get("project_id").and_then(Value::as_str) != Some(project.id.as_str())
            || input.get("requirement_id").and_then(Value::as_str) != Some(requirement_id.as_str())
        {
            return Err(format!("流程 run {run_id} 不属于需求 {requirement_id}"));
        }
        let status = run.get("status").and_then(Value::as_str).unwrap_or("");
        if status != "failed" {
            return Err(format!("只有失败的流程可以重试（当前 {status}）"));
        }
        let failed = failed_top_level_node(&run)
            .ok_or_else(|| format!("流程 {run_id} 没有可重试的失败节点"))?;
        let node = if failed == "dev_check" {
            let effort = scope_effort(&project, object)?;
            let snapshot = tracker::snapshot(workbench, &project)?;
            retry_target_node(&snapshot, &effort, &run).unwrap_or(failed)
        } else {
            failed
        };
        host.retry_run(json!({ "id": run_id, "node": node }))?;
        return Ok(json!({
            "accepted": true,
            "run_id": run_id,
            "action": "retry",
            "node": node,
        }));
    }
    let Some(run_id) = super::active_run_for(host, &project.id, &requirement_id)? else {
        return Err(format!("需求 {requirement_id} 当前没有运行中的流程"));
    };
    let run = host.get_run(json!({ "id": run_id }))?;
    let input = run.get("input").cloned().unwrap_or(json!({}));
    if input.get("project_id").and_then(Value::as_str) != Some(project.id.as_str())
        || input.get("requirement_id").and_then(Value::as_str) != Some(requirement_id.as_str())
    {
        return Err(format!("流程 run {run_id} 不属于需求 {requirement_id}"));
    }
    let status = run.get("status").and_then(Value::as_str).unwrap_or("");
    let pause_reason = run.get("pause_reason").and_then(Value::as_str);
    match action.as_str() {
        "pause" if status != "running" => {
            return Err(format!("只有运行中的流程可以暂停（当前 {status}）"));
        }
        "continue" if status != "paused" => {
            return Err(format!("只有暂停中的流程可以继续（当前 {status}）"));
        }
        "continue" if !matches!(pause_reason, Some("manual" | "journal_limit")) => {
            return Err(format!(
                "只有手动暂停或日志达到上限的流程可以继续（当前暂停原因 {}）",
                pause_reason.unwrap_or("unknown")
            ));
        }
        "cancel" if !matches!(status, "queued" | "running" | "paused" | "parked") => {
            return Err(format!("流程已结束，不能取消（当前 {status}）"));
        }
        _ => {}
    }
    match action.as_str() {
        "pause" => {
            host.pause_run(json!({ "id": run_id }))?;
        }
        "continue" => {
            host.continue_run(json!({ "id": run_id }))?;
        }
        "cancel" => {
            let reason = object
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("用户在工作台取消");
            host.cancel_run(json!({ "id": run_id, "reason": reason }))?;
        }
        _ => unreachable!(),
    }
    Ok(json!({
        "accepted": true,
        "run_id": run_id,
        "action": action,
    }))
}

/// 需求详情的 deck 地图详情：打开该需求 effort 的 map/spec/issues 只读视图。
pub fn deck_detail(
    workbench: &Workbench,
    arguments: &Value,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let id = require_string(object, "requirement_id")?;
    let rows = load_rows(&project)?;
    let row = find_row(&rows, id).ok_or_else(|| format!("需求不存在：{id}"))?;
    let Some(effort) = row
        .get("effort")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(json!({
            "available": false,
            "reason": "not_implemented",
            "requirement_id": id,
            "message": "尚未实施，暂无 deck 地图",
        }));
    };
    let snapshot = tracker::snapshot(workbench, &project)?;
    if effort_of(&snapshot, effort).is_none() {
        return Ok(json!({
            "available": false,
            "reason": "no_effort",
            "requirement_id": id,
            "effort": effort,
            "message": "deck tracker 里还没有该需求的 effort",
        }));
    }
    Ok(json!({
        "available": true,
        "requirement_id": id,
        "effort": effort,
        "map": tracker::map_doc_for(&snapshot, effort),
        "spec": tracker::spec_doc_for(&snapshot, effort),
        "issues": tracker::ticket_rows_for_slug(&snapshot, effort),
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}

/// G1 之后的路由：有页面项目进入原型；无页面（headless）/自带 UI 项目直接进入规格复核。
pub fn route(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    Ok(json!({
        "project_id": project.id,
        "headless": project.headless,
        "self_hosted_ui": project.self_hosted_ui,
        "next": if project.skips_prototype() { "spec" } else { "prototype" },
    }))
}

/// 供实施/flow 阶段内部使用：设置需求的 deck effort 并保持完成状态派生。
pub(super) fn assign_effort(
    paths: &Paths,
    project: &Project,
    requirement_id: &str,
) -> Result<String, String> {
    let mut store = load_store(project)?;
    let slug = effort_slug(project, requirement_id);
    let array = store
        .get_mut("requirements")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "需求存储损坏".to_string())?;
    let row = array
        .iter_mut()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(requirement_id))
        .ok_or_else(|| format!("需求不存在：{requirement_id}"))?;
    if let Some(existing) = row.get("effort").and_then(Value::as_str) {
        if !existing.trim().is_empty() {
            return Ok(existing.to_string());
        }
    }
    row["effort"] = json!(slug);
    row["updated_at_ms"] = json!(now_ms());
    let paths = paths;
    let bytes = serde_json::to_vec_pretty(&store).map_err(|error| error.to_string())?;
    atomic_write(&store_path(project), &bytes)?;
    let _ = paths;
    commit(
        &project.workspace,
        &format!("chore: assign effort to requirement {requirement_id}"),
    )?;
    Ok(slug)
}

pub(super) fn load_rows(project: &Project) -> Result<Vec<Value>, String> {
    Ok(rows(&load_store(project)?))
}

pub(super) fn effort_id(project: &Project, id: &str) -> String {
    effort_slug(project, id)
}

pub(super) fn scope_effort(project: &Project, object: &serde_json::Map<String, Value>) -> Result<String, String> {
    if let Some(effort) = object
        .get("effort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Ok(effort.to_string());
    }
    let Some(requirement_id) = object
        .get("requirement_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(project.slug.clone());
    };
    let rows = load_rows(project)?;
    let row = find_row(&rows, requirement_id)
        .ok_or_else(|| format!("需求不存在：{requirement_id}"))?;
    Ok(row
        .get("effort")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| effort_slug(project, requirement_id)))
}
