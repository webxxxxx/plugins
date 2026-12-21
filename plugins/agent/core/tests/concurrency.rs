use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_core::{
    AgentEvent, Core, CoreConfig, CoreError, FinishReason, Message, ModelError, ModelEvent,
    ModelProvider, ModelRequest, ModelStream, SessionAccess, SessionOptions,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};

struct ImmediateProvider;

#[async_trait]
impl ModelProvider for ImmediateProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::TextDelta("ok".to_string()),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("ok"),
                usage: None,
            },
        ])))
    }
}

struct BarrierProvider {
    barrier: Arc<tokio::sync::Barrier>,
}

#[async_trait]
impl ModelProvider for BarrierProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.barrier.wait().await;
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("ok"),
                usage: None,
            },
        ])))
    }
}

struct HangingProvider;

#[async_trait]
impl ModelProvider for HangingProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        let prefix = vec![
            ModelEvent::Started,
            ModelEvent::TextDelta("partial".to_string()),
        ];
        Ok(Box::pin(stream::iter(prefix).chain(stream::pending())))
    }
}

fn create_dir(path: &Path) {
    std::fs::create_dir_all(path).expect("create test workspace");
}

fn test_config(provider: impl ModelProvider + 'static, data_dir: &Path) -> CoreConfig {
    CoreConfig::new(Arc::new(provider)).with_data_dir(data_dir)
}

async fn open_write(core: &Core, workspace: &Path) -> Result<agent_core::Session, CoreError> {
    core.open_session(SessionOptions::new(workspace, SessionAccess::ReadWrite))
        .await
}

#[tokio::test]
async fn different_workspaces_run_concurrently() {
    let temp = tempfile::tempdir().expect("tempdir");
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    create_dir(&first);
    create_dir(&second);
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let core = Core::new(
        CoreConfig::new(Arc::new(BarrierProvider {
            barrier: Arc::clone(&barrier),
        }))
        .with_data_dir(temp.path().join("data")),
    );
    let session_a = open_write(&core, &first).await.expect("open first");
    let session_b = open_write(&core, &second).await.expect("open second");
    assert_ne!(session_a.id(), session_b.id());

    let run_a = session_a.run("a").await.expect("run a");
    let run_b = session_b.run("b").await.expect("run b");
    let (events_a, events_b) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(run_a.collect::<Vec<_>>(), run_b.collect::<Vec<_>>())
    })
    .await
    .expect("不同 workspace 的会话应当并行到达 barrier");
    assert!(events_a
        .iter()
        .any(|event| matches!(event, AgentEvent::TurnFinished { .. })));
    assert!(events_b
        .iter()
        .any(|event| matches!(event, AgentEvent::TurnFinished { .. })));
    session_a.close();
    session_b.close();
}

#[tokio::test]
async fn shared_workspace_allows_multiple_writer_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("ws");
    create_dir(&root);
    let core = Core::new(
        test_config(ImmediateProvider, &temp.path().join("data"))
            .with_max_sessions(0)
            .with_shared_workspace(true),
    );
    let first = open_write(&core, &root).await.expect("first writer");
    let second = open_write(&core, &root).await.expect("second writer");
    assert_ne!(first.id(), second.id());
    first.close();
    second.close();
}

#[tokio::test]
async fn workspace_writer_lease_conflicts_by_root_and_overlap() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("ws-root");
    let nested = root.join("sub");
    let other = temp.path().join("other");
    create_dir(&nested);
    create_dir(&other);
    let core =
        Core::new(test_config(ImmediateProvider, &temp.path().join("data")).with_max_sessions(0));

    let writer = open_write(&core, &root).await.expect("open writer");
    let busy = tokio::time::timeout(Duration::from_millis(300), open_write(&core, &root))
        .await
        .expect("busy 必须立即返回，不能排队");
    assert!(matches!(busy, Err(CoreError::WorkspaceBusy)));
    let busy_nested = tokio::time::timeout(Duration::from_millis(300), open_write(&core, &nested))
        .await
        .expect("子目录冲突必须立即返回");
    assert!(matches!(busy_nested, Err(CoreError::WorkspaceBusy)));

    let read_root = core
        .open_session(SessionOptions::new(&root, SessionAccess::ReadOnly))
        .await
        .expect("读会话不持有 lease");
    let read_nested = core
        .open_session(SessionOptions::new(&nested, SessionAccess::ReadOnly))
        .await
        .expect("读会话可共存");
    let other_writer = open_write(&core, &other)
        .await
        .expect("不同 workspace 的写会话可并行");

    writer.close();
    let writer_nested = open_write(&core, &nested).await.expect("close 释放 lease");
    drop(writer_nested);
    let writer_root_again = open_write(&core, &root).await.expect("drop 释放 lease");
    writer_root_again.cancel();
    assert!(writer_root_again.is_closed());

    let ancestor_root = temp.path().join("ancestor-root");
    let ancestor_child = ancestor_root.join("child");
    create_dir(&ancestor_child);
    let ancestor = open_write(&core, &ancestor_root)
        .await
        .expect("open ancestor root");
    let busy_child = tokio::time::timeout(
        Duration::from_millis(300),
        open_write(&core, &ancestor_child),
    )
    .await
    .expect("祖先 lease 必须立即拦截子目录");
    assert!(matches!(busy_child, Err(CoreError::WorkspaceBusy)));
    drop(ancestor);
    let after_ancestor_drop = open_write(&core, &ancestor_child)
        .await
        .expect("祖先 drop 释放 lease");

    assert_eq!(read_root.access(), SessionAccess::ReadOnly);
    assert_ne!(read_root.id(), other_writer.id());
    after_ancestor_drop.close();
    other_writer.close();
    read_root.close();
    read_nested.close();
}

