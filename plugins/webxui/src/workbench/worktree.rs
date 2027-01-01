//! 开发票据 worktree：默认每票独立 git worktree；串行开发共用一个 session worktree。
//! 提交、带锁集成、推送与清理共用本模块。只有 workbench 写主工作区；agent 会话的
//! workspace 绑定到具体 worktree。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};

static WORKTREE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// worktree 创建/集成/清理共用一把进程内锁，保证主工作区 git index/merge 串行。
pub fn lock() -> MutexGuard<'static, ()> {
    WORKTREE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 非阻塞尝试获取 worktree 锁；新 flow 领域动作用它做可取消等待（旧路径仍用 [`lock`]）。
pub fn try_lock() -> Option<MutexGuard<'static, ()>> {
    WORKTREE_LOCK
        .get_or_init(|| Mutex::new(()))
        .try_lock()
        .ok()
}

#[derive(Debug, Clone)]
pub struct WorktreeInfo {
    pub key: String,
    pub path: PathBuf,
    pub branch: String,
    pub base_branch: String,
}

impl WorktreeInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "worktree_key": self.key,
            "worktree_path": self.path.to_string_lossy(),
            "worktree_branch": self.branch,
            "base_branch": self.base_branch,
        })
    }
}

#[derive(Debug, Clone)]
pub struct CleanupResult {
    pub removed: bool,
    pub reason: Option<String>,
    pub branch_removed: bool,
}

impl CleanupResult {
    pub fn to_json(&self) -> Value {
        json!({
            "removed": self.removed,
            "branch_removed": self.branch_removed,
            "reason": self.reason,
        })
    }
}

fn command(root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .args(args)
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = command(root, args)
        .output()
        .map_err(|error| format!("执行 git {} 失败：{error}", args.join(" ")))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    Err(format!("git {} 失败：{}", args.join(" "), detail))
}

fn status_code(root: &Path, args: &[&str]) -> Result<i32, String> {
    let output = command(root, args)
        .output()
        .map_err(|error| format!("执行 git {} 失败：{error}", args.join(" ")))?;
    Ok(output.status.code().unwrap_or(-1))
}

fn sanitize_part(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("worktree key 不能为空".to_string());
    }
    let mut out = String::new();
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out == "." || out == ".." || out.is_empty() {
        return Err(format!("worktree key 不合法：{value}"));
    }
    Ok(out)
}

/// 默认 effort 用票号；其它需求 effort 用 `<effort>-<票号>`，避免同项目多需求冲突。
pub fn worktree_key(project_slug: &str, effort: &str, ticket_id: &str) -> Result<String, String> {
    let ticket = sanitize_part(ticket_id)?;
    if effort == project_slug {
        Ok(ticket)
    } else {
        let effort = sanitize_part(effort)?;
        Ok(format!("{effort}-{ticket}"))
    }
}

pub fn current_branch(workspace: &Path) -> Result<String, String> {
    let branch = run(workspace, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if branch.is_empty() || branch == "HEAD" {
        return Err("项目主工作区当前不在分支上（detached HEAD），无法创建 worktree".to_string());
    }
    Ok(branch)
}

fn ensure_repo(workspace: &Path) -> Result<(), String> {
    let inside = run(workspace, &["rev-parse", "--is-inside-work-tree"])?;
    if inside != "true" {
        return Err(format!(
            "项目目录不是 git 工作区，无法创建开发 worktree：{}",
            workspace.display()
        ));
    }
    Ok(())
}

pub fn ensure_ignored(workspace: &Path) -> Result<(), String> {
    let exclude = run(workspace, &["rev-parse", "--git-path", "info/exclude"])?;
    let path = Path::new(&exclude);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        workspace.join(path)
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建 git exclude 目录失败：{error}"))?;
    }
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let has_entry = existing.lines().any(|line| {
        let line = line.trim();
        line == ".worktrees/" || line == ".worktrees" || line == "/.worktrees/"
    });
    if !has_entry {
        let mut body = existing;
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str(".worktrees/\n");
        std::fs::write(&path, body)
            .map_err(|error| format!("写入 git exclude 失败：{error}"))?;
    }
    Ok(())
}

fn branch_exists(workspace: &Path, branch: &str) -> Result<bool, String> {
    let code = status_code(
        workspace,
        &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")],
    )?;
    match code {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(format!("检查分支 {branch} 失败（git 退出码 {code}）")),
    }
}

