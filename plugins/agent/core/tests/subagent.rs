use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    AgentEvent, Core, CoreConfig, CoreError, FinishReason, Message, ModelError, ModelEvent,
    ModelProvider, ModelRequest, ModelStream, Role, SessionAccess, SessionOptions, SubagentSpec,
    Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};

struct RecordingProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait]
impl ModelProvider for RecordingProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let usage = Usage::new(1, 1);
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::TextDelta("reply".to_string()),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("reply"),
                usage: Some(usage),
            },
        ])))
    }
}

struct BarrierProvider {
    barrier: Arc<tokio::sync::Barrier>,
    reply: String,
}

#[async_trait]
impl ModelProvider for BarrierProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.barrier.wait().await;
        let usage = Usage::new(1, 1);
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(self.reply.clone()),
                usage: Some(usage),
            },
        ])))
    }
}

struct GateProvider {
    entered: Arc<tokio::sync::Barrier>,
    release: Arc<tokio::sync::Barrier>,
}

#[async_trait]
impl ModelProvider for GateProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.entered.wait().await;
        self.release.wait().await;
        let usage = Usage::new(1, 1);
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("done"),
                usage: Some(usage),
            },
        ])))
    }
}

fn config(provider: Arc<dyn ModelProvider>, data_dir: &Path) -> CoreConfig {
    let config = CoreConfig::new(provider).with_data_dir(data_dir);
    match data_dir.parent() {
        Some(root) => config.with_workspace_root(root),
        None => config,
    }
}

fn create_dir(path: &Path) {
    std::fs::create_dir_all(path).expect("create test directory");
}

async fn wait_barrier(barrier: &tokio::sync::Barrier) {
    tokio::time::timeout(Duration::from_secs(3), barrier.wait())
        .await
        .expect("timed out waiting for barrier");
}

fn run_git(cwd: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn add_worktree(repo: &Path, worktree: &Path) {
    run_git(
        repo,
        &[
            "worktree",
            "add",
            "--detach",
            worktree.to_str().expect("worktree path utf-8"),
        ],
    );
}

fn init_repo_with_worktree(root: &Path) -> (PathBuf, PathBuf) {
    let repo = root.join("repo");
    create_dir(&repo);
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.name", "Agent Core Test"]);
    run_git(
        &repo,
        &["config", "user.email", "agent-core@example.invalid"],
    );
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "fixture\n").expect("write fixture");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "init"]);
    let worktree = root.join("worktree");
    add_worktree(&repo, &worktree);
    (repo, worktree)
}

#[tokio::test]
async fn read_subagent_workspace_outside_allowed_roots_is_rejected() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let outside_temp = tempfile::tempdir().expect("outside tempdir");
    let outside = outside_temp.path().join("outside");
    create_dir(&outside);
    let provider = Arc::new(RecordingProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
    });
    let core = Core::new(config(provider, &temp.path().join("data")));
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open parent");
    let result = parent
        .spawn_subagent(SubagentSpec {
            prompt: "read outside".to_string(),
            access: SessionAccess::ReadOnly,
            workspace: Some(outside),
        })
        .await;
    assert!(
        matches!(result, Err(CoreError::WorkspaceUnavailable(_))),
        "read 子代理不应接受允许根之外的 workspace"
    );
    parent.close();
}

#[tokio::test]
async fn write_subagent_workspace_outside_allowed_roots_is_rejected() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let outside_temp = tempfile::tempdir().expect("outside tempdir");
    let outside = outside_temp.path().join("worktree");
    create_dir(&outside);
    let provider = Arc::new(RecordingProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
    });
    let core = Core::new(config(provider, &temp.path().join("data")));
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let result = parent
        .spawn_subagent(SubagentSpec::write("write outside", &outside))
        .await;
    assert!(
        matches!(result, Err(CoreError::WorkspaceUnavailable(_))),
        "write 子代理不应接受允许根之外的 workspace"
    );
    parent.close();
}

