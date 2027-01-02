//! flow 领域动作的 WebXUI 实现（ADR-0188）。
//!
//! 这些动作只读写 WebXUI 领域数据（git worktree、deck 票据投影、验证命令、工作区
//! revision），不创建 Agent execution/session、Decision、watcher 或旧 dev-run，
//! 也不拥有 flow 的 WorkUnit/Attempt/Request 状态。

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::Cancel;

use super::store::{commit, project, require_complex, require_string, Project};
use super::tasks::Workbench;
use super::{requirements, tracker, worktree};
use crate::components::Paths;

const OUTPUT_LIMIT_BYTES: usize = 64 * 1024;
const DEFAULT_VERIFY_TIMEOUT_SECS: u64 = 300;
const MAX_VERIFY_TIMEOUT_SECS: u64 = 3600;

fn object<'a>(
    arguments: &'a Value,
    capability: &str,
) -> Result<&'a serde_json::Map<String, Value>, String> {
    arguments
        .as_object()
        .ok_or_else(|| format!("{capability} 的 arguments 必须是对象"))
}

fn string_list(value: Option<&Value>, key: &str) -> Result<Vec<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut rows = Vec::with_capacity(items.len());
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err(format!("{key} 必须是字符串数组"));
                };
                let text = text.trim();
                if text.is_empty() {
                    return Err(format!("{key} 不能包含空字符串"));
                }
                rows.push(text.to_string());
            }
            Ok(rows)
        }
        Some(_) => Err(format!("{key} 必须是字符串数组")),
    }
}

/// 解析项目主工作区或受管的 `.worktrees/<key>`；拒绝任意外部目录。
pub(crate) fn resolve_workspace(project: &Project, arguments: &Value) -> Result<PathBuf, String> {
    let requested = arguments
        .get("workspace")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let candidate = match requested {
        Some(path) if path.is_absolute() => path,
        Some(path) => project.workspace.join(path),
        None => project.workspace.clone(),
    };
    let main = fs::canonicalize(&project.workspace).unwrap_or_else(|_| project.workspace.clone());
    let canonical = fs::canonicalize(&candidate).map_err(|error| {
        format!(
            "workspace 不存在或不可访问：{}（{error}）",
            candidate.display()
        )
    })?;
    if canonical == main {
        return Ok(canonical);
    }
    let managed_root = main.join(".worktrees");
    if canonical == managed_root || !canonical.starts_with(&managed_root) {
        return Err(format!(
            "workspace {} 不在项目主工作区或受管 .worktrees/ 下",
            candidate.display()
        ));
    }
    Ok(canonical)
}

fn managed_worktree_path(project: &Project, path: &Path) -> Result<PathBuf, String> {
    let main = fs::canonicalize(&project.workspace).unwrap_or_else(|_| project.workspace.clone());
    let managed_root = main.join(".worktrees");
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("worktree 不存在或不可访问：{}（{error}）", path.display()))?;
    if canonical == managed_root || !canonical.starts_with(&managed_root) {
        return Err(format!(
            "worktree {} 不在受管 .worktrees/ 下，拒绝操作",
            path.display()
        ));
    }
    Ok(canonical)
}

fn ticket_row(
    workbench: &Workbench,
    project: &Project,
    effort: &str,
    ticket_id: &str,
) -> Result<Value, String> {
    tracker::ticket_rows_for_effort(workbench, project, effort)?
        .into_iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(ticket_id))
        .ok_or_else(|| format!("deck tracker 里找不到票据：{ticket_id}"))
}

