//! 项目级需求记录（多需求工作台）：原始输入、阻塞依赖与派生状态。
//!
//! 事实源放在 `<workspace>/.workbench/requirements.json`；deck 仍是每个需求
//! effort 的 map/spec/ticket 事实源。需求状态不落盘，由 flow/effort/deck spec
//! 派生；需求完成的唯一判据是该需求 deck spec 容器关闭。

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

fn closed_status(status: Option<&str>) -> bool {
    let Some(status) = status else {
        return false;
    };
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "done"
            | "closed"
            | "resolved"
            | "cancelled"
            | "canceled"
            | "wontfix"
            | "completed"
            | "fixed"
            | "archived"
            | "已关闭"
            | "已完成"
            | "已解决"
            | "完成"
            | "关闭"
    )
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

fn ensure_effort_document(
    workbench: &Workbench,
    project: &Project,
    effort: &str,
    title: &str,
    kind: &str,
    body: Option<&str>,
) -> Result<(), String> {
    let mut arguments = json!({
        "workspace": project.workspace.to_string_lossy(),
        "effort": effort,
        "kind": kind,
        "title": title,
    });
    if let Some(body) = body {
        arguments["body"] = json!(body);
    }
    workbench.tracker.issue_create(arguments)?;
    Ok(())
}

fn spec_closed(effort: &Value) -> bool {
    effort
        .get("spec")
        .filter(|spec| spec.is_object())
        .and_then(|spec| spec.get("status"))
        .and_then(Value::as_str)
        .is_some_and(|status| closed_status(Some(status)))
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

fn run_node_stage(node: &str) -> Option<&'static str> {
    let node = node.trim();
    if node.starts_with("complete_") {
        return Some("completion_check");
    }
    if node.starts_with("dev_") {
        return Some("development");
    }
    if node.starts_with("spec_") {
        return Some("spec_review");
    }
    if node.starts_with("proto_") || node.starts_with("complete_") {
        return Some("prototype");
    }
    if node == "gate2" {
        return Some("g2");
    }
    if node == "gate1" {
        return Some("g1");
    }
    if node.starts_with("req_") || node == "start" {
        return Some("requirement_breaking");
    }
    None
}

fn node_ids_in(value: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    for key in ["node", "node_id", "paused_node", "current_node"] {
        if let Some(node) = value.get(key).and_then(Value::as_str) {
            ids.push(node.to_string());
        }
    }
    if let Some(node) = value
        .get("paused")
        .and_then(|paused| paused.get("node"))
        .and_then(Value::as_str)
    {
        ids.push(node.to_string());
    }
    if let Some(nodes) = value.get("nodes") {
        match nodes {
            Value::Array(rows) => {
                for row in rows {
                    let Some(id) = row
                        .get("id")
                        .or_else(|| row.get("node"))
                        .and_then(Value::as_str)
                    else {
                        continue;
                    };
                    let status = row.get("status").and_then(Value::as_str).unwrap_or("");
                    if !matches!(status, "succeeded" | "skipped" | "done") {
                        ids.push(id.to_string());
                    }
                }
            }
            Value::Object(map) => {
                for (id, row) in map {
                    let status = row
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !matches!(status, "succeeded" | "skipped" | "done") {
                        ids.push(id.clone());
                    }
                }
            }
            _ => {}
        }
    }
    ids
}

fn stage_priority(stage: &str) -> u8 {
    match stage {
        "completion_check" => 7,
        "development" => 6,
        "spec_review" => 5,
        "g2" => 4,
        "prototype" => 3,
        "g1" => 2,
        "requirement_breaking" => 1,
        _ => 0,
    }
}

