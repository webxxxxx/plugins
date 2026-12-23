//! 本地 git 上下文适配器：探测仓库根、分支、worktree 与工作区状态，
//! 全部使用本机 git 本地命令，不访问远程；tracker 读写仍复用本地 Markdown 实现。

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::backend::BackendRequest as InnerRequest;
use crate::backend::{
    BackendRequest, CommentAdd, DocumentCreate, DocumentUpdate, IssueCreate, IssuePatch,
    IssueUpdate, TrackerBackend,
};
use crate::domain::{
    Capabilities, Comment, CommentList, GitContext, GitStatusEntry, GitWorktree, IssueDetail,
    IssueSummary, MapView, Snapshot, TrackerInit, TrackerInitResult,
};

pub struct LocalGitBackend {
    inner: Box<dyn TrackerBackend>,
    workspace: crate::workspace::Workspace,
}

pub fn open(request: &BackendRequest) -> Result<Box<dyn TrackerBackend>, String> {
    probe_git(&request.workspace)?;
    let inner_request = InnerRequest {
        workspace: request.workspace.clone(),
        tracker_root: request.tracker_root.clone(),
        read_only: request.read_only,
        config: request.config.clone(),
    };
    let inner = crate::local_markdown::open(&inner_request)
        .map_err(|error| format!("local-git 依赖本地 Markdown 后端失败：{error}"))?;
    Ok(Box::new(LocalGitBackend {
        inner,
        workspace: request.workspace.clone(),
    }))
}

/// 服务进程（例如 Windows LocalSystem）可能以不同账户访问仓库；
/// 仅对当前工作区及其祖先生成 safe.directory 覆盖，避免修改用户全局 git 配置。
pub(crate) fn safe_directory_settings(cwd: &Path) -> Vec<String> {
    let canonical = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    canonical
        .ancestors()
        .map(crate::workspace::display_path)
        .filter(|path| !path.is_empty())
        .map(|path| format!("safe.directory={path}"))
        .collect()
}

pub(crate) fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    for setting in safe_directory_settings(cwd) {
        command.arg("-c").arg(setting);
    }
    let output = command
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .map_err(|error| format!("无法执行 git：{error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git {} 失败", args.join(" "))
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn probe_git(workspace: &crate::workspace::Workspace) -> Result<GitContext, String> {
    let toplevel = run_git(workspace.root(), &["rev-parse", "--show-toplevel"])
        .map_err(|error| format!("当前工作区不是 git 仓库：{error}"))?
        .trim()
        .to_string();
    if toplevel.is_empty() {
        return Err("当前工作区不是 git 仓库".to_string());
    }
    let current_top = PathBuf::from(&toplevel)
        .canonicalize()
        .map_err(|error| format!("解析 git 仓库根失败：{error}"))?;
    let branch = run_git(workspace.root(), &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            run_git(workspace.root(), &["rev-parse", "--abbrev-ref", "HEAD"])
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty() && value != "HEAD")
        });
    let mut worktrees = Vec::new();
    if let Ok(text) = run_git(workspace.root(), &["worktree", "list", "--porcelain"]) {
        let mut path: Option<String> = None;
        let mut branch_name: Option<String> = None;
        let flush = |path: &mut Option<String>,
                     branch_name: &mut Option<String>,
                     worktrees: &mut Vec<GitWorktree>| {
            if let Some(path_value) = path.take() {
                let canonical = PathBuf::from(&path_value).canonicalize().ok();
                let current = canonical.as_ref().is_some_and(|p| p == &current_top);
                worktrees.push(GitWorktree {
                    path: crate::workspace::display_path(Path::new(&path_value)),
                    branch: branch_name.take(),
                    current,
                });
            } else {
                branch_name.take();
            }
        };
        for line in text.lines() {
            if line.trim().is_empty() {
                flush(&mut path, &mut branch_name, &mut worktrees);
                continue;
            }
            if let Some(value) = line.strip_prefix("worktree ") {
                flush(&mut path, &mut branch_name, &mut worktrees);
                path = Some(value.trim().to_string());
            } else if let Some(value) = line.strip_prefix("branch ") {
                branch_name = Some(
                    value
                        .trim()
                        .strip_prefix("refs/heads/")
                        .unwrap_or(value.trim())
                        .to_string(),
                );
            }
        }
        flush(&mut path, &mut branch_name, &mut worktrees);
    }
    let mut status = Vec::new();
    let mut status_truncated = false;
    if let Ok(text) = run_git(
        workspace.root(),
        &["status", "--porcelain=v1", "--untracked-files=all"],
    ) {
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if status.len() >= 200 {
                status_truncated = true;
                break;
            }
            let code = line.get(..2).unwrap_or("").trim().to_string();
            let path = line.get(3..).unwrap_or(line).trim().to_string();
            if path.is_empty() {
                continue;
            }
            status.push(GitStatusEntry { path, status: code });
        }
    }
    Ok(GitContext {
        repo_root: crate::workspace::display_path(&current_top),
        branch,
        worktrees,
        status,
        status_truncated,
    })
}