fn label_rows(ticket: &Value) -> Vec<String> {
    ticket
        .get("labels")
        .and_then(Value::as_array)
        .map(|labels| {
            labels
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 所有共享写动作先取进程内资源键（项目主工作区 + 传入 workspace），再按需取
/// worktree 锁。等待可被取消；返回 `Err` 时调用方按 cancel 状态映射为 Cancelled。
fn lock_project_resources(
    paths: &Paths,
    project: &Project,
    arguments: &Value,
    cancel: &Cancel,
) -> Result<crate::flow_domain::ResourceGuard<'static>, String> {
    let mut keys = crate::flow_domain::workspace_resource_keys(paths, arguments);
    keys.push(format!(
        "workspace:{}",
        crate::flow_domain::path_key(&project.workspace)
    ));
    keys.sort();
    keys.dedup();
    crate::flow_domain::process_resources()
        .lock_many_cancellable(&keys, cancel)
        .ok_or_else(|| "等待共享资源时已取消".to_string())
}

fn lock_worktree_cancellable(
    cancel: &Cancel,
) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    loop {
        if let Some(guard) = worktree::try_lock() {
            return Ok(guard);
        }
        if cancel.is_cancelled() {
            return Err("等待 worktree 锁时已取消".to_string());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// 解析 worktree 作用域：tickets 按票，effort 用需求级共享串行 worktree。
fn worktree_scope(object: &serde_json::Map<String, Value>) -> Result<&'static str, String> {
    match object.get("scope").and_then(Value::as_str) {
        None | Some("tickets") => Ok("tickets"),
        Some("effort") => Ok("effort"),
        Some(other) => Err(format!("scope 必须是 tickets 或 effort，收到：{other}")),
    }
}

fn optional_ticket(object: &serde_json::Map<String, Value>) -> Option<String> {
    object
        .get("ticket_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn scoped_ticket_id(
    scope: &str,
    object: &serde_json::Map<String, Value>,
    capability: &str,
) -> Result<String, String> {
    match (scope, optional_ticket(object)) {
        ("effort", ticket_id) => Ok(ticket_id.unwrap_or_default()),
        (_, Some(ticket_id)) => Ok(ticket_id),
        _ => Err(format!(
            "{capability} 需要 ticket_id（scope=tickets 时必填）"
        )),
    }
}

/// 提交项目主工作区当前全部改动，供需求/原型/拆票阶段在创建开发 worktree 前落盘。
pub(crate) fn main_commit(
    workbench: &Workbench,
    arguments: &Value,
    cancel: &Cancel,
) -> Result<Value, String> {
    let object = object(arguments, "wb_flow_main_commit")?;
    let project = project(workbench.paths(), require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("chore: flow checkpoint");
    let _resources = lock_project_resources(workbench.paths(), &project, arguments, cancel)?;
    if cancel.is_cancelled() {
        return Err("wb_flow_main_commit 已取消".to_string());
    }
    let commit = worktree::commit_worktree(&project.workspace, message)?;
    Ok(json!({
        "project_id": project.id,
        "workspace": project.workspace.to_string_lossy(),
        "committed": commit.is_some(),
        "commit": commit,
    }))
}

/// 准备该票据的 git worktree（或串行车道共享 worktree）。幂等；不创建执行的
/// Agent session/execution，不改票据状态；不读取 deck 的 doing/done 顺序。
pub(crate) fn worktree_prepare(
    workbench: &Workbench,
    arguments: &Value,
    cancel: &Cancel,
) -> Result<Value, String> {
    let object = object(arguments, "wb_flow_worktree_prepare")?;
    let project = project(workbench.paths(), require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let scope = worktree_scope(object)?;
    let ticket_id = scoped_ticket_id(scope, object, "wb_flow_worktree_prepare")?;
    let effort = requirements::scope_effort(&project, object)?;
    let serial = scope == "effort" || workbench.serial_development() || project.fast_mode;
    let key = if serial {
        worktree::worktree_key(&project.slug, &effort, "serial-session")?
    } else {
        worktree::worktree_key(&project.slug, &effort, &ticket_id)?
    };
    let _resources = lock_project_resources(workbench.paths(), &project, arguments, cancel)?;
    let _worktree = lock_worktree_cancellable(cancel)?;
    let info = worktree::prepare_key(&project.workspace, &key)?;
    Ok(json!({
        "project_id": project.id,
        "scope": scope,
        "ticket_id": if ticket_id.is_empty() { Value::Null } else { json!(ticket_id) },
        "effort": effort,
        "serial_session": serial,
        "worktree_key": info.key,
        "worktree_path": info.path.to_string_lossy(),
        "worktree_branch": info.branch,
        "base_branch": info.base_branch,
        "workspace": info.path.to_string_lossy(),
    }))
}

/// 集成票据 worktree：提交未提交改动、合并票据分支、有 remote 时 push、按参数
/// 安全清理。幂等重试时已合并分支返回 `already_merged`；不写 execution/Decision，
/// 不修改票据状态（由 `wb_flow_ticket_project` 作为独立领域投影完成）。
pub(crate) fn worktree_integrate(
    workbench: &Workbench,
    arguments: &Value,
    cancel: &Cancel,
) -> Result<Value, String> {
    let object = object(arguments, "wb_flow_worktree_integrate")?;
    let project = project(workbench.paths(), require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let scope = worktree_scope(object)?;
    let ticket_id = scoped_ticket_id(scope, object, "wb_flow_worktree_integrate")?;
    let effort = requirements::scope_effort(&project, object)?;
    let ticket_label = if ticket_id.is_empty() {
        effort.clone()
    } else {
        ticket_id.clone()
    };
    let serial = scope == "effort" || workbench.serial_development() || project.fast_mode;
    let key = match object
        .get("worktree_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(key) => key.to_string(),
        None if serial => worktree::worktree_key(&project.slug, &effort, "serial-session")?,
        None => worktree::worktree_key(&project.slug, &effort, &ticket_id)?,
    };
    let path = match object
        .get("worktree_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(path) => PathBuf::from(path),
        None => project.workspace.join(".worktrees").join(&key),
    };
    let branch = match object
        .get("worktree_branch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(branch) => branch.to_string(),
        None => format!("ticket/{key}"),
    };
    if !branch.starts_with("ticket/") {
        return Err(format!("拒绝集成非票据分支：{branch}"));
    }
    let _resources = lock_project_resources(workbench.paths(), &project, arguments, cancel)?;
    let _worktree_guard = lock_worktree_cancellable(cancel)?;
    let path_exists = path.exists();
    if path_exists {
        managed_worktree_path(&project, &path)?;
    }
    let base_branch = match object
        .get("base_branch")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(branch) => branch.to_string(),
        None => worktree::current_branch(&project.workspace)?,
    };
    let auto_commit = object
        .get("auto_commit")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let cleanup = object
        .get("cleanup")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let keep_worktree = object
        .get("keep_worktree")
        .and_then(Value::as_bool)
        .unwrap_or(serial);
    let commit_message = object
        .get("commit_message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if scope == "effort" {
                format!("chore: integrate requirement {effort}")
            } else {
                format!("chore: finish ticket {ticket_label}")
            }
        });
    let worktree_commit = if path_exists && auto_commit {
        worktree::commit_worktree(&path, &commit_message)?
    } else {
        if path_exists && !worktree::worktree_clean(&path)? {
            return Err(format!(
                "票据 {ticket_label} 的 worktree 还有未提交改动，先提交后再集成"
            ));
        }
        None
    };
    let merge = worktree::merge_branch(&project.workspace, &branch, &base_branch, &ticket_label)?;
    let pushed_remote = worktree::push_main(&project.workspace, &base_branch).map_err(|error| {
        format!(
            "票据分支已合并到主分支（{}），但推送失败：{error}；worktree 与分支保留，修复远端后可重试 wb_flow_worktree_integrate",
            merge
                .get("commit")
                .and_then(Value::as_str)
                .unwrap_or("已合并")
        )
    })?;
    let cleanup_json = if !cleanup {
        json!({
            "removed": false,
            "branch_removed": false,
            "reason": "cleanup_disabled",
        })
    } else if keep_worktree {
        json!({
            "removed": false,
            "branch_removed": false,
            "reason": "serial_session_waiting",
        })
    } else if path_exists {
        let cleanup = worktree::cleanup_if_safe(&project.workspace, &path, &branch, &base_branch);
        worktree::cleanup_result_json(&cleanup)
    } else {
        json!({
            "removed": false,
            "branch_removed": false,
            "reason": "worktree_missing",
        })
    };
    Ok(json!({
        "project_id": project.id,
        "scope": scope,
        "ticket_id": if ticket_id.is_empty() { Value::Null } else { json!(ticket_id) },
        "effort": effort,
        "worktree_key": key,
        "worktree_path": path.to_string_lossy(),
        "worktree_branch": branch,
        "base_branch": base_branch,
        "serial_session": serial,
        "worktree_commit": worktree_commit,
        "integration": merge,
        "pushed_remote": pushed_remote,
        "worktree_cleanup": cleanup_json,
    }))
}

/// 票据领域投影：状态/标签/评论写回 deck。状态与标签无变化时跳过；发生变更才
/// 提交一次工作区 revision。不创建 Decision/execution，也不接管恢复。
pub(crate) fn ticket_project(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    let object = object(arguments, "wb_flow_ticket_project")?;
    let project = project(workbench.paths(), require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let ticket_id = require_string(object, "ticket_id")?.to_string();
    let effort = requirements::scope_effort(&project, object)?;
    let status = object
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if let Some(status) = &status {
        if !matches!(status.as_str(), "todo" | "doing" | "blocked" | "done") {
            return Err(format!(
                "wb_flow_ticket_project status 必须是 todo/doing/blocked/done，收到 {status}"
            ));
        }
    }
    let comment = object
        .get("comment")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let add_labels = string_list(object.get("add_labels"), "add_labels")?;
    let remove_labels = string_list(object.get("remove_labels"), "remove_labels")?;
    if status.is_none() && comment.is_none() && add_labels.is_empty() && remove_labels.is_empty() {
        return Err(
            "wb_flow_ticket_project 至少需要 status/comment/add_labels/remove_labels 之一"
                .to_string(),
        );
    }
    let before = ticket_row(workbench, &project, &effort, &ticket_id)?;
    let current_status = before.get("status").and_then(Value::as_str).unwrap_or("");
    let current_labels = label_rows(&before);
    let mut changed = false;
    let mut comment_consumed = false;
    if let Some(status) = status.as_deref() {
        // 已完成的票是终态：开工投影等非 done 状态不得把它重新打开。
        let reopen_guard = current_status == "done" && status != "done";
        if status != current_status && !reopen_guard {
            if status == "done" {
                let close_comment = comment
                    .clone()
                    .unwrap_or_else(|| "workbench flow projection: done".to_string());
                tracker::close_ticket_for_effort(
                    workbench,
                    &project,
                    &effort,
                    &ticket_id,
                    &close_comment,
                )?;
                comment_consumed = comment.is_some();
            } else {
                tracker::mark_ticket_status_for_effort(
                    workbench, &project, &effort, &ticket_id, status,
                )?;
            }
            changed = true;
        }
    }
    let add: Vec<String> = add_labels
        .into_iter()
        .filter(|label| !current_labels.contains(label))
        .collect();
    let remove: Vec<String> = remove_labels
        .into_iter()
        .filter(|label| current_labels.contains(label))
        .collect();
    if !add.is_empty() || !remove.is_empty() {
        let _ = tracker::issue_id_for_effort(workbench, &project, &effort, &ticket_id)?;
        workbench.tracker.issue_patch(json!({
            "workspace": project.workspace.to_string_lossy(),
            "effort": effort,
            "key": ticket_id,
            "addLabels": add,
            "removeLabels": remove,
        }))?;
        changed = true;
    }
    if let Some(comment) = comment.as_deref() {
        if !comment_consumed {
            tracker::comment_ticket_for_effort(workbench, &project, &effort, &ticket_id, comment)?;
            changed = true;
        }
    }
    let revision = if changed {
        Some(commit(
            &project.workspace,
            &format!("chore: flow project ticket {ticket_id}"),
        )?)
    } else {
        None
    };
    let after = ticket_row(workbench, &project, &effort, &ticket_id)?;
    Ok(json!({
        "project_id": project.id,
        "ticket_id": ticket_id,
        "effort": effort,
        "changed": changed,
        "ticket": after,
        "revision": revision,
    }))
}

struct CheckSpec {
    name: String,
    command: String,
    args: Vec<String>,
    cwd: String,
    timeout_secs: u64,
}

fn parse_checks(
    arguments: &Value,
    object: &serde_json::Map<String, Value>,
) -> Result<Vec<CheckSpec>, String> {
    let default_timeout = object
        .get("timeout_secs")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_VERIFY_TIMEOUT_SECS)
        .clamp(1, MAX_VERIFY_TIMEOUT_SECS);
    let commands = match arguments.get("commands") {
        Some(Value::Array(rows)) if !rows.is_empty() => rows,
        Some(Value::Array(_)) => return Err("wb_flow_verify 的 commands 不能为空".to_string()),
        Some(_) => return Err("wb_flow_verify 的 commands 必须是数组".to_string()),
        None => return Err("wb_flow_verify 需要 commands（至少一条验证命令）".to_string()),
    };
    let mut checks = Vec::with_capacity(commands.len());
    for (index, row) in commands.iter().enumerate() {
        let Some(row) = row.as_object() else {
            return Err(format!("commands[{index}] 必须是对象"));
        };
        let command = row
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("commands[{index}] 缺少 command"))?
            .to_string();
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("check-{}", index + 1));
        let args = match row.get("args") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => {
                let mut args = Vec::with_capacity(items.len());
                for item in items {
                    let Some(text) = item.as_str() else {
                        return Err(format!("commands[{index}].args 必须是字符串数组"));
                    };
                    args.push(text.to_string());
                }
                args
            }
            Some(_) => return Err(format!("commands[{index}].args 必须是字符串数组")),
        };
        let cwd = row
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(".")
            .to_string();
        let timeout_secs = row
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .unwrap_or(default_timeout)
            .clamp(1, MAX_VERIFY_TIMEOUT_SECS);
        checks.push(CheckSpec {
            name,
            command,
            args,
            cwd,
            timeout_secs,
        });
    }
    Ok(checks)
}

fn resolve_cwd(workspace: &Path, cwd: &str) -> Result<PathBuf, String> {
    let relative = Path::new(cwd);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(format!(
            "验证命令的 cwd 必须是 workspace 内的相对路径：{cwd}"
        ));
    }
    let joined = workspace.join(relative);
    let canonical = fs::canonicalize(&joined)
        .map_err(|error| format!("验证命令的 cwd 不存在：{}（{error}）", joined.display()))?;
    if !canonical.starts_with(workspace) {
        return Err(format!("验证命令的 cwd 越出 workspace：{cwd}"));
    }
    Ok(canonical)
}