fn active_stage_for(
    host: &dyn FlowHost,
    project_id: &str,
    requirement_id: &str,
) -> Option<&'static str> {
    let listed = host.list_runs(json!({ "flow": "webxui.workbench.pipeline", "limit": 1000 })).ok()?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let mut stages: Vec<&'static str> = Vec::new();
    for run in runs {
        let status = run.get("status").and_then(Value::as_str).unwrap_or("");
        if !matches!(status, "queued" | "running" | "paused") {
            continue;
        }
        let Some(run_id) = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let full = host.get_run(json!({ "id": run_id })).ok()?;
        let input = full.get("input").cloned().unwrap_or(Value::Null);
        if input.get("project_id").and_then(Value::as_str) != Some(project_id) {
            continue;
        }
        if input.get("requirement_id").and_then(Value::as_str) != Some(requirement_id) {
            continue;
        }
        let mut found: Option<&'static str> = None;
        for node in node_ids_in(&full) {
            if let Some(stage) = run_node_stage(&node) {
                if found.is_none_or(|current| stage_priority(stage) > stage_priority(current)) {
                    found = Some(stage);
                }
            }
        }
        if found.is_none() {
            if let Some(start) = input.get("start_stage").and_then(Value::as_str) {
                found = match start {
                    "requirement" => Some("requirement_breaking"),
                    "prototype" => Some("prototype"),
                    "spec" => Some("spec_review"),
                    "development" => Some("development"),
                    _ => None,
                };
            }
        }
        stages.extend(found);
    }
    stages.into_iter().max_by_key(|stage| stage_priority(stage))
}

struct Derived {
    rows: BTreeMap<String, Value>,
    snapshot: Value,
    statuses: BTreeMap<String, (String, bool, Vec<String>)>,
    active: BTreeSet<String>,
    flow_errors: BTreeMap<String, Value>,
    flow_runs: BTreeMap<String, Value>,
    pending_failures: BTreeMap<String, Value>,
}

struct FlowStepDef {
    id: &'static str,
    label: &'static str,
    nodes: &'static [&'static str],
}

const FLOW_STEPS: [FlowStepDef; 7] = [
    FlowStepDef {
        id: "requirement",
        label: "需求拆解",
        nodes: &[
            "req_mode",
            "req_open",
            "req_prompt_init",
            "req_chat_init",
            "req_prompt_add",
            "req_chat_add",
            "req_watch",
            "req_wait",
            "req_check",
        ],
    },
    FlowStepDef {
        id: "g1",
        label: "G1 确认",
        nodes: &["gate1", "requirement_route"],
    },
    FlowStepDef {
        id: "prototype",
        label: "原型生成",
        nodes: &[
            "proto_open",
            "proto_prompt",
            "proto_chat",
            "proto_watch",
            "proto_gen_wait",
            "proto_check",
            "proto_edit_wait",
        ],
    },
    FlowStepDef {
        id: "spec",
        label: "规格复核",
        nodes: &[
            "spec_open",
            "spec_prompt",
            "spec_chat",
            "spec_watch",
            "spec_done_wait",
            "spec_check",
        ],
    },
    FlowStepDef {
        id: "development",
        label: "开发执行",
        nodes: &["dev_run", "dev_wait", "dev_check"],
    },
    FlowStepDef {
        id: "g3",
        label: "G3 规则门",
        nodes: &["gate3_rule"],
    },
    FlowStepDef {
        id: "g4",
        label: "G4 发布确认",
        nodes: &["gate4"],
    },
];