/// 创建或复用 worktree。已存在且是同一分支的 worktree 时直接复用，保留未提交改动。
pub fn prepare(
    workspace: &Path,
    project_slug: &str,
    effort: &str,
    ticket_id: &str,
) -> Result<WorktreeInfo, String> {
    let key = worktree_key(project_slug, effort, ticket_id)?;
    prepare_key(workspace, &key)
}

/// 按已有 key 创建或复用 worktree：串行会话后续票据和重试沿用第一条 execution
/// 记录里的 key，避免中途切换模式或手工指定会话后另建一份工作区。
pub fn prepare_key(workspace: &Path, key: &str) -> Result<WorktreeInfo, String> {
    ensure_repo(workspace)?;
    ensure_ignored(workspace)?;
    let key = sanitize_part(key)?;
    let base_branch = current_branch(workspace)?;
    let path = workspace.join(".worktrees").join(&key);
    let branch = format!("ticket/{key}");
    let path_text = path.to_string_lossy().to_string();
    if path.exists() {
        let top = run(&path, &["rev-parse", "--show-toplevel"])
            .map_err(|error| format!("worktree 路径已存在但不是有效 git worktree：{error}"))?;
        let top = std::fs::canonicalize(PathBuf::from(&top)).unwrap_or_else(|_| PathBuf::from(top));
        let expected = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if top != expected {
            return Err(format!(
                "worktree 路径 {} 已被其它 git 工作区占用：{top:?}",
                path.display()
            ));
        }
        let current = current_branch(&path)?;
        if current != branch {
            return Err(format!(
                "worktree {} 当前分支为 {current}，与票据分支 {branch} 不一致",
                path.display()
            ));
        }
    } else if branch_exists(workspace, &branch)? {
        run(workspace, &["worktree", "add", &path_text, &branch])?;
    } else {
        run(
            workspace,
            &["worktree", "add", "-b", &branch, &path_text, &base_branch],
        )?;
    }
    Ok(WorktreeInfo {
        key,
        path,
        branch,
        base_branch,
    })
}

pub fn worktree_clean(path: &Path) -> Result<bool, String> {
    let status = run(path, &["status", "--porcelain"])?;
    Ok(status.trim().is_empty())
}

/// worktree 有未提交改动时提交；返回新提交短哈希或 None（本来就干净）。
pub fn commit_worktree(path: &Path, message: &str) -> Result<Option<String>, String> {
    if worktree_clean(path)? {
        return Ok(None);
    }
    run(path, &["add", "-A"])?;
    run(path, &["commit", "-q", "-m", message])?;
    let head = run(path, &["rev-parse", "--short", "HEAD"])?;
    Ok(Some(head))
}

pub fn is_ancestor(workspace: &Path, ancestor: &str, descendant: &str) -> Result<bool, String> {
    let code = status_code(
        workspace,
        &["merge-base", "--is-ancestor", ancestor, descendant],
    )?;
    match code {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(format!(
            "检查提交祖先关系失败：{ancestor} -> {descendant}（git 退出码 {code}）"
        )),
    }
}

/// 把票据分支合入主分支当前分支。冲突会 abort 保持主工作区干净，并保留 worktree/branch。
pub fn merge_branch(
    workspace: &Path,
    branch: &str,
    base_branch: &str,
    ticket_id: &str,
) -> Result<Value, String> {
    ensure_repo(workspace)?;
    let current = current_branch(workspace)?;
    if current != base_branch {
        return Err(format!(
            "主工作区当前分支为 {current}，不是集成目标分支 {base_branch}"
        ));
    }
    if !worktree_clean(workspace)? {
        return Err("主工作区有未提交改动，不能执行 worktree 集成".to_string());
    }
    if !branch_exists(workspace, branch)? {
        return Err(format!("票据分支 {branch} 不存在，无法集成"));
    }
    let already = is_ancestor(workspace, branch, base_branch)?;
    if already {
        return Ok(json!({
            "merged": false,
            "already_merged": true,
            "branch": branch,
            "base_branch": base_branch,
        }));
    }
    let message = format!("merge: ticket #{ticket_id}");
    let output = command(
        workspace,
        &["merge", "--no-ff", branch, "-m", &message],
    )
    .output()
    .map_err(|error| format!("执行 git merge 失败：{error}"))?;
    if !output.status.success() {
        let _ = command(workspace, &["merge", "--abort"]).output();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!(
            "集成冲突或合并失败：{detail}；主工作区已恢复干净，worktree 与分支 {branch} 保留。\
             请在 worktree 内执行 `git merge {base_branch}` 解决冲突并提交后重试。"
        ));
    }
    let head = run(workspace, &["rev-parse", "--short", "HEAD"])?;
    Ok(json!({
        "merged": true,
        "already_merged": false,
        "branch": branch,
        "base_branch": base_branch,
        "commit": head,
    }))
}