#[tokio::test]
async fn subagent_has_independent_context_and_returns_events() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(RecordingProvider {
        requests: Arc::clone(&requests),
    });
    let core = Core::new(config(provider, &temp.path().join("data")));
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open parent");
    let _: Vec<AgentEvent> = parent
        .run("parent-prompt")
        .await
        .expect("parent run")
        .collect()
        .await;

    let handle = parent
        .spawn_subagent(SubagentSpec::read("child-prompt"))
        .await
        .expect("spawn subagent");
    let result = handle.wait().await.expect("wait subagent");

    assert_eq!(result.output, "reply");
    assert_eq!(result.workspace, workspace);
    assert_eq!(result.access, SessionAccess::ReadOnly);
    assert_eq!(result.usage, Usage::new(1, 1));
    assert!(result
        .events
        .iter()
        .any(|event| matches!(event, AgentEvent::TurnFinished { .. })));

    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].messages.last(),
        Some(&Message::user("parent-prompt"))
    );
    assert_eq!(
        requests[1].messages.last(),
        Some(&Message::user("child-prompt"))
    );
    assert!(requests[0]
        .messages
        .iter()
        .any(|message| message.role == Role::System));
    assert!(requests[1]
        .messages
        .iter()
        .any(|message| message.role == Role::System));
    parent.close();
}

#[tokio::test]
async fn read_subagents_run_in_parallel_and_do_not_count_toward_max_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let provider = Arc::new(BarrierProvider {
        barrier: Arc::clone(&barrier),
        reply: "parallel-ok".to_string(),
    });
    let core = Core::new(
        config(provider, &temp.path().join("data"))
            .with_max_sessions(1)
            .with_max_subagents(2),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("parent fills top-level quota");
    let first = parent
        .spawn_subagent(SubagentSpec::read("first"))
        .await
        .expect("first read subagent");
    let second = parent
        .spawn_subagent(SubagentSpec::read("second"))
        .await
        .expect("second read subagent");
    let (first, second) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(first.wait(), second.wait())
    })
    .await
    .expect("read subagents must run in parallel");
    let first = first.expect("first result");
    let second = second.expect("second result");
    assert_eq!(first.output, "parallel-ok");
    assert_eq!(second.output, "parallel-ok");
    assert_eq!(first.workspace, workspace);
    assert_eq!(second.workspace, workspace);
    parent.close();
}

#[tokio::test]
async fn open_subagent_ids_tracks_running_child_and_clears_after_finish() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let entered = Arc::new(tokio::sync::Barrier::new(2));
    let release = Arc::new(tokio::sync::Barrier::new(2));
    let provider = Arc::new(GateProvider {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let core = Core::new(config(provider, &temp.path().join("data")).with_max_subagents(2));
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("parent");
    assert!(core.open_subagent_ids().is_empty());
    let handle = parent
        .spawn_subagent(SubagentSpec::read("tracked"))
        .await
        .expect("spawn");
    let child_id = handle.session_id();
    wait_barrier(&entered).await;
    assert!(
        core.open_subagent_ids().contains(&child_id),
        "running child must be listed"
    );
    wait_barrier(&release).await;
    let result = handle.wait().await.expect("wait");
    assert_eq!(result.output, "done");
    assert!(
        !core.open_subagent_ids().contains(&child_id),
        "closed child must leave the live set"
    );
    parent.close();
}

#[tokio::test]
async fn subagent_concurrency_limit_is_independent_of_top_level_limit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let entered = Arc::new(tokio::sync::Barrier::new(2));
    let release = Arc::new(tokio::sync::Barrier::new(2));
    let provider = Arc::new(GateProvider {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let core = Core::new(
        config(provider, &temp.path().join("data"))
            .with_max_sessions(1)
            .with_max_subagents(1),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("parent");
    let first = parent
        .spawn_subagent(SubagentSpec::read("first"))
        .await
        .expect("first subagent");
    wait_barrier(&entered).await;
    let second = parent.spawn_subagent(SubagentSpec::read("second")).await;
    assert!(matches!(second, Err(CoreError::TooManySubagents)));
    wait_barrier(&release).await;
    let result = first.wait().await.expect("first result");
    assert_eq!(result.output, "done");
    parent.close();
}

struct HangingProvider;

#[async_trait]
impl ModelProvider for HangingProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        Ok(Box::pin(stream::pending::<ModelEvent>()))
    }
}

#[tokio::test]
async fn subagent_handle_cancel_and_session_id() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let provider = Arc::new(HangingProvider);
    let core = Core::new(config(provider, &temp.path().join("data")));
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open parent");
    let handle = parent
        .spawn_subagent(SubagentSpec::read("hang"))
        .await
        .expect("spawn subagent");
    assert_ne!(handle.session_id(), parent.id());
    tokio::time::sleep(Duration::from_millis(50)).await;
    handle.cancel();
    let result = tokio::time::timeout(Duration::from_secs(3), handle.wait())
        .await
        .expect("cancel must not hang")
        .expect("subagent result");
    assert!(result
        .events
        .iter()
        .any(|event| matches!(event, AgentEvent::Cancelled { .. })));
    assert!(result.events.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::Cancelled,
            ..
        }
    )));
    parent.close();
}

