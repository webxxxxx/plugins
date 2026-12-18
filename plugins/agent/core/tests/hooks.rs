use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_core::{
    ApprovalDecision, ApprovalHandler, ApprovalRequest, Core, CoreConfig, CoreError, HookEvent,
    HookSpec, ModelError, ModelProvider, ModelRequest, ModelStream, Session, SessionAccess,
    SessionOptions,
};
use async_trait::async_trait;

struct UnusedProvider;

#[async_trait]
impl ModelProvider for UnusedProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        Err(ModelError::Provider("unused".to_string()))
    }
}

struct RecordingApproval {
    decision: ApprovalDecision,
    requests: Arc<Mutex<Vec<ApprovalRequest>>>,
}

#[async_trait]
impl ApprovalHandler for RecordingApproval {
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        self.requests
            .lock()
            .expect("approval requests lock")
            .push(request);
        self.decision
    }
}

fn create_dir(path: &Path) {
    std::fs::create_dir_all(path).expect("create workspace");
}

async fn open_session(
    temp: &Path,
    workspace: &Path,
    decision: ApprovalDecision,
    requests: Arc<Mutex<Vec<ApprovalRequest>>>,
) -> (Core, Session) {
    let core = Core::new(
        CoreConfig::new(Arc::new(UnusedProvider))
            .with_data_dir(temp.join("data"))
            .with_approval_handler(Arc::new(RecordingApproval { decision, requests })),
    );
    let session = core
        .open_session(SessionOptions::new(workspace, SessionAccess::ReadWrite))
        .await
        .expect("open session");
    (core, session)
}

#[cfg(windows)]
fn marker_script(workspace: &Path, marker: &str) -> Vec<String> {
    std::fs::write(
        workspace.join("marker.cmd"),
        format!("@echo off\r\necho ran > {marker}\r\necho done\r\n"),
    )
    .expect("write marker script");
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        "marker.cmd".to_string(),
    ]
}

#[cfg(unix)]
fn marker_script(workspace: &Path, marker: &str) -> Vec<String> {
    std::fs::write(
        workspace.join("marker.sh"),
        format!("#!/bin/sh\necho ran > {marker}\necho done\n"),
    )
    .expect("write marker script");
    vec!["sh".to_string(), "marker.sh".to_string()]
}

#[cfg(windows)]
fn input_script(workspace: &Path) -> Vec<String> {
    std::fs::write(
        workspace.join("input.cmd"),
        "@echo off\r\nset /p line=\r\necho input:%line%\r\n",
    )
    .expect("write input script");
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        "input.cmd".to_string(),
    ]
}

#[cfg(unix)]
fn input_script(workspace: &Path) -> Vec<String> {
    std::fs::write(
        workspace.join("input.sh"),
        "#!/bin/sh\nprintf 'input:'\ncat\n",
    )
    .expect("write input script");
    vec!["sh".to_string(), "input.sh".to_string()]
}

#[cfg(windows)]
fn long_argv() -> Vec<String> {
    vec![
        "ping".to_string(),
        "-n".to_string(),
        "6".to_string(),
        "127.0.0.1".to_string(),
    ]
}

#[cfg(unix)]
fn long_argv() -> Vec<String> {
    vec!["sleep".to_string(), "5".to_string()]
}

#[cfg(windows)]
fn exit_argv(code: i32) -> Vec<String> {
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        format!("exit {code}"),
    ]
}

#[cfg(unix)]
fn exit_argv(code: i32) -> Vec<String> {
    vec!["sh".to_string(), "-c".to_string(), format!("exit {code}")]
}

#[tokio::test]
async fn approved_hook_and_script_run_with_input_and_events() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (_core, session) = open_session(
        temp.path(),
        &workspace,
        ApprovalDecision::Approve,
        Arc::clone(&requests),
    )
    .await;

    let argv = marker_script(&workspace, "marker.txt");
    let result = session
        .run_hook(HookSpec::new("pre_tool_use", argv))
        .await
        .expect("approved hook");
    assert!(!result.is_error);
    assert_eq!(result.exit_code, Some(0));
    assert!(result.output.contains("done"));
    assert!(result
        .events
        .iter()
        .any(|event| matches!(event, HookEvent::Started { .. })));
    assert!(result
        .events
        .iter()
        .any(|event| matches!(event, HookEvent::Approved { .. })));
    assert!(result
        .events
        .iter()
        .any(|event| matches!(event, HookEvent::Finished { .. })));
    assert!(workspace.join("marker.txt").exists());

    {
        let requests = requests.lock().expect("approval requests lock");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].tool_name, "hook:pre_tool_use");
        assert!(requests[0].requires_write);
        assert_eq!(requests[0].arguments["kind"], "hook");
        assert_eq!(requests[0].arguments["name"], "pre_tool_use");
    }

    let argv = input_script(&workspace);
    let script = HookSpec::new("echo-script", argv).with_input("payload\n");
    let result = session.run_script(script).await.expect("approved script");
    assert!(!result.is_error);
    assert!(result.output.contains("input:payload"));
    let requests = requests.lock().expect("approval requests lock");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].tool_name, "script:echo-script");
    assert_eq!(requests[1].arguments["input"], "payload\n");
    session.close();
}