pub fn remote_name(workspace: &Path) -> Result<Option<String>, String> {
    let output = run(workspace, &["remote"])?;
    let remotes: Vec<&str> = output.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    if remotes.is_empty() {
        return Ok(None);
    }
    if remotes.contains(&"origin") {
        return Ok(Some("origin".to_string()));
    }
    Ok(Some(remotes[0].to_string()))
}

/// 有 remote 时 push 主分支；没有 remote 时返回 None（本地项目跳过）。
pub fn push_main(workspace: &Path, branch: &str) -> Result<Option<String>, String> {
    let Some(remote) = remote_name(workspace)? else {
        return Ok(None);
    };
    let result = run(workspace, &["push", &remote, branch]);
    result.map(|_| Some(remote))
}

const CLEANUP_RETRIES: u32 = 5;
const CLEANUP_RETRY_BASE_MS: u64 = 100;

fn inside_managed_worktree_root(workspace: &Path, path: &Path) -> bool {
    let root = workspace.join(".worktrees");
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    target != root && target.starts_with(&root)
}

/// 删除 worktree 目录：Windows 上文件/目录句柄释放有延迟，`git worktree remove`
/// 可能已经注销 worktree 但仍留下部分目录，因此带退避重试并在必要时直接清理残留。
fn remove_worktree_path(workspace: &Path, path: &Path) -> Result<(), String> {
    let path_text = path.to_string_lossy().to_string();
    let mut last_error: Option<String> = None;
    for attempt in 0..CLEANUP_RETRIES {
        if !path.exists() {
            return Ok(());
        }
        if path.join(".git").is_file() {
            if let Err(error) = run(workspace, &["worktree", "remove", &path_text]) {
                last_error = Some(error);
            }
        }
        if path.exists() {
            match std::fs::remove_dir_all(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    last_error = Some(format!(
                        "删除残留 worktree 目录 {} 失败：{error}",
                        path.display()
                    ));
                }
            }
        }
        if !path.exists() {
            return Ok(());
        }
        if attempt + 1 < CLEANUP_RETRIES {
            std::thread::sleep(Duration::from_millis(
                CLEANUP_RETRY_BASE_MS * (1u64 << attempt.min(4)),
            ));
        }
    }
    if path.exists() {
        Err(last_error.unwrap_or_else(|| format!("worktree 目录仍在：{}", path.display())))
    } else {
        Ok(())
    }
}

/// 仅在 worktree clean 且分支已合入主分支时删除 worktree 和本地分支；否则保留并说明原因。
/// 已被 Git 注销但留下残留目录（orphan）时，只清理位于 `.worktrees/` 且分支已合入/已不存在
/// 的路径，避免触碰未合并提交或用户任意目录。
pub fn cleanup_if_safe(
    workspace: &Path,
    path: &Path,
    branch: &str,
    base_branch: &str,
) -> Result<CleanupResult, String> {
    ensure_repo(workspace)?;
    let exists_branch = branch_exists(workspace, branch)?;
    let mut branch_removed = false;
    if path.exists() {
        if path.join(".git").is_file() {
            if !worktree_clean(path)? {
                return Ok(CleanupResult {
                    removed: false,
                    reason: Some("worktree_dirty".to_string()),
                    branch_removed: false,
                });
            }
            if exists_branch && !is_ancestor(workspace, branch, base_branch)? {
                return Ok(CleanupResult {
                    removed: false,
                    reason: Some("unmerged_commits".to_string()),
                    branch_removed: false,
                });
            }
        } else {
            if !inside_managed_worktree_root(workspace, path) {
                return Err(format!(
                    "worktree 路径 {} 不在受管的 .worktrees/ 下，拒绝清理残留目录",
                    path.display()
                ));
            }
            if exists_branch && !is_ancestor(workspace, branch, base_branch)? {
                return Ok(CleanupResult {
                    removed: false,
                    reason: Some("unmerged_commits".to_string()),
                    branch_removed: false,
                });
            }
        }
        remove_worktree_path(workspace, path)?;
        if path.exists() {
            return Err(format!("worktree 目录清理后仍存在：{}", path.display()));
        }
    }
    // 清理失败可能已让 `.git/worktrees` 留下失效元数据；路径缺失时也先 prune，
    // 这样分支不会再被误认为仍被 worktree 占用。
    let _ = run(workspace, &["worktree", "prune"]);
    if exists_branch {
        run(workspace, &["branch", "-d", branch])?;
        branch_removed = true;
    }
    Ok(CleanupResult {
        removed: true,
        reason: None,
        branch_removed,
    })
}

