use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    Core, CoreConfig, FinishReason, JobManager, JobSnapshot, Message, ModelError, ModelEvent,
    ModelProvider, ModelRequest, ModelStream, SessionAccess, SessionId, SessionOptions, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use tokio::time::sleep;

fn echo_command(message: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd".to_string(), "/C".to_string(), format!("echo {message}")]
    }
    #[cfg(unix)]
    {
        vec![
            "sh".to_string(),
            "-c".to_string(),
            format!("printf '{message}\\n'"),
        ]
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = message;
        Vec::new()
    }
}

fn long_command() -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            "cmd".to_string(),
            "/C".to_string(),
            "ping -n 30 127.0.0.1 >NUL".to_string(),
        ]
    }
    #[cfg(unix)]
    {
        vec!["sh".to_string(), "-c".to_string(), "sleep 30".to_string()]
    }
    #[cfg(not(any(windows, unix)))]
    {
        Vec::new()
    }
}

fn noisy_command() -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            "cmd".to_string(),
            "/C".to_string(),
            "for /L %i in (1,1,200) do @echo xxxxxxxxxx".to_string(),
        ]
    }
    #[cfg(unix)]
    {
        vec![
            "sh".to_string(),
            "-c".to_string(),
            "i=0; while [ $i -lt 200 ]; do echo xxxxxxxxxx; i=$((i+1)); done".to_string(),
        ]
    }
    #[cfg(not(any(windows, unix)))]
    {
        Vec::new()
    }
}

async fn wait_settled(manager: &JobManager, id: &str) -> JobSnapshot {
    for _ in 0..400 {
        let snapshot = manager.output(id).expect("job exists");
        if snapshot.status == "settled" {
            return snapshot;
        }
        sleep(Duration::from_millis(25)).await;
    }
    panic!("job did not settle: {id}");
}

#[tokio::test]
async fn background_job_runs_reports_output_and_cleans_up() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = JobManager::default();
    let started = manager
        .start(
            None,
            temp.path().to_path_buf(),
            temp.path().to_path_buf(),
            echo_command("background-ok"),
        )
        .await
        .expect("start job");
    assert!(started.id.starts_with("job-"));
    assert_eq!(started.status, "running");
    let settled = wait_settled(&manager, &started.id).await;
    assert_eq!(settled.exit_code, Some(0));
    let output = settled.output.unwrap_or_default();
    assert!(output.contains("background-ok"), "output={output:?}");
    assert!(!settled.stdout_truncated);
    assert!(manager.remove(&started.id).expect("remove"));
    assert!(!manager.remove(&started.id).expect("remove missing"));
}

#[tokio::test]
async fn change_subscription_reports_registration_and_removal() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = JobManager::default();
    let mut changes = manager.subscribe_changes();
    let session = SessionId::from(7);
    let started = manager
        .start(
            Some(session),
            temp.path().to_path_buf(),
            temp.path().to_path_buf(),
            echo_command("changed"),
        )
        .await
        .expect("start job");
    assert_eq!(
        changes.recv().await.expect("registration change"),
        Some(session)
    );
    let _ = wait_settled(&manager, &started.id).await;
    assert!(manager.remove(&started.id).expect("remove settled"));
    assert_eq!(
        changes.recv().await.expect("removal change"),
        Some(session)
    );
}

#[tokio::test]
async fn change_subscription_reports_capacity_eviction() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = JobManager::new(1, 64);
    let mut changes = manager.subscribe_changes();
    let first_session = SessionId::from(1);
    let first = manager
        .start(
            Some(first_session),
            temp.path().to_path_buf(),
            temp.path().to_path_buf(),
            echo_command("first"),
        )
        .await
        .expect("start first");
    assert_eq!(
        changes.recv().await.expect("first registration"),
        Some(first_session)
    );
    let _ = wait_settled(&manager, &first.id).await;
    let second_session = SessionId::from(2);
    let _second = manager
        .start(
            Some(second_session),
            temp.path().to_path_buf(),
            temp.path().to_path_buf(),
            echo_command("second"),
        )
        .await
        .expect("start second");
    let mut seen = Vec::new();
    for _ in 0..2 {
        seen.push(changes.recv().await.expect("capacity change"));
    }
    assert!(seen.contains(&Some(first_session)), "eviction: {seen:?}");
    assert!(
        seen.contains(&Some(second_session)),
        "registration: {seen:?}"
    );
}

