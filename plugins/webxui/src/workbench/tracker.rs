//! deck tracker 适配层：工作台不保存 spec/tickets 副本，只把 deck 的唯一数据
//! 映射成工作台的票据行、规格文档和状态。
//!
//! 读写统一经 deck 的宿主能力（`snapshot` / `issue_get` / `issue_update` /
//! `issue_patch`），不在这里重新解析本地 Markdown；本地与远端 tracker 后端共用
//! 同一映射。复杂项目的工作区就是 deck 的 workspace，effort 用项目 slug。

use std::path::Path;

use serde_json::{json, Value};
use svcd_plugin::Peer;

use super::store::Project;
use super::tasks::Workbench;

pub trait TrackerHost: Send + Sync {
    fn snapshot(&self, workspace: &Path) -> Result<Value, String>;
    fn issue_get(&self, workspace: &Path, effort: &str, key: &str) -> Result<Value, String>;
    fn issue_create(&self, arguments: Value) -> Result<Value, String>;
    fn issue_update(&self, arguments: Value) -> Result<Value, String>;
    fn issue_patch(&self, arguments: Value) -> Result<Value, String>;
}

#[derive(Clone)]
pub struct PeerTrackerHost {
    peer: Peer,
}

impl PeerTrackerHost {
    pub fn new(peer: Peer) -> Self {
        Self { peer }
    }

    fn call(&self, capability: &str, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("deck", capability, arguments)
            .map_err(|error| format!("deck.{capability} 调用失败：{error}"))?;
        crate::peer_json(raw)
    }

    fn unwrap_payload(raw: Value) -> Result<Value, String> {
        if raw.get("status").and_then(Value::as_str) == Some("unsupported") {
            return Err(raw
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("deck 不支持该操作")
                .to_string());
        }
        Ok(raw.get("data").cloned().unwrap_or(raw))
    }
}

impl TrackerHost for PeerTrackerHost {
    fn snapshot(&self, workspace: &Path) -> Result<Value, String> {
        self.call(
            "snapshot",
            json!({ "workspace": workspace.to_string_lossy() }),
        )
    }

    fn issue_get(&self, workspace: &Path, effort: &str, key: &str) -> Result<Value, String> {
        let raw = self.call(
            "issue_get",
            json!({
                "workspace": workspace.to_string_lossy(),
                "effort": effort,
                "key": key,
                "body": "full",
                "comments": 200,
            }),
        )?;
        Self::unwrap_payload(raw)
    }

    fn issue_create(&self, arguments: Value) -> Result<Value, String> {
        let raw = self.call("issue_create", arguments)?;
        Self::unwrap_payload(raw)
    }

    fn issue_update(&self, arguments: Value) -> Result<Value, String> {
        let raw = self.call("issue_update", arguments)?;
        Self::unwrap_payload(raw)
    }

    fn issue_patch(&self, arguments: Value) -> Result<Value, String> {
        let raw = self.call("issue_patch", arguments)?;
        Self::unwrap_payload(raw)
    }
}

/// 测试替身 / 未接线宿主：明确报错，避免静默回退到第二套票据文件。
#[cfg(test)]
pub struct NoopTrackerHost;

#[cfg(test)]
impl TrackerHost for NoopTrackerHost {
    fn snapshot(&self, _workspace: &Path) -> Result<Value, String> {
        Err("deck tracker 宿主未配置（测试替身或桥不可用）".to_string())
    }

    fn issue_get(&self, _workspace: &Path, _effort: &str, _key: &str) -> Result<Value, String> {
        Err("deck tracker 宿主未配置（测试替身或桥不可用）".to_string())
    }

    fn issue_create(&self, _arguments: Value) -> Result<Value, String> {
        Err("deck tracker 宿主未配置（测试替身或桥不可用）".to_string())
    }

    fn issue_update(&self, _arguments: Value) -> Result<Value, String> {
        Err("deck tracker 宿主未配置（测试替身或桥不可用）".to_string())
    }

    fn issue_patch(&self, _arguments: Value) -> Result<Value, String> {
        Err("deck tracker 宿主未配置（测试替身或桥不可用）".to_string())
    }
}

pub(super) fn snapshot(workbench: &Workbench, project: &Project) -> Result<Value, String> {
    workbench.tracker.snapshot(&project.workspace)
}