impl TrackerBackend for LocalGitBackend {
    fn id(&self) -> &'static str {
        "local-git"
    }

    fn workspace(&self) -> String {
        self.workspace.display()
    }

    fn capabilities(&self) -> Capabilities {
        let mut capabilities = self.inner.capabilities();
        capabilities.git = true;
        capabilities
    }

    fn snapshot(&self) -> Result<Snapshot, String> {
        let mut snapshot = self.inner.snapshot()?;
        snapshot.backend = self.id().to_string();
        snapshot.git = Some(probe_git(&self.workspace)?);
        snapshot.capabilities = self.capabilities();
        Ok(snapshot)
    }

    fn issue_detail(&self, id: &str) -> Result<IssueDetail, String> {
        self.inner.issue_detail(id)
    }

    fn map_tickets(&self, effort: &str) -> Result<MapView, String> {
        self.inner.map_tickets(effort)
    }

    fn issue_comments(&self, id: &str) -> Result<CommentList, String> {
        self.inner.issue_comments(id)
    }

    fn issue_create(&self, request: &IssueCreate) -> Result<IssueSummary, String> {
        self.inner.issue_create(request)
    }

    fn issue_update(&self, request: &IssueUpdate) -> Result<IssueDetail, String> {
        self.inner.issue_update(request)
    }

    fn comment_add(&self, request: &CommentAdd) -> Result<Comment, String> {
        self.inner.comment_add(request)
    }

    fn create_document(&self, request: &DocumentCreate) -> Result<crate::domain::Document, String> {
        self.inner.create_document(request)
    }

    fn update_document(&self, request: &DocumentUpdate) -> Result<crate::domain::Document, String> {
        self.inner.update_document(request)
    }

    fn issue_patch(&self, request: &IssuePatch) -> Result<IssueDetail, String> {
        self.inner.issue_patch(request)
    }

    fn initialize_tracker(&self, request: &TrackerInit) -> Result<TrackerInitResult, String> {
        self.inner.initialize_tracker(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::workspace::Workspace;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "deck-git-test-{name}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            fs::create_dir_all(&path).expect("temp root");
            Self { path }
        }
        fn write(&self, relative: &str, text: &str) {
            let target = self.path.join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).expect("parent");
            }
            fs::write(target, text).expect("write");
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn init_repo(root: &TempRoot) {
        run_git(&root.path, &["-c", "init.defaultBranch=main", "init", "-q"]).expect("init");
    }

    fn git_ok(root: &TempRoot, args: &[&str]) {
        run_git(&root.path, args).expect("git command");
    }

    #[test]
    fn probes_repo_branch_worktrees_and_untracked_then_tracked_markdown() {
        let root = TempRoot::new("repo");
        init_repo(&root);
        root.write(
            ".scratch/alpha/issues/01-one.md",
            "---\ntitle: 一\nstatus: open\n---\n\n正文\n",
        );
        let workspace = Workspace::open(&root.path.to_string_lossy()).expect("workspace");
        let request = BackendRequest {
            workspace: workspace.clone(),
            tracker_root: None,
            read_only: false,
            config: crate::config::Config::default(),
        };
        let backend = open(&request).expect("local-git");
        assert_eq!(backend.id(), "local-git");
        assert!(backend.capabilities().git);
        let snapshot = backend.snapshot().expect("snapshot");
        assert_eq!(snapshot.backend, "local-git");
        let git = snapshot.git.as_ref().expect("git context");
        assert_eq!(git.branch.as_deref(), Some("main"));
        assert!(git
            .status
            .iter()
            .any(|entry| entry.path.contains(".scratch/alpha/issues/01-one.md")));
        assert_eq!(snapshot.efforts.len(), 1);
        assert_eq!(snapshot.efforts[0].issues.len(), 1);

        git_ok(
            &root,
            &[
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=Test",
                "add",
                ".scratch",
            ],
        );
        git_ok(
            &root,
            &[
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=Test",
                "commit",
                "-q",
                "-m",
                "init tracker",
            ],
        );
        let snapshot = backend.snapshot().expect("tracked snapshot");
        let git = snapshot.git.as_ref().expect("git context");
        assert!(git.status.is_empty(), "{:?}", git.status);
        assert_eq!(snapshot.efforts[0].issues.len(), 1);

        let linked = root.path.join("linked-wt");
        let linked_text = linked.to_string_lossy().into_owned();
        git_ok(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "linked-branch",
                &linked_text,
                "HEAD",
            ],
        );
        let snapshot = backend.snapshot().expect("worktree snapshot");
        let git = snapshot.git.as_ref().expect("git context");
        assert!(git.worktrees.len() >= 2);
        assert!(git
            .worktrees
            .iter()
            .any(|worktree| worktree.branch.as_deref() == Some("linked-branch")));
        assert!(git.worktrees.iter().any(|worktree| worktree.current));
    }

    #[test]
    fn safe_directory_settings_cover_subdirectory_repo_root() {
        let root = TempRoot::new("safe-dir");
        init_repo(&root);
        let nested = root.path.join("nested");
        fs::create_dir_all(&nested).expect("nested");
        let root_display =
            crate::workspace::display_path(&root.path.canonicalize().expect("canonical root"));
        let nested_display =
            crate::workspace::display_path(&nested.canonicalize().expect("canonical nested"));
        let settings = safe_directory_settings(&nested);
        assert!(
            settings.contains(&format!("safe.directory={root_display}")),
            "{settings:?}"
        );
        assert!(
            settings.contains(&format!("safe.directory={nested_display}")),
            "{settings:?}"
        );
        let workspace = Workspace::open(&nested.to_string_lossy()).expect("nested workspace");
        let git = probe_git(&workspace).expect("git context from subdirectory");
        assert_eq!(git.repo_root, root_display);
    }

    #[test]
    fn non_git_workspace_errors_and_selection_works() {
        let root = TempRoot::new("plain");
        let workspace = Workspace::open(&root.path.to_string_lossy()).expect("workspace");
        let request = BackendRequest {
            workspace: workspace.clone(),
            tracker_root: None,
            read_only: false,
            config: crate::config::Config::default(),
        };
        let error = open(&request).err().expect("not git");
        assert!(error.contains("不是 git 仓库"), "{error}");
        let mut config = Config::default();
        config.backend = "local-git".into();
        config.workspace = Some(root.path.clone());
        let error = crate::backend::BackendRegistry::builtin()
            .select(&config, None)
            .err()
            .expect("not git backend");
        assert!(error.contains("不是 git 仓库"), "{error}");
    }
}