#[tokio::test]
async fn max_sessions_counts_read_only_and_frees_on_close_drop_cancel() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("ws");
    create_dir(&workspace);
    let core = Core::new(test_config(ImmediateProvider, &temp.path().join("data")));

    let mut sessions = Vec::new();
    for _ in 0..4 {
        sessions.push(
            core.open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
                .await
                .expect("top-level session within default limit"),
        );
    }
    let rejected = tokio::time::timeout(
        Duration::from_millis(300),
        core.open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly)),
    )
    .await
    .expect("超限必须立即返回");
    assert!(matches!(rejected, Err(CoreError::TooManySessions)));

    sessions[0].close();
    sessions.push(
        core.open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
            .await
            .expect("close 释放配额"),
    );
    drop(sessions.remove(1));
    sessions.push(
        core.open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
            .await
            .expect("drop 释放配额"),
    );
    sessions[1].cancel();
    sessions.push(
        core.open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
            .await
            .expect("cancel 释放配额"),
    );
    assert!(matches!(
        core.open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
            .await,
        Err(CoreError::TooManySessions)
    ));

    let unlimited = Core::new(
        test_config(ImmediateProvider, &temp.path().join("unlimited")).with_max_sessions(0),
    );
    let mut infinite_sessions = Vec::new();
    for _ in 0..8 {
        infinite_sessions.push(
            unlimited
                .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
                .await
                .expect("max_sessions=0 表示无限"),
        );
    }
    for session in infinite_sessions {
        session.close();
    }
    for session in sessions {
        session.close();
    }
}

#[tokio::test]
async fn duplicate_resume_of_open_session_is_rejected_without_leaking_quota() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("ws");
    create_dir(&workspace);
    let core =
        Core::new(test_config(ImmediateProvider, &temp.path().join("data")).with_max_sessions(2));
    let original = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open original");
    let session_id = original.id();
    original.close();
    drop(original);

    let first = core.resume_session(session_id).await.expect("first resume");
    let rejected = core.resume_session(session_id).await;
    assert!(
        matches!(
            rejected,
            Err(CoreError::SessionStore(
                agent_core::SessionStoreError::SessionExists(id)
            )) if id == session_id
        ),
        "同一会话已有句柄时再次 resume 必须拒绝"
    );
    first.close();
    let second = core
        .resume_session(session_id)
        .await
        .expect("closing handle allows resume again");
    let third = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("closing one handle frees one quota slot");
    let rejected = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await;
    assert!(matches!(rejected, Err(CoreError::TooManySessions)));

    drop(core);
    assert!(second.is_closed(), "Core drop 应关闭第二个 resume 句柄");
    assert!(third.is_closed(), "Core drop 应关闭其他会话");
}

#[tokio::test]
async fn dropping_session_or_core_cancels_active_runs_and_releases_leases() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("ws");
    let workspace_b = temp.path().join("ws-b");
    create_dir(&workspace);
    create_dir(&workspace_b);

    let core = Core::new(
        CoreConfig::new(Arc::new(HangingProvider))
            .with_data_dir(temp.path().join("data"))
            .with_max_sessions(0),
    );
    let session = open_write(&core, &workspace).await.expect("open session");
    let mut run = session.run("hang").await.expect("run session");
    while let Some(event) = tokio::time::timeout(Duration::from_secs(1), run.next())
        .await
        .expect("等待 delta 超时")
    {
        if matches!(event, AgentEvent::Model(ModelEvent::TextDelta(_))) {
            break;
        }
    }
    drop(session);
    let rest: Vec<AgentEvent> = tokio::time::timeout(Duration::from_secs(1), run.collect())
        .await
        .expect("session drop 后应取消运行");
    assert!(rest
        .iter()
        .any(|event| matches!(event, AgentEvent::Cancelled { .. })));
    assert!(rest.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::Cancelled,
            ..
        }
    )));

    let writer = open_write(&core, &workspace)
        .await
        .expect("session drop 应释放 lease");
    let session_for_core_drop = open_write(&core, &workspace_b)
        .await
        .expect("open second workspace session");
    let mut run = session_for_core_drop
        .run("hang")
        .await
        .expect("run session before core drop");
    while let Some(event) = tokio::time::timeout(Duration::from_secs(1), run.next())
        .await
        .expect("等待 delta 超时")
    {
        if matches!(event, AgentEvent::Model(ModelEvent::TextDelta(_))) {
            break;
        }
    }
    drop(core);
    assert!(writer.is_closed(), "Core drop 应关闭所有会话");
    assert!(
        session_for_core_drop.is_closed(),
        "Core drop 应关闭所有会话"
    );
    let rest: Vec<AgentEvent> = tokio::time::timeout(Duration::from_secs(1), run.collect())
        .await
        .expect("Core drop 后应取消运行");
    assert!(rest
        .iter()
        .any(|event| matches!(event, AgentEvent::Cancelled { .. })));
    assert!(rest.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::Cancelled,
            ..
        }
    )));
    assert!(matches!(
        session_for_core_drop.run("again").await,
        Err(CoreError::SessionClosed)
    ));
}