fn drain_pipe<R: Read + Send + 'static>(mut reader: R) -> thread::JoinHandle<(Vec<u8>, bool)> {
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut truncated = false;
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if buffer.len() < OUTPUT_LIMIT_BYTES {
                        let take = (OUTPUT_LIMIT_BYTES - buffer.len()).min(read);
                        buffer.extend_from_slice(&chunk[..take]);
                        if take < read {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(_) => break,
            }
        }
        (buffer, truncated)
    })
}

fn run_check(spec: &CheckSpec, cwd: &Path, cancel: &Cancel) -> Value {
    let started = Instant::now();
    let mut command = Command::new(&spec.command);
    command
        .args(&spec.args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return json!({
                "name": spec.name,
                "command": spec.command,
                "args": spec.args,
                "cwd": spec.cwd,
                "success": false,
                "exit_code": Value::Null,
                "timed_out": false,
                "cancelled": false,
                "duration_ms": 0,
                "stdout": "",
                "stderr": error.to_string(),
                "stdout_truncated": false,
                "stderr_truncated": false,
                "error": format!("无法启动命令：{error}"),
            });
        }
    };
    let stdout_reader = child.stdout.take().map(drain_pipe);
    let stderr_reader = child.stderr.take().map(drain_pipe);
    let timeout = Duration::from_secs(spec.timeout_secs);
    let mut timed_out = false;
    let mut cancelled = false;
    let mut wait_error: Option<String> = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(error) => {
                wait_error = Some(format!("等待验证命令失败：{error}"));
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
        if cancel.is_cancelled() {
            cancelled = true;
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let (stdout, stdout_truncated) = stdout_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_else(|| (Vec::new(), false));
    let (stderr, stderr_truncated) = stderr_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_else(|| (Vec::new(), false));
    let exit_code = status.and_then(|status| status.code());
    let success = status.is_some() && exit_code == Some(0) && !timed_out && !cancelled;
    json!({
        "name": spec.name,
        "command": spec.command,
        "args": spec.args,
        "cwd": spec.cwd,
        "success": success,
        "exit_code": exit_code,
        "timed_out": timed_out,
        "cancelled": cancelled,
        "duration_ms": started.elapsed().as_millis() as u64,
        "stdout": String::from_utf8_lossy(&stdout),
        "stderr": String::from_utf8_lossy(&stderr),
        "stdout_truncated": stdout_truncated,
        "stderr_truncated": stderr_truncated,
        "error": wait_error,
    })
}

/// 执行显式验证命令（不猜测试命令）。返回每条 check 的结果；整体 `ok` 要求全部
/// 成功且未被取消。取消/超时会 kill 子进程并把结果透传。
pub(crate) fn verify(
    workbench: &Workbench,
    arguments: &Value,
    cancel: &Cancel,
) -> Result<Value, String> {
    let object = object(arguments, "wb_flow_verify")?;
    let project = project(workbench.paths(), require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let workspace = resolve_workspace(&project, arguments)?;
    let _resources = lock_project_resources(workbench.paths(), &project, arguments, cancel)?;
    let checks = parse_checks(arguments, object)?;
    let mut results = Vec::with_capacity(checks.len());
    for spec in &checks {
        let cwd = resolve_cwd(&workspace, &spec.cwd)?;
        results.push(run_check(spec, &cwd, cancel));
    }
    let cancelled = results
        .iter()
        .any(|row| row.get("cancelled").and_then(Value::as_bool) == Some(true));
    let ok = !cancelled
        && results
            .iter()
            .all(|row| row.get("success").and_then(Value::as_bool) == Some(true));
    Ok(json!({
        "project_id": project.id,
        "workspace": workspace.to_string_lossy(),
        "ok": ok,
        "cancelled": cancelled,
        "checks": results,
    }))
}