pub(super) fn effort_for<'a>(snapshot: &'a Value, project: &Project) -> Option<&'a Value> {
    effort_by_slug(snapshot, &project.slug)
}

pub(super) fn effort_by_slug<'a>(snapshot: &'a Value, slug: &str) -> Option<&'a Value> {
    snapshot
        .get("efforts")
        .and_then(Value::as_array)?
        .iter()
        .find(|effort| effort.get("slug").and_then(Value::as_str) == Some(slug))
}

pub(super) fn spec_doc(snapshot: &Value, project: &Project) -> Option<Value> {
    spec_doc_for(snapshot, &project.slug)
}

pub(super) fn spec_doc_for(snapshot: &Value, effort_slug: &str) -> Option<Value> {
    effort_by_slug(snapshot, effort_slug)
        .and_then(|effort| effort.get("spec"))
        .filter(|value| value.is_object())
        .cloned()
}

pub(super) fn map_doc(snapshot: &Value, project: &Project) -> Option<Value> {
    map_doc_for(snapshot, &project.slug)
}

pub(super) fn map_doc_for(snapshot: &Value, effort_slug: &str) -> Option<Value> {
    effort_by_slug(snapshot, effort_slug)
        .and_then(|effort| effort.get("map"))
        .filter(|value| value.is_object())
        .cloned()
}