#[tokio::test]
async fn background_job_can_be_killed_and_removed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = JobManager::default();
    let started = manager
        .start(
            None,
            temp.path().to_path_buf(),
            temp.path().to_path_buf(),
            long_command(),
        )
        .await
        .expect("start long job");
    let list = manager.list();
    assert!(list.iter().any(|job| job.id == started.id && job.status == "running"));
    let killed = manager.kill(&started.id).expect("kill").expect("job");
    assert!(matches!(killed.status.as_str(), "stopping" | "settled"));
    let _ = wait_settled(&manager, &started.id).await;
    assert!(manager.remove(&started.id).expect("remove settled"));
    assert!(manager.list().is_empty());
}

#[tokio::test]
async fn background_job_output_is_bounded_and_truncated() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = JobManager::new(4, 64);
    let started = manager
        .start(
            None,
            temp.path().to_path_buf(),
            temp.path().to_path_buf(),
            noisy_command(),
        )
        .await
        .expect("start noisy job");
    let settled = wait_settled(&manager, &started.id).await;
    assert!(settled.stdout_truncated);
    let output = settled.output.unwrap_or_default();
    assert!(output.len() < 256, "output too large: {}", output.len());
    assert!(output.contains("[输出已截断]"));
}


struct ToolRecorder {
    tools: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl ModelProvider for ToolRecorder {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        *self.tools.lock().expect("tools lock") =
            request.tools.iter().map(|tool| tool.name.clone()).collect();
        let usage = Usage::new(1, 1);
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("ok"),
                usage: Some(usage),
            },
        ])))
    }
}

#[tokio::test]
async fn jobs_tool_is_registered_for_model_requests() {
    let tools = Arc::new(Mutex::new(Vec::new()));
    let provider: Arc<dyn ModelProvider> = Arc::new(ToolRecorder {
        tools: Arc::clone(&tools),
    });
    let temp = tempfile::tempdir().expect("tempdir");
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path()));
    let session = core
        .open_session(SessionOptions::new(
            temp.path().to_path_buf(),
            SessionAccess::ReadWrite,
        ))
        .await
        .expect("open session");
    let _ = session.run("hi").await.expect("run").collect::<Vec<_>>().await;
    assert!(tools
        .lock()
        .expect("tools lock")
        .iter()
        .any(|name| name == "jobs"));
}

#[tokio::test]
async fn jobs_are_isolated_by_session_persisted_and_notify() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path().join("jobs");
    let manager = JobManager::with_persistence(dir.clone());
    let mut receiver = manager.subscribe();
    let session = SessionId::from(7);
    let other = SessionId::from(8);
    let started = manager
        .start(
            Some(session),
            temp.path().to_path_buf(),
            temp.path().to_path_buf(),
            echo_command("persist-ok"),
        )
        .await
        .expect("start job");
    assert!(manager.list_for(Some(other)).is_empty());
    let settled = wait_settled(&manager, &started.id).await;
    assert_eq!(settled.exit_code, Some(0));
    let notified = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
        .await
        .expect("settled notification")
        .expect("job snapshot");
    assert_eq!(notified.id, started.id);
    assert!(manager.output_for(Some(other), &started.id).is_none());
    assert!(manager
        .kill_for(Some(other), &started.id)
        .expect("kill other")
        .is_none());
    let reloaded = JobManager::with_persistence(dir);
    let jobs = reloaded.list_for(Some(session));
    assert!(jobs
        .iter()
        .any(|job| job.id == started.id && job.status == "settled"));
    assert!(reloaded.list_for(Some(other)).is_empty());
}