/// 清理记录里的 worktree 路径；用于取消/删除票据等显式清理路径。
pub fn cleanup_for_record(
    workspace: &Path,
    path: &str,
    branch: &str,
) -> Result<CleanupResult, String> {
    let base_branch = current_branch(workspace)?;
    cleanup_if_safe(workspace, Path::new(path), branch, &base_branch)
}

pub fn cleanup_result_json(cleanup: &Result<CleanupResult, String>) -> Value {
    match cleanup {
        Ok(result) => result.to_json(),
        Err(error) => json!({
            "removed": false,
            "branch_removed": false,
            "reason": "cleanup_error",
            "error": error,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::Deref;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempRoot {
        path: PathBuf,
    }

    impl Deref for TempRoot {
        type Target = Path;

        fn deref(&self) -> &Self::Target {
            &self.path
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            for attempt in 0..20 {
                if std::fs::remove_dir_all(&self.path).is_ok() {
                    return;
                }
                if attempt < 19 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    }

    fn temp_repo() -> TempRoot {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp");
        std::fs::create_dir_all(&base).expect("temp base");
        let path = base.join(format!(
            "worktree-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp dir");
        let root = TempRoot { path };
        run(&root.path, &["init", "-q"]).expect("init");
        run(&root.path, &["config", "user.name", "test"]).expect("name");
        run(&root.path, &["config", "user.email", "test@localhost"]).expect("email");
        std::fs::write(root.path.join("README.md"), "base\n").expect("readme");
        run(&root.path, &["add", "-A"]).expect("add");
        run(&root.path, &["commit", "-q", "-m", "base"]).expect("base commit");
        root
    }

    #[test]
    fn worktree_key_uses_ticket_or_effort_prefix() {
        assert_eq!(worktree_key("demo", "demo", "7").unwrap(), "7");
        assert_eq!(worktree_key("demo", "req-0001", "7").unwrap(), "req-0001-7");
    }

    #[test]
    fn worktree_prepare_commit_merge_and_cleanup() {
        let temp = temp_repo();
        let workspace = &temp;
        let base = current_branch(workspace).expect("branch");
        let info = prepare(workspace, "demo", "demo", "7").expect("prepare");
        assert!(info.path.is_dir());
        assert_eq!(info.branch, "ticket/7");
        assert!(std::fs::read_to_string(
            workspace.join(".git").join("info").join("exclude")
        )
        .expect("exclude")
        .contains(".worktrees/"));
        std::fs::write(info.path.join("ticket.txt"), "ticket 7\n").expect("write");
        assert_eq!(
            commit_worktree(&info.path, "feat: ticket 7")
                .expect("commit")
                .is_some(),
            true
        );
        let merged = merge_branch(workspace, &info.branch, &base, "7").expect("merge");
        assert_eq!(merged["merged"], json!(true));
        let cleanup =
            cleanup_if_safe(workspace, &info.path, &info.branch, &base).expect("cleanup");
        assert!(cleanup.removed);
        assert!(cleanup.branch_removed);
        assert!(!info.path.exists());
        assert!(workspace.join("ticket.txt").is_file());
    }

    #[test]
    fn merge_conflict_aborts_and_keeps_worktree() {
        let temp = temp_repo();
        let workspace = &temp;
        let base = current_branch(workspace).expect("branch");
        let info = prepare(workspace, "demo", "demo", "8").expect("prepare");
        std::fs::write(info.path.join("README.md"), "ticket\n").expect("write");
        commit_worktree(&info.path, "feat: ticket 8").expect("commit");
        std::fs::write(workspace.join("README.md"), "main\n").expect("main change");
        run(workspace, &["add", "-A"]).expect("add");
        run(workspace, &["commit", "-q", "-m", "main change"]).expect("commit");
        let error = merge_branch(workspace, &info.branch, &base, "8").expect_err("conflict");
        assert!(error.contains("worktree 与分支"));
        assert!(info.path.is_dir());
        assert!(worktree_clean(workspace).expect("clean main"));
        assert!(branch_exists(workspace, &info.branch).expect("branch"));
    }

    #[test]
    fn cleanup_keeps_dirty_or_unmerged_worktree() {
        let temp = temp_repo();
        let workspace = &temp;
        let base = current_branch(workspace).expect("branch");
        let info = prepare(workspace, "demo", "demo", "9").expect("prepare");
        std::fs::write(info.path.join("dirty.txt"), "dirty\n").expect("write");
        let dirty = cleanup_if_safe(workspace, &info.path, &info.branch, &base).expect("cleanup");
        assert!(!dirty.removed);
        assert_eq!(dirty.reason.as_deref(), Some("worktree_dirty"));
        commit_worktree(&info.path, "feat: ticket 9").expect("commit");
        let unmerged =
            cleanup_if_safe(workspace, &info.path, &info.branch, &base).expect("cleanup");
        assert!(!unmerged.removed);
        assert_eq!(unmerged.reason.as_deref(), Some("unmerged_commits"));
    }

    #[test]
    fn cleanup_removes_unregistered_orphan_directory_after_partial_remove() {
        let temp = temp_repo();
        let workspace = &temp;
        let base = current_branch(workspace).expect("branch");
        let info = prepare(workspace, "demo", "demo", "10").expect("prepare");
        std::fs::write(info.path.join("ticket.txt"), "ticket 10\n").expect("write");
        commit_worktree(&info.path, "feat: ticket 10").expect("commit");
        merge_branch(workspace, &info.branch, &base, "10").expect("merge");
        // 模拟 Windows 上 `git worktree remove` 已注销 worktree、但仍留下目录文件。
        std::fs::remove_file(info.path.join(".git")).expect("remove git link");
        run(workspace, &["worktree", "prune"]).expect("prune");
        assert!(info.path.is_dir());
        let cleanup =
            cleanup_if_safe(workspace, &info.path, &info.branch, &base).expect("cleanup orphan");
        assert!(cleanup.removed, "{cleanup:?}");
        assert!(cleanup.branch_removed, "{cleanup:?}");
        assert!(!info.path.exists());
        assert!(!branch_exists(workspace, &info.branch).expect("branch exists"));
    }

    #[test]
    fn cleanup_keeps_unmerged_orphan_directory_and_branch() {
        let temp = temp_repo();
        let workspace = &temp;
        let base = current_branch(workspace).expect("branch");
        let info = prepare(workspace, "demo", "demo", "11").expect("prepare");
        std::fs::write(info.path.join("ticket.txt"), "ticket 11\n").expect("write");
        commit_worktree(&info.path, "feat: ticket 11").expect("commit");
        std::fs::remove_file(info.path.join(".git")).expect("remove git link");
        run(workspace, &["worktree", "prune"]).expect("prune");
        let cleanup =
            cleanup_if_safe(workspace, &info.path, &info.branch, &base).expect("cleanup orphan");
        assert!(!cleanup.removed, "{cleanup:?}");
        assert_eq!(cleanup.reason.as_deref(), Some("unmerged_commits"));
        assert!(info.path.is_dir());
        assert!(branch_exists(workspace, &info.branch).expect("branch exists"));
    }

    #[test]
    fn cleanup_refuses_orphan_directory_outside_managed_root() {
        let temp = temp_repo();
        let workspace = &temp;
        let base = current_branch(workspace).expect("branch");
        let outside = workspace.join("not-a-managed-worktree");
        std::fs::create_dir_all(&outside).expect("outside dir");
        std::fs::write(outside.join("user.txt"), "keep\n").expect("user file");
        let error = cleanup_if_safe(workspace, &outside, "ticket/missing", &base)
            .expect_err("outside orphan must be refused");
        assert!(error.contains("不在受管"), "{error}");
        assert!(outside.join("user.txt").is_file());
    }
}