#[tokio::test]
async fn write_subagents_run_in_parallel_on_distinct_worktrees() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (repo, first_worktree) = init_repo_with_worktree(temp.path());
    let second_worktree = temp.path().join("worktree-b");
    add_worktree(&repo, &second_worktree);
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let provider = Arc::new(BarrierProvider {
        barrier: Arc::clone(&barrier),
        reply: "write-parallel".to_string(),
    });
    let core = Core::new(
        config(provider, &temp.path().join("data"))
            .with_max_sessions(1)
            .with_max_subagents(2),
    );
    let parent = core
        .open_session(SessionOptions::new(&repo, SessionAccess::ReadOnly))
        .await
        .expect("parent");
    let first = parent
        .spawn_subagent(SubagentSpec::write("one", &first_worktree))
        .await
        .expect("first write subagent");
    let second = parent
        .spawn_subagent(SubagentSpec::write("two", &second_worktree))
        .await
        .expect("second write subagent");
    let (first, second) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(first.wait(), second.wait())
    })
    .await
    .expect("两个写子代理应在不同 worktree 上并行");
    let first = first.expect("first result");
    let second = second.expect("second result");
    assert_eq!(first.output, "write-parallel");
    assert_eq!(second.output, "write-parallel");
    assert_eq!(first.workspace, first_worktree);
    assert_eq!(second.workspace, second_worktree);
    parent.close();
}

#[tokio::test]
async fn write_subagent_requires_independent_worktree_and_holds_lease() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (repo, worktree) = init_repo_with_worktree(temp.path());
    assert!(
        worktree.join(".git").exists(),
        "fixture 必须是真实 git worktree"
    );
    let entered = Arc::new(tokio::sync::Barrier::new(2));
    let release = Arc::new(tokio::sync::Barrier::new(2));
    let provider = Arc::new(GateProvider {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let core = Core::new(config(provider, &temp.path().join("data")).with_max_sessions(0));
    let parent = core
        .open_session(SessionOptions::new(&repo, SessionAccess::ReadWrite))
        .await
        .expect("parent write session");

    let missing = parent
        .spawn_subagent(SubagentSpec {
            prompt: "write".to_string(),
            access: SessionAccess::ReadWrite,
            workspace: None,
        })
        .await;
    assert!(matches!(missing, Err(CoreError::SubagentWorkspaceRequired)));
    let same_workspace = parent
        .spawn_subagent(SubagentSpec::write("write", &repo))
        .await;
    assert!(matches!(same_workspace, Err(CoreError::WorkspaceBusy)));

    let nested = repo.join("nested");
    create_dir(&nested);
    let nested_workspace = parent
        .spawn_subagent(SubagentSpec::write("write", &nested))
        .await;
    assert!(matches!(nested_workspace, Err(CoreError::WorkspaceBusy)));

    let handle = parent
        .spawn_subagent(SubagentSpec::write("write", &worktree))
        .await
        .expect("write subagent on independent worktree");
    wait_barrier(&entered).await;
    let conflict = core
        .open_session(SessionOptions::new(&worktree, SessionAccess::ReadWrite))
        .await;
    assert!(matches!(conflict, Err(CoreError::WorkspaceBusy)));
    let second_writer = parent
        .spawn_subagent(SubagentSpec::write("second", &worktree))
        .await;
    assert!(matches!(second_writer, Err(CoreError::WorkspaceBusy)));

    wait_barrier(&release).await;
    let result = handle.wait().await.expect("wait write subagent");
    assert_eq!(result.output, "done");
    assert_eq!(result.workspace, worktree);
    assert_eq!(result.access, SessionAccess::ReadWrite);
    let reopened = core
        .open_session(SessionOptions::new(&worktree, SessionAccess::ReadWrite))
        .await
        .expect("subagent 完成后应释放 lease");
    reopened.close();
    parent.close();
}
