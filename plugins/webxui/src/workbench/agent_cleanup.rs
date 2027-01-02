//! 删除 WebXUI 项目时清理 Agent 中同一工作区对应的会话与项目登记。
//! `.scratch`、工作区文件、deck 历史与 flow run 保留；运行中的会话/活跃 flow 由调用方
//! 在删除项目登记前预检拦截。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::Workbench;

/// 删除前的运行态预检：匹配会话仍在运行或有运行中子代理时拒绝删除项目。
/// Agent 不可用（读取会话失败）时放行，由清理阶段把失败写入 `agent_cleanup.errors`。
pub(super) fn preflight_agent_sessions(
    workbench: &Workbench,
    workspace: &str,
) -> Result<(), String> {
    let sessions = match list_sessions(workbench) {
        Ok(sessions) => sessions,
        Err(_) => return Ok(()),
    };
    for session in matching_sessions(&sessions, workspace) {
        if session_running(&session) {
            let id = session.get("id").and_then(Value::as_str).unwrap_or("?");
            let title = session.get("title").and_then(Value::as_str).unwrap_or("");
            return Err(format!(
                "Agent 会话仍在运行，请先停止会话或流程后再删除项目：{title}（{id}）"
            ));
        }
    }
    Ok(())
}

/// 按工作区匹配 Agent 会话并删除，再移除 Agent 项目登记。
/// 非活动会话先删，项目登记随后移除，当前活动会话最后删（让 Agent 在其它项目切换/新建
/// 活动会话而不是在已删除项目里留下替代空会话）。返回写入 `wb_project_delete` 的
/// `agent_cleanup`；单个失败记入 `errors`，不阻塞 WebXUI 项目登记删除。
pub(super) fn cleanup_agent_project(workbench: &Workbench, workspace: &str) -> Value {
    let target = normalize_agent_path(Path::new(workspace));
    let mut errors: Vec<String> = Vec::new();
    let mut sessions_deleted: Vec<String> = Vec::new();
    let mut sessions_failed: Vec<String> = Vec::new();
    let mut sessions_skipped_running: Vec<String> = Vec::new();

    let sessions = match list_sessions(workbench) {
        Ok(sessions) => sessions,
        Err(error) => {
            errors.push(format!("读取 Agent 会话失败：{error}"));
            Vec::new()
        }
    };
    let matched_sessions = matching_sessions(&sessions, workspace);
    let sessions_matched = matched_sessions.len();
    let mut active_matches: Vec<Value> = Vec::new();
    let mut inactive_matches: Vec<Value> = Vec::new();
    for session in matched_sessions {
        if session.get("active").and_then(Value::as_bool) == Some(true) {
            active_matches.push(session);
        } else {
            inactive_matches.push(session);
        }
    }
    delete_sessions(
        workbench,
        inactive_matches,
        &mut sessions_deleted,
        &mut sessions_failed,
        &mut sessions_skipped_running,
        &mut errors,
    );

    let mut matched = 0usize;
    let mut removed: Vec<String> = Vec::new();
    match workbench.agent.call("projects_list", json!({})) {
        Ok(listed) => {
            for item in listed
                .get("projects")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(name) = item
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                else {
                    continue;
                };
                let Some(path) = item.get("path").and_then(Value::as_str) else {
                    continue;
                };
                if !same_path(&normalize_agent_path(Path::new(path)), &target) {
                    continue;
                }
                matched += 1;
                match workbench.agent.call(
                    "project_delete",
                    json!({ "name": name, "delete_scratch": false }),
                ) {
                    Ok(_) => removed.push(name.to_string()),
                    Err(error) => errors.push(format!("{name}: {error}")),
                }
            }
        }
        Err(error) => errors.push(format!("读取 Agent 项目失败：{error}")),
    }

    delete_sessions(
        workbench,
        active_matches,
        &mut sessions_deleted,
        &mut sessions_failed,
        &mut sessions_skipped_running,
        &mut errors,
    );

    json!({
        "matched": matched,
        "removed": removed,
        "errors": errors,
        "sessions_matched": sessions_matched,
        "sessions_deleted": sessions_deleted,
        "sessions_failed": sessions_failed,
        "sessions_skipped_running": sessions_skipped_running,
    })
}

fn list_sessions(workbench: &Workbench) -> Result<Vec<Value>, String> {
    let listed = workbench.agent.call("sessions_list", json!({}))?;
    Ok(listed
        .get("sessions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn matching_sessions(sessions: &[Value], workspace: &str) -> Vec<Value> {
    let root = normalize_agent_path(Path::new(workspace));
    sessions
        .iter()
        .filter(|session| {
            let Some(session_workspace) = session.get("workspace").and_then(Value::as_str) else {
                return false;
            };
            session_in_workspace(Path::new(session_workspace), &root)
        })
        .cloned()
        .collect()
}

/// 会话属于项目工作区本身，或位于其 `.worktrees`/`.webxui/worktrees` 之下。
fn session_in_workspace(session: &Path, root: &Path) -> bool {
    let session_path = compare_path(session);
    let root = compare_path(root);
    if session_path == root {
        return true;
    }
    session_path.starts_with(root.join(".worktrees"))
        || session_path.starts_with(root.join(".webxui").join("worktrees"))
}

fn session_running(session: &Value) -> bool {
    session.get("running").and_then(Value::as_bool) == Some(true)
        || session
            .get("running_subagents")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0
}

fn delete_sessions(
    workbench: &Workbench,
    sessions: Vec<Value>,
    deleted: &mut Vec<String>,
    failed: &mut Vec<String>,
    skipped_running: &mut Vec<String>,
    errors: &mut Vec<String>,
) {
    for session in sessions {
        let Some(id) = session
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        if session_running(&session) {
            skipped_running.push(id.to_string());
            errors.push(format!("{id}: 会话正在运行，未删除"));
            continue;
        }
        match workbench
            .agent
            .call("session_delete", json!({ "session_id": id }))
        {
            Ok(_) => deleted.push(id.to_string()),
            Err(error) => {
                failed.push(id.to_string());
                errors.push(format!("删除 Agent 会话 {id} 失败：{error}"));
            }
        }
    }
}

fn normalize_agent_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical = std::fs::canonicalize(&absolute).unwrap_or(absolute);
    match canonical.to_string_lossy().strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => canonical,
    }
}

fn compare_path(path: &Path) -> PathBuf {
    let normalized = normalize_agent_path(path);
    if cfg!(windows) {
        PathBuf::from(normalized.to_string_lossy().to_lowercase())
    } else {
        normalized
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    compare_path(left) == compare_path(right)
}