fn labels(issue: &Value) -> Vec<String> {
    issue
        .get("labels")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn is_wayfinder_issue(issue: &Value) -> bool {
    labels(issue)
        .iter()
        .any(|label| label.starts_with("wayfinder:"))
}

fn issue_key(issue: &Value) -> String {
    issue
        .get("number")
        .and_then(Value::as_u64)
        .map(|number| number.to_string())
        .or_else(|| issue.get("slug").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

/// 票据编号排序：两边都是纯数字时按数值升序（相等再比原串）；只要有一边
/// 不是数字，就按原串稳定字典序回退，数字与文本 id 不按类型分桶。
pub(super) fn compare_ticket_ids(left: &str, right: &str) -> std::cmp::Ordering {
    match (left.parse::<u64>(), right.parse::<u64>()) {
        (Ok(left_number), Ok(right_number)) => left_number
            .cmp(&right_number)
            .then_with(|| left.cmp(right)),
        _ => left.cmp(right),
    }
}

fn mapped_status(issue: &Value) -> &'static str {
    if issue.get("isOpen").and_then(Value::as_bool) == Some(false) {
        return "done";
    }
    let status = issue
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if status == "claimed" || status == "doing" || status == "in-progress" {
        return "doing";
    }
    if status == "blocked" || status == "failed" {
        return "blocked";
    }
    if labels(issue).iter().any(|label| {
        matches!(
            label.as_str(),
            "claimed" | "doing" | "in-progress" | "blocked" | "blocked-by"
        )
    }) {
        return if labels(issue).iter().any(|label| label == "blocked") {
            "blocked"
        } else {
            "doing"
        };
    }
    "todo"
}

fn issue_map(effort: &Value) -> (Vec<Value>, std::collections::BTreeMap<String, String>, std::collections::BTreeMap<String, bool>) {
    let issues = effort
        .get("issues")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut by_id = std::collections::BTreeMap::new();
    let mut open_by_id = std::collections::BTreeMap::new();
    for issue in &issues {
        let Some(id) = issue.get("id").and_then(Value::as_str) else {
            continue;
        };
        by_id.insert(id.to_string(), issue_key(issue));
        open_by_id.insert(
            id.to_string(),
            issue.get("isOpen").and_then(Value::as_bool).unwrap_or(true),
        );
    }
    (issues, by_id, open_by_id)
}

/// 把 deck effort 里的实施票（排除 wayfinder 地图/决策票）映射成工作台票据行。
pub(super) fn ticket_rows_from(snapshot: &Value, project: &Project) -> Vec<Value> {
    ticket_rows_for_slug(snapshot, &project.slug)
}

/// 项目级票据汇总：多需求项目的实施票分散在各 `<slug>-req-<n>` effort 下。
pub(super) fn ticket_rows_all_efforts(snapshot: &Value) -> Vec<Value> {
    let mut rows = Vec::new();
    for effort in snapshot
        .get("efforts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(slug) = effort.get("slug").and_then(Value::as_str) else {
            continue;
        };
        rows.extend(ticket_rows_for_slug(snapshot, slug));
    }
    rows
}

pub(super) fn ticket_rows_for_slug(snapshot: &Value, effort_slug: &str) -> Vec<Value> {
    let Some(effort) = effort_by_slug(snapshot, effort_slug) else {
        return Vec::new();
    };
    let (issues, by_id, open_by_id) = issue_map(effort);
    let mut rows = Vec::new();
    for issue in issues {
        if is_wayfinder_issue(&issue) {
            continue;
        }
        let key = issue_key(&issue);
        if key.is_empty() {
            continue;
        }
        let status = mapped_status(&issue);
        let blocked_ids: Vec<String> = issue
            .get("blockedByIds")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let blocked_by: Vec<String> = blocked_ids
            .iter()
            .map(|id| by_id.get(id).cloned().unwrap_or_else(|| id.clone()))
            .collect();
        let ready = status == "todo"
            && blocked_ids
                .iter()
                .all(|id| open_by_id.get(id).copied() == Some(false));
        rows.push(json!({
            "id": key,
            "title": issue.get("title").cloned().unwrap_or(Value::Null),
            "description": issue.get("body").cloned().unwrap_or(Value::Null),
            "status": status,
            "kind": if issue.get("type").and_then(Value::as_str) == Some("bug") || labels(&issue).iter().any(|label| label == "bug") { "bug" } else { "ticket" },
            "effort": effort_slug,
            "blocked_by": blocked_by,
            "ready": ready,
            "tracker_id": issue.get("id").cloned().unwrap_or(Value::Null),
            "labels": labels(&issue),
            "comments": issue.get("commentsCount").cloned().unwrap_or(json!(0)),
            "updated_at": issue.get("updatedAt").cloned().unwrap_or(Value::Null),
        }));
    }
    rows.sort_by(|left, right| {
        compare_ticket_ids(
            left["id"].as_str().unwrap_or(""),
            right["id"].as_str().unwrap_or(""),
        )
    });
    rows
}

pub(super) fn ticket_rows(workbench: &Workbench, project: &Project) -> Result<Vec<Value>, String> {
    ticket_rows_for_effort(workbench, project, &project.slug)
}

pub(super) fn ticket_rows_for_effort(
    workbench: &Workbench,
    project: &Project,
    effort_slug: &str,
) -> Result<Vec<Value>, String> {
    let snapshot = snapshot(workbench, project)?;
    Ok(ticket_rows_for_slug(&snapshot, effort_slug))
}

pub(super) fn map_issue_rows(snapshot: &Value, project: &Project) -> Vec<Value> {
    let Some(effort) = effort_for(snapshot, project) else {
        return Vec::new();
    };
    effort
        .get("issues")
        .and_then(Value::as_array)
        .map(|issues| {
            issues
                .iter()
                .filter(|issue| is_wayfinder_issue(issue))
                .map(|issue| {
                    json!({
                        "id": issue_key(issue),
                        "title": issue.get("title").cloned().unwrap_or(Value::Null),
                        "status": issue.get("status").cloned().unwrap_or(Value::Null),
                        "is_open": issue.get("isOpen").cloned().unwrap_or(json!(true)),
                        "labels": labels(issue),
                        "blocked_by": issue.get("blockedBy").cloned().unwrap_or(json!([])),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn find_issue<'a>(snapshot: &'a Value, project: &Project, key: &str) -> Option<&'a Value> {
    find_issue_in_effort(snapshot, &project.slug, key)
}

fn find_issue_in_effort<'a>(snapshot: &'a Value, effort_slug: &str, key: &str) -> Option<&'a Value> {
    let effort = effort_by_slug(snapshot, effort_slug)?;
    effort
        .get("issues")
        .and_then(Value::as_array)?
        .iter()
        .find(|issue| issue_key(issue) == key || issue.get("id").and_then(Value::as_str) == Some(key))
}

pub(super) fn issue_id(workbench: &Workbench, project: &Project, key: &str) -> Result<String, String> {
    issue_id_for_effort(workbench, project, &project.slug, key)
}

pub(super) fn issue_id_for_effort(
    workbench: &Workbench,
    project: &Project,
    effort_slug: &str,
    key: &str,
) -> Result<String, String> {
    let snapshot = snapshot(workbench, project)?;
    find_issue_in_effort(&snapshot, effort_slug, key)
        .and_then(|issue| issue.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .ok_or_else(|| format!("deck tracker 里找不到票据：{key}"))
}

pub(super) fn ticket_body(
    workbench: &Workbench,
    project: &Project,
    key: &str,
) -> Result<Option<String>, String> {
    ticket_body_for_effort(workbench, project, &project.slug, key)
}

pub(super) fn ticket_detail_for_effort(
    workbench: &Workbench,
    project: &Project,
    effort_slug: &str,
    key: &str,
) -> Result<Value, String> {
    workbench
        .tracker
        .issue_get(&project.workspace, effort_slug, key)
}

pub(super) fn ticket_body_for_effort(
    workbench: &Workbench,
    project: &Project,
    effort_slug: &str,
    key: &str,
) -> Result<Option<String>, String> {
    let detail = ticket_detail_for_effort(workbench, project, effort_slug, key)?;
    Ok(detail
        .get("body")
        .and_then(Value::as_str)
        .filter(|body| !body.trim().is_empty())
        .map(str::to_string))
}

pub(super) fn mark_ticket_status(
    workbench: &Workbench,
    project: &Project,
    key: &str,
    status: &str,
) -> Result<Value, String> {
    mark_ticket_status_for_effort(workbench, project, &project.slug, key, status)
}

pub(super) fn mark_ticket_status_for_effort(
    workbench: &Workbench,
    project: &Project,
    effort_slug: &str,
    key: &str,
    status: &str,
) -> Result<Value, String> {
    let id = issue_id_for_effort(workbench, project, effort_slug, key)?;
    let deck_status = match status {
        "todo" => "open",
        "doing" => "claimed",
        "blocked" => "blocked",
        "done" => "resolved",
        other => other,
    };
    workbench.tracker.issue_update(json!({
        "workspace": project.workspace.to_string_lossy(),
        "id": id,
        "status": deck_status,
    }))
}

pub(super) fn close_ticket(
    workbench: &Workbench,
    project: &Project,
    key: &str,
    comment: &str,
) -> Result<Value, String> {
    close_ticket_for_effort(workbench, project, &project.slug, key, comment)
}

pub(super) fn close_ticket_for_effort(
    workbench: &Workbench,
    project: &Project,
    effort_slug: &str,
    key: &str,
    comment: &str,
) -> Result<Value, String> {
    let _ = issue_id_for_effort(workbench, project, effort_slug, key)?;
    workbench.tracker.issue_patch(json!({
        "workspace": project.workspace.to_string_lossy(),
        "effort": effort_slug,
        "key": key,
        "comment": comment,
        "close": true,
        "closeReason": "verified",
    }))
}

pub(super) fn comment_ticket(
    workbench: &Workbench,
    project: &Project,
    key: &str,
    comment: &str,
) -> Result<Value, String> {
    comment_ticket_for_effort(workbench, project, &project.slug, key, comment)
}

pub(super) fn comment_ticket_for_effort(
    workbench: &Workbench,
    project: &Project,
    effort_slug: &str,
    key: &str,
    comment: &str,
) -> Result<Value, String> {
    let _ = issue_id_for_effort(workbench, project, effort_slug, key)?;
    workbench.tracker.issue_patch(json!({
        "workspace": project.workspace.to_string_lossy(),
        "effort": effort_slug,
        "key": key,
        "comment": comment,
    }))
}

/// `wb_tracker_snapshot`：给工作台 UI/测试读映射后的 spec、map、实施票与地图票。
pub fn snapshot_view(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = super::store::project(paths, super::store::require_string(object, "project_id")?)?;
    super::store::require_complex(&project)?;
    let snapshot = snapshot(workbench, &project)?;
    Ok(json!({
        "project_id": project.id,
        "effort": project.slug,
        "spec": spec_doc(&snapshot, &project),
        "map": map_doc(&snapshot, &project),
        "tickets": ticket_rows_from(&snapshot, &project),
        "map_tickets": map_issue_rows(&snapshot, &project),
        "revision": super::store::current_revision(&project.workspace),
    }))
}