fn start_stage_index(run: &Value) -> usize {
    let stage = run
        .get("input")
        .and_then(|input| input.get("start_stage"))
        .and_then(Value::as_str)
        .unwrap_or("requirement");
    match stage {
        "prototype" => 2,
        "spec" => 3,
        "development" => 4,
        _ => 0,
    }
}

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
pub(super) fn flow_run_view(run: &Value, requirement_status: &str) -> Value {
    let status = run
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let pause_reason = run.get("pause_reason").and_then(Value::as_str);
    let pause_node = run.get("pause_node").and_then(Value::as_str);
    let nodes = run.get("nodes").and_then(Value::as_object);
    let start_index = start_stage_index(run);
    let mut steps: Vec<(&'static str, &'static str, &'static str)> = FLOW_STEPS
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let state = if index < start_index {
                "done"
            } else {
                let mut node_states = Vec::new();
                for node in step.nodes {
                    if let Some(state) = node_state(nodes, node) {
                        node_states.push(state);
                    }
                }
                let has = |target: &str| node_states.iter().any(|state| *state == target);
                let paused_here = status == "paused"
                    && pause_node.is_some_and(|node| step.nodes.contains(&node));
                if has("failed") {
                    "failed"
                } else if has("cancelled") {
                    "cancelled"
                } else if paused_here {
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
                } else if node_states.is_empty() && requirement_status == "completed" {
                    "done"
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
    if current.is_none() && status == "paused" {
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
        Some(detail) if detail == super::stop::AGENT_INTERRUPTED_REASON => detail.to_string(),
        Some(detail) => format!("流程已取消：{detail}"),
        None => "流程已取消".to_string(),
    }
}

/// 从该 run 关联的执行记录取 `stop_source`；多条记录时优先 agent，其次记录里
/// 首个 flow 来源；没有记录时按取消原因判断再退回 flow。
fn execution_stop_source(
    executions: &[Value],
    project_id: &str,
    run_id: &str,
    detail: &str,
) -> String {
    let mut fallback = None;
    for record in executions {
        if record.get("project_id").and_then(Value::as_str) != Some(project_id) {
            continue;
        }
        let record_run = record
            .get("run_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let derived_run = super::agent::derived_watch_signal(record).map(|(id, _, _)| id);
        if record_run != Some(run_id) && derived_run.as_deref() != Some(run_id) {
            continue;
        }
        if let Some(source) = record
            .get("stop_source")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            if source == "agent" {
                return source.to_string();
            }
            if fallback.is_none() {
                fallback = Some(source.to_string());
            }
        }
    }
    if let Some(source) = fallback {
        return source;
    }
    if detail == super::stop::AGENT_INTERRUPTED_REASON {
        "agent".to_string()
    } else {
        "flow".to_string()
    }
}

fn pending_failure_map(
    workbench: &Workbench,
    project_id: &str,
) -> Result<BTreeMap<String, Value>, String> {
    let mut map = BTreeMap::new();
    for item in super::pending_failure_decisions(workbench, project_id)? {
        let Some(requirement_id) = item.requirement_id else {
            continue;
        };
        let summary = json!({
            "id": item.id,
            "ticket_id": item.ticket_id,
            "reason": item.reason,
            "updated_at_ms": item.decision.get("updated_at_ms").cloned().unwrap_or(Value::Null),
        });
        let replace = map
            .get(&requirement_id)
            .and_then(|row: &Value| row.get("updated_at_ms").and_then(Value::as_u64))
            .is_none_or(|previous| {
                summary
                    .get("updated_at_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    >= previous
            });
        if replace {
            map.insert(requirement_id, summary);
        }
    }
    Ok(map)
}

/// 每个需求最近一条 flow run（不论状态），用于把 flow 失败原因同步到需求。 
fn latest_runs_for_project(
    host: &dyn FlowHost,
    project_id: &str,
) -> Result<BTreeMap<String, Value>, String> {
    let mut latest: BTreeMap<String, (String, Value)> = BTreeMap::new();
    let listed = host.list_runs(json!({
        "flow": "webxui.workbench.pipeline",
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
    // 先算完成（只看 deck spec 是否关闭）。
    let mut completed: BTreeSet<String> = BTreeSet::new();
    for (id, row) in &by_id {
        let slug = row
            .get("effort")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| effort_slug(project, id));
        let exists = row.get("effort").and_then(Value::as_str).is_some();
        if exists {
            if let Some(effort) = effort_of(&snapshot, &slug) {
                if spec_closed(effort) {
                    completed.insert(id.clone());
                }
            }
        }
    }
    let mut statuses = BTreeMap::new();
    let mut active = BTreeSet::new();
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
        let has_effort = row.get("effort").and_then(Value::as_str).is_some();
        let stage = if is_blocked || completed.contains(id) {
            None
        } else if has_effort {
            active_stage_for(host, &project.id, id)
        } else {
            None
        };
        if stage.is_some() {
            active.insert(id.clone());
        }
        let status = if completed.contains(id) {
            "completed".to_string()
        } else if is_blocked {
            "blocked".to_string()
        } else if let Some(stage) = stage {
            stage.to_string()
        } else if !has_effort {
            "pending".to_string()
        } else {
            let slug = row.get("effort").and_then(Value::as_str).unwrap_or("");
            match effort_of(&snapshot, slug) {
                None => "requirement_breaking".to_string(),
                Some(effort) => {
                    let Some(spec) = effort.get("spec").filter(|spec| spec.is_object()) else {
                        statuses.insert(id.clone(), ("requirement_breaking".to_string(), false, unmet));
                        continue;
                    };
                    if closed_status(spec.get("status").and_then(Value::as_str)) {
                        "completed".to_string()
                    } else {
                        let issues: Vec<&Value> = effort
                            .get("issues")
                            .and_then(Value::as_array)
                            .map(|items| {
                                items
                                    .iter()
                                    .filter(|issue| !issue_is_wayfinder(issue))
                                    .collect()
                            })
                            .unwrap_or_default();
                        if issues.is_empty() {
                            "spec_review".to_string()
                        } else if issues
                            .iter()
                            .any(|issue| issue.get("isOpen").and_then(Value::as_bool).unwrap_or(true))
                        {
                            "development".to_string()
                        } else {
                            "completion_check".to_string()
                        }
                    }
                }
            }
        };
        statuses.insert(id.clone(), (status, is_blocked, unmet));
    }
    // flow 运行失败/取消时，不能只依赖前端派生状态：把最近一次 run 的停止原因挂到
    // 需求上，并把没有活跃 run 的需求标成 stopped_failed，让 UI 能显示错误并允许重试。
    let latest_runs_result = latest_runs_for_project(host, &project.id);
    let runs_available = latest_runs_result.is_ok();
    let latest_runs = latest_runs_result.unwrap_or_default();
    let executions = super::agent::list_executions(workbench.paths());
    let mut flow_errors = BTreeMap::new();
    if runs_available {
        for (id, row) in &by_id {
            if row
                .get("effort")
                .and_then(Value::as_str)
                .is_none_or(|value| value.trim().is_empty())
                || active.contains(id)
                || latest_runs.contains_key(id)
            {
                continue;
            }
            let Some((status, _, _)) = statuses.get(id) else {
                continue;
            };
            if !matches!(
                status.as_str(),
                "requirement_breaking"
                    | "g1"
                    | "prototype"
                    | "g2"
                    | "spec_review"
                    | "development"
            ) {
                continue;
            }
            if let Some((status, _, _)) = statuses.get_mut(id) {
                *status = "stopped_failed".to_string();
            }
            flow_errors.insert(
                id.clone(),
                json!({
                    "run_id": Value::Null,
                    "message": "流程数据不存在（可能已被清理），请重新启动流程",
                    "status": "missing",
                    "stop_source": "flow",
                    "started_at": Value::Null,
                    "finished_at": Value::Null,
                }),
            );
        }
    }
    for (id, row) in &by_id {
        if row
            .get("effort")
            .and_then(Value::as_str)
            .is_none_or(|value| value.trim().is_empty())
        {
            continue;
        }
        let Some(run) = latest_runs.get(id) else {
            continue;
        };
        if active.contains(id) {
            continue;
        }
        let Some(run_status) = run.get("status").and_then(Value::as_str) else {
            continue;
        };
        let run_id = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let detail = run_error_detail(run).unwrap_or("");
        let stop_source = execution_stop_source(&executions, &project.id, run_id, detail);
        let (message, status_label) = match run_status {
            "failed" => {
                let base = run_error_message(run);
                let message = if stop_source == "agent"
                    && !base.starts_with(super::stop::AGENT_INTERRUPTED_REASON)
                {
                    format!("{}：{base}", super::stop::AGENT_INTERRUPTED_REASON)
                } else {
                    base
                };
                (message, "failed")
            }
            "cancelled" => (run_cancel_message(run), "cancelled"),
            _ => continue,
        };
        if let Some((status, _, _)) = statuses.get_mut(id) {
            if status != "completed" {
                *status = "stopped_failed".to_string();
            }
        }
        flow_errors.insert(
            id.clone(),
            json!({
                "run_id": run.get("run_id").or_else(|| run.get("id")).cloned().unwrap_or(Value::Null),
                "message": message,
                "status": status_label,
                "stop_source": stop_source,
                "started_at": run.get("started_at").cloned().unwrap_or(Value::Null),
                "finished_at": run.get("finished_at").cloned().unwrap_or(Value::Null),
            }),
        );
    }
    let mut flow_runs = BTreeMap::new();
    for (id, row) in &by_id {
        let Some(run) = latest_runs.get(id) else {
            continue;
        };
        if row
            .get("effort")
            .and_then(Value::as_str)
            .is_none_or(|value| value.trim().is_empty())
        {
            continue;
        }
        let requirement_status = statuses
            .get(id)
            .map(|(status, _, _)| status.as_str())
            .unwrap_or("");
        flow_runs.insert(id.clone(), flow_run_view(run, requirement_status));
    }
    let pending_failures = pending_failure_map(workbench, &project.id)?;
    Ok(Derived {
        rows: by_id,
        snapshot,
        statuses,
        active,
        flow_errors,
        flow_runs,
        pending_failures,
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
    let related = effort
        .as_deref()
        .map(|slug| related_tickets(&derived.snapshot, slug))
        .unwrap_or_default();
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
        "pending_failure_decision": derived.pending_failures.get(id).cloned().unwrap_or(Value::Null),
        "prototype_confirmed": project.skips_prototype()
            || super::prototype::has_confirmation_for(project, id),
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
    matches!(
        status,
        "requirement_breaking"
            | "g1"
            | "prototype"
            | "g2"
            | "spec_review"
            | "development"
            | "completion_check"
    )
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
                "reason": "requirement_create",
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
    let worktree_cleanup: Vec<Value> = super::agent::list_executions(paths)
        .into_iter()
        .filter(|record| {
            record.get("project_id").and_then(Value::as_str) == Some(project.id.as_str())
                && record.get("requirement_id").and_then(Value::as_str) == Some(id.as_str())
        })
        .filter_map(|record| {
            let session = record.get("session_id").and_then(Value::as_str)?;
            let cleanup = super::dev::cleanup_worktree_for_session(workbench, session);
            (!cleanup.is_null()).then_some(cleanup)
        })
        .collect();
    save_store(&project, &store, &format!("chore: delete requirement {id}"))?;
    let preserve_sessions = BTreeSet::new();
    let cleanup = super::agent::cleanup_requirement_sessions(
        workbench,
        &project.id,
        &id,
        true,
        true,
        &preserve_sessions,
    )?;
    Ok(json!({
        "project_id": project.id,
        "deleted": id,
        "revision": current_revision(&project.workspace),
        "cleanup": cleanup,
        "worktree_cleanup": worktree_cleanup,
        "closed_tickets": closed_tickets,
        "note": "仅删除工作台需求记录，不退级或删除已有 deck effort/历史工件；关联的空 agent 会话直接删除，非空会话归档，执行记录清理",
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
    let attached = super::artifacts::artifact_attach(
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
    if !matches!(action.as_str(), "pause" | "continue" | "cancel") {
        return Err(format!("不支持的流程操作：{action}"));
    }
    if action != "cancel" && object.get("reason").is_some() {
        return Err("只有取消流程支持 reason".to_string());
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
        "cancel" if !matches!(status, "queued" | "running" | "paused") => {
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

/// 点击“实施”：创建该需求专属 deck effort（空 map/spec）并启动需求级 flow。
pub fn implement(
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
    // 先确保宿主 flow 与随包定义一致；失败时立即报错，不创建空 agent 会话。
    if let Some(dir) = workbench.flows_dir() {
        super::flows::sync_directory_with_limit(host, &dir, workbench.max_model_steps())
            .map_err(|error| format!("工作台 flow 同步失败，未启动流程：{error}"))?;
    }
    let store = load_store(&project)?;
    let row = find_row(&rows(&store), &id)
        .cloned()
        .ok_or_else(|| format!("需求不存在：{id}"))?;
    let existing_effort = row
        .get("effort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let derived = derive(workbench, host, &project)?;
    let (status, _, unmet) = derived
        .statuses
        .get(&id)
        .cloned()
        .unwrap_or_else(|| ("pending".to_string(), false, Vec::new()));
    if !unmet.is_empty() {
        return Err(format!("需求 {id} 被其他需求阻塞：{}", unmet.join("、")));
    }
    if status == "completed" {
        return Err(format!("需求 {id} 已完成，不能重新实施"));
    }
    if let Some(pending) = derived.pending_failures.get(&id) {
        let decision_id = pending
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let ticket = pending
            .get("ticket_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(|value| format!("，票据 #{value}"))
            .unwrap_or_default();
        return Err(format!(
            "需求 {id} 有失败票据待处理（Decision {decision_id}{ticket}），请先在待办中处理恢复方式"
        ));
    }
    if active_stage_for(host, &project.id, &id).is_some() {
        return Err(format!("需求 {id} 已有活跃流程（{status}）"));
    }
    for (other_id, (other_status, _, _)) in &derived.statuses {
        if other_id != &id && matches!(other_status.as_str(), "prototype" | "g2") {
            return Err(format!(
                "项目已有需求 {other_id} 处于原型/G2 阶段；同一项目同时只允许一条需求做原型"
            ));
        }
    }
    let effort = existing_effort.clone().unwrap_or_else(|| effort_slug(&project, &id));
    let title = row
        .get("title")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("需求");
    let body = row.get("body").and_then(Value::as_str).unwrap_or("");
    if existing_effort.is_none() {
        for kind in ["map", "spec"] {
            let spec_body = (kind == "spec" && project.fast_mode).then_some(body);
            ensure_effort_document(workbench, &project, &effort, title, kind, spec_body)?;
        }
        assign_effort(paths, &project, &id)?;
    } else if project.fast_mode {
        // 极速模式的重启可能来自旧失败 run 只写入了 effort 记录而未落全文档。
        // 在开发前补齐 map/spec；已有 spec 不覆盖，避免改写用户规格。
        let snapshot = tracker::snapshot(workbench, &project)?;
        let effort_row = effort_of(&snapshot, &effort);
        let map_present = effort_row
            .and_then(|row| row.get("map"))
            .is_some_and(|value| !value.is_null() && value != &Value::Bool(false));
        let spec_present = effort_row.is_some_and(spec_doc_for_snapshot);
        for (kind, present) in [("map", map_present), ("spec", spec_present)] {
            if present {
                continue;
            }
            let spec_body = (kind == "spec").then_some(body);
            ensure_effort_document(workbench, &project, &effort, title, kind, spec_body)?;
        }
    }
    let mut fast_mode_ticket_created = false;
    if project.fast_mode {
        let tickets = tracker::ticket_rows_for_effort(workbench, &project, &effort)?;
        if tickets.is_empty() {
            super::dev::work_item_create(
                workbench,
                &json!({
                    "project_id": project.id,
                    "kind": "ticket",
                    "title": title,
                    "body": body,
                    "requirement_id": id.clone(),
                }),
            )?;
            fast_mode_ticket_created = true;
        }
    }
    // 失败重试不能只看 deck 里有没有 spec：旧失败 run 可能已经建空 spec。
    // 需要 Svelte 原型的项目只有在真实的 G2 确认快照存在时才允许从 spec/开发续跑；
    // 否则从需求阶段重来，确保 G1、原型、G2 不会被跳过。
    let g2_confirmed =
        project.skips_prototype() || super::prototype::has_confirmation_for(&project, &id);
    let start_stage = if project.fast_mode {
        "development"
    } else if existing_effort.is_none() || !g2_confirmed {
        "requirement"
    } else if matches!(status.as_str(), "prototype" | "g2") {
        "prototype"
    } else if matches!(status.as_str(), "requirement_breaking" | "g1") {
        "requirement"
    } else {
        let snapshot = tracker::snapshot(workbench, &project)?;
        match effort_of(&snapshot, &effort) {
            Some(effort_row) if spec_doc_for_snapshot(effort_row) => {
                if effort_row
                    .get("issues")
                    .and_then(Value::as_array)
                    .is_some_and(|issues| issues.is_empty())
                {
                    "spec"
                } else {
                    "development"
                }
            }
            _ => "requirement",
        }
    };
    let requeued_stalled_tickets = if start_stage == "development" {
        super::dev::requeue_stalled_tickets_for_restart(
            workbench,
            &project,
            &effort,
            &id,
        )?
    } else {
        Vec::new()
    };
    // 重新实施时清掉上一次失败留下的空会话，避免需求会话列表堆积空壳；
    // 仅保留刚写入 recovery_prompt 的恢复目标会话，其它空会话照常清理。
    let preserve_sessions: BTreeSet<String> = super::agent::list_executions(paths)
        .into_iter()
        .filter(|record| {
            record.get("project_id").and_then(Value::as_str) == Some(project.id.as_str())
                && record.get("requirement_id").and_then(Value::as_str) == Some(id.as_str())
                && record
                    .get("recovery_prompt")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.trim().is_empty())
        })
        .filter_map(|record| {
            record
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect();
    let _ = super::agent::cleanup_requirement_sessions(
        workbench,
        &project.id,
        &id,
        false,
        false,
        &preserve_sessions,
    );
    let started = host.start_run(json!({
        "flow": "webxui.workbench.pipeline",
        "input": {
            "project_id": project.id,
            "requirement_id": id,
            "effort": effort,
            "start_stage": start_stage,
            "reason": if existing_effort.is_some() { "requirement_retry" } else { "requirement_implement" },
            "skip_review": project.skip_review,
        },
    }))?;
    let requirement = view_for(workbench, host, &project, &id)?;
    Ok(json!({
        "project_id": project.id,
        "requirement": requirement,
        "effort": effort,
        "run": started,
        "started": true,
        "retry": existing_effort.is_some(),
        "start_stage": start_stage,
        "fast_mode": project.fast_mode,
        "ticket_created": fast_mode_ticket_created,
        "requeued_stalled_tickets": requeued_stalled_tickets,
    }))
}

fn spec_doc_for_snapshot(effort_row: &Value) -> bool {
    let exists = effort_row
        .get("spec")
        .is_some_and(|value| !value.is_null() && value != &Value::Bool(false));
    exists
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

/// 完成核对节点：spec 已关闭 → done；spec 未关闭但有未完成修复票 → 继续开发；
/// 都没有 → 需人工（报错让 flow 停在核对节点）。
pub fn completion_check(
    workbench: &Workbench,
    arguments: &Value,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let effort = scope_effort(&project, object)?;
    let snapshot = tracker::snapshot(workbench, &project)?;
    let Some(effort_row) = effort_of(&snapshot, &effort) else {
        return Err(format!("deck tracker 里找不到需求 effort：{effort}"));
    };
    if spec_closed(effort_row) {
        return Ok(json!({
            "action": "done",
            "spec_closed": true,
            "open_tickets": 0,
            "effort": effort,
            "revision": current_revision(&project.workspace),
        }));
    }
    let open: Vec<Value> = effort_row
        .get("issues")
        .and_then(Value::as_array)
        .map(|issues| {
            issues
                .iter()
                .filter(|issue| !issue_is_wayfinder(issue))
                .filter(|issue| issue.get("isOpen").and_then(Value::as_bool).unwrap_or(true))
                .map(|issue| {
                    json!({
                        "id": issue_key(issue),
                        "title": issue.get("title").cloned().unwrap_or(Value::Null),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if !open.is_empty() {
        return Ok(json!({
            "action": "continue_dev",
            "spec_closed": false,
            "open_tickets": open.len(),
            "tickets": open,
            "effort": effort,
            "revision": current_revision(&project.workspace),
        }));
    }
    Err("完成核对未通过：spec 未关闭且没有新的修复票，需人工处理".to_string())
}

fn close_spec_skipping_check(
    workbench: &Workbench,
    project: &Project,
    effort: &str,
) -> Result<Value, String> {
    let snapshot = tracker::snapshot(workbench, project)?;
    let Some(effort_row) = effort_of(&snapshot, effort) else {
        return Err(format!("deck tracker 里找不到需求 effort：{effort}"));
    };
    if spec_closed(effort_row) {
        return Ok(json!({ "closed": false, "already_closed": true, "skipped": true }));
    }
    let open: Vec<Value> = effort_row
        .get("issues")
        .and_then(Value::as_array)
        .map(|issues| {
            issues
                .iter()
                .filter(|issue| !issue_is_wayfinder(issue))
                .filter(|issue| issue.get("isOpen").and_then(Value::as_bool).unwrap_or(true))
                .map(|issue| {
                    json!({
                        "id": issue_key(issue),
                        "title": issue.get("title").cloned().unwrap_or(Value::Null),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if !open.is_empty() {
        return Err(format!(
            "需求还有 {} 张未完成票据，不能跳过完成核对自动关闭 spec",
            open.len()
        ));
    }
    workbench.tracker.issue_patch(json!({
        "workspace": project.workspace.to_string_lossy(),
        "effort": effort,
        "key": format!("{effort}/spec"),
        "comment": "项目已勾选“跳过完成核对与 code review”，流程直接关闭 spec。",
        "close": true,
        "closeReason": "verified",
    }))?;
    Ok(json!({ "closed": true, "already_closed": false, "skipped": true }))
}

/// 项目 skip_review=true：关闭 spec 并跳过完成核对（供流程节点/手动入口共用）。
pub fn skip_complete(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let effort = scope_effort(&project, object)?;
    let closed = close_spec_skipping_check(workbench, &project, &effort)?;
    Ok(json!({
        "project_id": project.id,
        "effort": effort,
        "action": "skip_complete",
        "closed": closed["closed"],
        "already_closed": closed["already_closed"],
        "skipped": true,
    }))
}

/// 完成核对发现新票后另起一轮开发 pipeline（不回边；当前 flow 在新 run 启动后结束）。
pub fn reopen_dev(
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
    let view = view_for(workbench, host, &project, &id)?;
    let status = view.get("status").and_then(Value::as_str).unwrap_or("");
    if status == "completed" {
        return Err(format!("需求 {id} 已完成，不能重新开发"));
    }
    if view.get("blocked").and_then(Value::as_bool) == Some(true) {
        return Err(format!("需求 {id} 被其他需求阻塞，不能重新开发"));
    }
    let effort = view
        .get("effort")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("需求 {id} 缺少 deck effort"))?
        .to_string();
    let started = host.start_run(json!({
        "flow": "webxui.workbench.pipeline",
        "input": {
            "project_id": project.id,
            "requirement_id": id,
            "effort": effort,
            "start_stage": "development",
            "reason": "completion_found_tickets",
            "skip_review": project.skip_review,
        },
    }))?;
    Ok(json!({
        "started": true,
        "project_id": project.id,
        "requirement_id": id,
        "effort": effort,
        "start_stage": "development",
        "run": started,
    }))
}

/// 启动完成核对 flow：票全完成、spec 未关闭时，让 agent 按 spec-complete 核对，
/// 关闭 spec（done）或建修复票（continue_dev 后由 flow 另起开发 pipeline）。
pub fn completion_start(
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
    if let Some(dir) = workbench.flows_dir() {
        super::flows::sync_directory_with_limit(host, &dir, workbench.max_model_steps())
            .map_err(|error| format!("工作台 flow 同步失败，未启动完成核对：{error}"))?;
    }
    let view = view_for(workbench, host, &project, &id)?;
    let status = view.get("status").and_then(Value::as_str).unwrap_or("");
    if status == "completed" {
        return Err(format!("需求 {id} 已完成，无需再次完成核对"));
    }
    if status != "completion_check" {
        return Err(format!(
            "需求 {id} 当前状态为 {status}，只有完成核对中（票全部完成、spec 未关闭）才能启动完成核对"
        ));
    }
    if view.get("blocked").and_then(Value::as_bool) == Some(true) {
        return Err(format!("需求 {id} 被其他需求阻塞，不能启动完成核对"));
    }
    let effort = view
        .get("effort")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("需求 {id} 缺少 deck effort"))?
        .to_string();
    if project.skip_review {
        let closed = close_spec_skipping_check(workbench, &project, &effort)?;
        return Ok(json!({
            "started": false,
            "skipped": true,
            "project_id": project.id,
            "requirement_id": id,
            "effort": effort,
            "closed": closed["closed"],
            "already_closed": closed["already_closed"],
        }));
    }
    let listed = host.list_runs(json!({ "flow": "webxui.workbench.complete", "limit": 1000 }))?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    for run in runs {
        if !matches!(
            run.get("status").and_then(Value::as_str),
            Some("queued" | "running" | "paused")
        ) {
            continue;
        }
        let Some(run_id) = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let full = host.get_run(json!({ "id": run_id }))?;
        let input = full.get("input").cloned().unwrap_or(json!({}));
        if input.get("project_id").and_then(Value::as_str) == Some(project.id.as_str())
            && input.get("requirement_id").and_then(Value::as_str) == Some(id.as_str())
        {
            return Ok(json!({
                "started": false,
                "existing": true,
                "project_id": project.id,
                "requirement_id": id,
                "effort": effort,
                "run_id": run_id,
            }));
        }
    }
    let started = host.start_run(json!({
        "flow": "webxui.workbench.complete",
        "input": {
            "project_id": project.id,
            "requirement_id": id,
            "effort": effort,
        },
    }))?;
    Ok(json!({
        "started": true,
        "project_id": project.id,
        "requirement_id": id,
        "effort": effort,
        "run": started,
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