#[tokio::test]
async fn denied_hook_is_not_executed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (_core, session) = open_session(
        temp.path(),
        &workspace,
        ApprovalDecision::Deny,
        Arc::clone(&requests),
    )
    .await;
    let argv = marker_script(&workspace, "marker.txt");
    let error = session
        .run_hook(HookSpec::new("pre_tool_use", argv))
        .await
        .expect_err("denied hook must fail");
    assert!(matches!(
        error,
        CoreError::ApprovalDenied { ref tool_name, .. } if tool_name == "hook:pre_tool_use"
    ));
    assert!(!workspace.join("marker.txt").exists());
    assert_eq!(requests.lock().expect("approval requests lock").len(), 1);
    session.close();
}

#[tokio::test]
async fn hook_without_approval_handler_is_not_executed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let core = Core::new(
        CoreConfig::new(Arc::new(UnusedProvider)).with_data_dir(temp.path().join("data")),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let argv = marker_script(&workspace, "marker.txt");
    let error = session
        .run_hook(HookSpec::new("pre_tool_use", argv))
        .await
        .expect_err("missing handler must reject hook");
    assert!(matches!(error, CoreError::ApprovalHandlerMissing));
    assert!(!workspace.join("marker.txt").exists());
    session.close();
}

#[tokio::test]
async fn hook_timeout_is_reported_promptly() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (_core, session) =
        open_session(temp.path(), &workspace, ApprovalDecision::Approve, requests).await;
    let hook = HookSpec::new("slow", long_argv()).with_timeout(Duration::from_millis(150));
    let started = Instant::now();
    let error = session
        .run_hook(hook)
        .await
        .expect_err("hook should time out");
    assert!(matches!(error, CoreError::HookTimedOut(name) if name == "slow"));
    assert!(started.elapsed() < Duration::from_secs(2));
    session.close();
}

#[tokio::test]
async fn hook_cancel_is_reported() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(Arc::new(UnusedProvider))
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(RecordingApproval {
                decision: ApprovalDecision::Approve,
                requests,
            })),
    );
    let session = Arc::new(
        core.open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
            .await
            .expect("open session"),
    );
    let cancel = agent_core::CancelToken::new();
    let hook = HookSpec::new("cancel-me", long_argv()).with_cancel(cancel.clone());
    let task = {
        let session = Arc::clone(&session);
        tokio::spawn(async move { session.run_hook(hook).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .expect("cancel must not hang")
        .expect("hook task");
    assert!(matches!(result, Err(CoreError::Cancelled)));
    session.close();
}

#[tokio::test]
async fn hook_cwd_is_confined_to_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    let subdir = workspace.join("scripts");
    create_dir(&subdir);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (_core, session) =
        open_session(temp.path(), &workspace, ApprovalDecision::Approve, requests).await;
    let argv = marker_script(&subdir, "marker.txt");
    let result = session
        .run_hook(HookSpec::new("cwd-hook", argv).with_cwd("scripts"))
        .await
        .expect("hook with cwd");
    assert!(result.output.contains("done"));
    assert!(subdir.join("marker.txt").exists());
    assert!(!workspace.join("marker.txt").exists());
    session.close();
}

#[tokio::test]
async fn closing_session_cancels_running_hook() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(Arc::new(UnusedProvider))
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(RecordingApproval {
                decision: ApprovalDecision::Approve,
                requests,
            })),
    );
    let session = Arc::new(
        core.open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
            .await
            .expect("open session"),
    );
    let hook = HookSpec::new("close-cancel", long_argv());
    let task = {
        let session = Arc::clone(&session);
        tokio::spawn(async move { session.run_hook(hook).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    session.close();
    let result = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .expect("close must cancel hook")
        .expect("hook task");
    assert!(matches!(result, Err(CoreError::Cancelled)));
}

#[tokio::test]
async fn hook_failure_returns_error_result_with_events() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (_core, session) =
        open_session(temp.path(), &workspace, ApprovalDecision::Approve, requests).await;
    let result = session
        .run_hook(HookSpec::new("failing", exit_argv(3)))
        .await
        .expect("failed command still returns structured result");
    assert!(result.is_error);
    assert_eq!(result.exit_code, Some(3));
    assert!(result.output.contains("[exit code: 3]"));
    assert!(result
        .events
        .iter()
        .any(|event| matches!(event, HookEvent::Finished { is_error: true, .. })));
    assert!(result
        .events
        .iter()
        .any(|event| matches!(event, HookEvent::Failed { .. })));
    session.close();
}
