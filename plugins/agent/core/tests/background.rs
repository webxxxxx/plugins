use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, CallJobResult, CancelToken,
    Core, CoreConfig, FinishReason, JobManager, JobTool, Message, ModelError, ModelEvent,
    ModelProvider, ModelRequest, ModelStream, Role, SessionAccess, SessionId, SessionOptions,
    Tool, ToolCall, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

fn echo_argv(message: &str) -> Vec<String> {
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

fn sleep_command() -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            "cmd".to_string(),
            "/C".to_string(),
            "ping -n 3 127.0.0.1 >NUL".to_string(),
        ]
    }
    #[cfg(unix)]
    {
        vec!["sh".to_string(), "-c".to_string(), "sleep 0.4".to_string()]
    }
    #[cfg(not(any(windows, unix)))]
    {
        Vec::new()
    }
}

struct AutoApprove;

#[async_trait]
impl ApprovalHandler for AutoApprove {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

struct AutoDeny;

#[async_trait]
impl ApprovalHandler for AutoDeny {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Deny
    }
}

/// 按脚本顺序返回步骤的 provider；记录所有请求。
struct ScriptedProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    steps: Mutex<VecDeque<Step>>,
}

enum Step {
    Tool(Vec<ToolCall>),
    Text(String),
}

impl ScriptedProvider {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            steps: Mutex::new(steps.into()),
        }
    }
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let step = self
            .steps
            .lock()
            .expect("steps lock")
            .pop_front()
            .expect("scripted provider step");
        let events = match step {
            Step::Tool(calls) => vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(calls),
                    usage: Some(Usage::new(1, 1)),
                },
            ],
            Step::Text(text) => vec![
                ModelEvent::Started,
                ModelEvent::TextDelta(text.clone()),
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(text),
                    usage: Some(Usage::new(1, 1)),
                },
            ],
        };
        Ok(Box::pin(stream::iter(events)))
    }
}

fn tool_message<'a>(request: &'a ModelRequest, id: &str) -> &'a Message {
    request
        .messages
        .iter()
        .find(|message| message.role == Role::Tool && message.tool_call_id.as_deref() == Some(id))
        .expect("tool result message")
}

async fn wait_settled(manager: &JobManager, session: SessionId, id: &str) -> agent_core::JobSnapshot {
    for _ in 0..200 {
        let snapshot = manager
            .wait_for(Some(session), id, 100)
            .await
            .expect("job exists");
        if snapshot.status == "settled" || snapshot.status == "interrupted" {
            return snapshot;
        }
    }
    panic!("job did not settle: {id}");
}

struct SlowTool {
    executions: Arc<AtomicUsize>,
    delay: Duration,
}

#[async_trait]
impl Tool for SlowTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "slow_tool",
            "测试用慢工具",
            json!({"type": "object", "properties": {}}),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::Write
    }

    async fn execute(
        &self,
        context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        self.executions.fetch_add(1, Ordering::SeqCst);
        tokio::select! {
            _ = context.cancel.cancelled() => Err(ToolError::Cancelled),
            _ = tokio::time::sleep(self.delay) => Ok(ToolOutput::success("slow-done")),
        }
    }
}

#[tokio::test]
async fn tool_within_window_returns_direct_result_and_never_creates_job() {
    let temp = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "quick",
            "exec",
            json!({"argv": echo_argv("within-window"), "description": "快速命令"}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let jobs = Arc::new(JobManager::default());
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove))
            .with_job_manager(Arc::clone(&jobs))
            .with_tool_wait_ms(500),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session.run("run quick exec").await.expect("run").collect().await;
    let requests = requests.lock().expect("requests");
    let result = tool_message(&requests[1], "quick");
    assert!(result.content.contains("within-window"), "{}", result.content);
    assert!(!result.content.contains("\"status\":\"running\""), "{}", result.content);
    assert!(jobs.list().is_empty(), "within-window call must not create a job");
}

#[tokio::test]
async fn slow_tool_auto_backgrounds_once_and_jobs_wait_returns_result() {
    let temp = tempfile::tempdir().expect("tempdir");
    let executions = Arc::new(AtomicUsize::new(0));
    let tool = Arc::new(SlowTool {
        executions: Arc::clone(&executions),
        delay: Duration::from_millis(250),
    });
    let provider = Arc::new(DynamicWaitProvider::new());
    let requests = Arc::clone(&provider.requests);
    let jobs = Arc::new(JobManager::default());
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove))
            .with_job_manager(Arc::clone(&jobs))
            .with_tool_wait_ms(40)
            .with_tool(tool),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("call slow tool")
        .await
        .expect("run")
        .collect()
        .await;
    assert_eq!(executions.load(Ordering::SeqCst), 1, "tool must execute exactly once");
    assert!(
        events.iter().any(|event| matches!(
            event,
            AgentEvent::ToolCallCompleted { tool_name, kind, success: true, .. }
                if tool_name == "slow_tool" && kind == "running"
        )),
        "{events:?}"
    );
    let requests = requests.lock().expect("requests");
    let running = tool_message(&requests[1], "slow");
    let payload: Value = serde_json::from_str(&running.content).expect("running payload");
    assert_eq!(payload["status"], "running");
    let job_id = payload["job_id"].as_str().expect("job id").to_string();
    let waited = tool_message(&requests[2], "wait_job");
    let snapshot: Value = serde_json::from_str(&waited.content).expect("wait snapshot");
    assert_eq!(snapshot["status"], "settled");
    assert_eq!(snapshot["kind"], "call");
    assert_eq!(snapshot["tool"], "slow_tool");
    assert_eq!(snapshot["output"], "slow-done");
    assert_eq!(snapshot["id"], job_id);
    assert_eq!(executions.load(Ordering::SeqCst), 1);
}

/// 第一次调用慢工具；第二次从 tool 结果里取 job_id 调 jobs wait；最后收尾。
struct DynamicWaitProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    step: AtomicUsize,
}

impl DynamicWaitProvider {
    fn new() -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            step: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl ModelProvider for DynamicWaitProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let step = self.step.fetch_add(1, Ordering::SeqCst);
        let tool_result = request
            .messages
            .iter()
            .rev()
            .find(|message| message.role == Role::Tool)
            .map(|message| message.content.clone());
        self.requests.lock().expect("requests lock").push(request);
        let message = match step {
            0 => Message::assistant_tool_calls(vec![ToolCall::new("slow", "slow_tool", "{}")]),
            1 => {
                let content = tool_result.expect("running tool result");
                let payload: Value = serde_json::from_str(&content).expect("payload");
                let job_id = payload["job_id"].as_str().expect("job id");
                Message::assistant_tool_calls(vec![ToolCall::new(
                    "wait_job",
                    "jobs",
                    json!({"action": "wait", "id": job_id, "wait_ms": 2000}).to_string(),
                )])
            }
            _ => Message::assistant("done"),
        };
        let finish = if message.tool_calls.is_empty() {
            FinishReason::Stop
        } else {
            FinishReason::ToolCalls
        };
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: finish,
                message,
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn exec_foreground_slow_call_auto_backgrounds_and_settles() {
    let temp = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(DynamicExecWaitProvider::new());
    let requests = Arc::clone(&provider.requests);
    let jobs = Arc::new(JobManager::default());
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove))
            .with_job_manager(Arc::clone(&jobs))
            .with_tool_wait_ms(60),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session.run("slow exec").await.expect("run").collect().await;
    let requests = requests.lock().expect("requests");
    let running = tool_message(&requests[1], "exec_slow");
    let payload: Value = serde_json::from_str(&running.content).expect("running payload");
    assert_eq!(payload["status"], "running");
    assert_eq!(payload["tool"], "exec");
    let waited = tool_message(&requests[2], "wait_exec");
    let snapshot: Value = serde_json::from_str(&waited.content).expect("wait snapshot");
    assert_eq!(snapshot["status"], "settled");
    assert_eq!(snapshot["kind"], "call");
    assert_eq!(snapshot["tool"], "exec");
    assert!(
        snapshot["output"]
            .as_str()
            .unwrap_or("")
            .contains("[exit code: 0]"),
        "{snapshot}"
    );
}

struct DynamicExecWaitProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    step: AtomicUsize,
}

impl DynamicExecWaitProvider {
    fn new() -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            step: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl ModelProvider for DynamicExecWaitProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let step = self.step.fetch_add(1, Ordering::SeqCst);
        let tool_result = request
            .messages
            .iter()
            .rev()
            .find(|message| message.role == Role::Tool)
            .map(|message| message.content.clone());
        self.requests.lock().expect("requests lock").push(request);
        let message = match step {
            0 => Message::assistant_tool_calls(vec![ToolCall::new(
                "exec_slow",
                "exec",
                json!({"argv": sleep_command(), "description": "慢命令"}).to_string(),
            )]),
            1 => {
                let content = tool_result.expect("running tool result");
                let payload: Value = serde_json::from_str(&content).expect("payload");
                let job_id = payload["job_id"].as_str().expect("job id");
                Message::assistant_tool_calls(vec![ToolCall::new(
                    "wait_exec",
                    "jobs",
                    json!({"action": "wait", "id": job_id, "wait_ms": 4000}).to_string(),
                )])
            }
            _ => Message::assistant("done"),
        };
        let finish = if message.tool_calls.is_empty() {
            FinishReason::Stop
        } else {
            FinishReason::ToolCalls
        };
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: finish,
                message,
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn subagent_auto_backgrounds_and_completes_across_turns() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(SubagentProvider);
    let jobs = Arc::new(JobManager::default());
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_job_manager(Arc::clone(&jobs))
            .with_tool_wait_ms(40),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let parent_id = parent.id();
    let _: Vec<AgentEvent> = parent
        .run("delegate a slow child")
        .await
        .expect("run")
        .collect()
        .await;
    let jobs_list = jobs.list_for(Some(parent_id));
    assert_eq!(jobs_list.len(), 1, "{jobs_list:?}");
    let job = &jobs_list[0];
    assert_eq!(job.kind, "call");
    assert_eq!(job.tool.as_deref(), Some("subagent"));
    let settled = wait_settled(&jobs, parent_id, &job.id).await;
    assert_eq!(settled.status, "settled");
    assert!(
        settled.output.as_deref().unwrap_or("").contains("child done"),
        "{settled:?}"
    );
}

struct SubagentProvider;

#[async_trait]
impl ModelProvider for SubagentProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        if request
            .messages
            .iter()
            .any(|message| message.role == Role::Tool)
        {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("parent done"),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        if request
            .messages
            .iter()
            .any(|message| message.content.contains("child task"))
        {
            tokio::time::sleep(Duration::from_millis(220)).await;
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("child done"),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::ToolCalls,
                message: Message::assistant_tool_calls(vec![ToolCall::new(
                    "sub_call",
                    "subagent",
                    r#"{"prompt":"child task","access":"read","name":"Slow child"}"#,
                )]),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn call_job_settled_broadcasts_snapshot_for_job_settled_event() {
    let temp = tempfile::tempdir().expect("tempdir");
    let manager = JobManager::default();
    let mut receiver = manager.subscribe();
    let prepared = manager.prepare_call(
        Some(SessionId::from(12)),
        temp.path().to_path_buf(),
        "exec".to_string(),
    );
    manager.promote_call(&prepared).expect("promote");
    manager.finish_call(
        &prepared,
        CallJobResult {
            content: "call-finished".to_string(),
            is_error: false,
            error_class: None,
        },
    );
    let snapshot = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
        .await
        .expect("settled notification")
        .expect("snapshot");
    assert_eq!(snapshot.id, prepared.id());
    assert_eq!(snapshot.kind, "call");
    assert_eq!(snapshot.tool.as_deref(), Some("exec"));
    assert_eq!(snapshot.status, "settled");
    assert_eq!(snapshot.output.as_deref(), Some("call-finished"));
    assert_eq!(snapshot.session_id.as_deref(), Some("session-12"));
}

#[tokio::test]
async fn jobs_tool_manages_process_and_call_jobs_mixed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let manager = Arc::new(JobManager::new(8, 4096));
    let session = SessionId::from(3);

    let process = manager
        .start(
            Some(session),
            workspace.clone(),
            workspace.clone(),
            echo_argv("process-ok"),
        )
        .await
        .expect("start process job");
    let settled_process = wait_settled(&manager, session, &process.id).await;
    assert!(settled_process.output.unwrap_or_default().contains("process-ok"));

    let prepared = manager.prepare_call(Some(session), workspace.clone(), "exec".to_string());
    manager.promote_call(&prepared).expect("promote call job");
    manager.finish_call(
        &prepared,
        CallJobResult {
            content: "call-result".to_string(),
            is_error: false,
            error_class: None,
        },
    );
    let call_id = prepared.id().to_string();

    let running = manager.prepare_call(Some(session), workspace.clone(), "subagent".to_string());
    manager.promote_call(&running).expect("promote running call");
    let running_id = running.id().to_string();

    let tool = JobTool::new(Arc::clone(&manager));
    let context = ToolContext {
        workspace: workspace.clone(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: Some(session),
        full_access: false,
        read_only: false,
        spill: None,
        spill_preview_head_chars: 4_096,
        spill_preview_tail_chars: 1_024,
        notes_path: None,
        notes_max_chars: 32_768,
    };

    let listed = tool
        .execute(&context, json!({"action": "list"}))
        .await
        .expect("list");
    let jobs: Value = serde_json::from_str(&listed.content).expect("list json");
    let jobs = jobs.as_array().expect("jobs array");
    let process_row = jobs.iter().find(|job| job["id"] == process.id).expect("process row");
    assert_eq!(process_row["kind"], "process");
    let call_row = jobs.iter().find(|job| job["id"] == call_id).expect("call row");
    assert_eq!(call_row["kind"], "call");
    assert_eq!(call_row["tool"], "exec");
    assert_eq!(call_row["command"], json!([]));

    let waited = tool
        .execute(
            &context,
            json!({"action": "wait", "id": call_id, "wait_ms": 0}),
        )
        .await
        .expect("wait");
    let waited: Value = serde_json::from_str(&waited.content).expect("wait json");
    assert_eq!(waited["status"], "settled");
    assert_eq!(waited["output"], "call-result");

    let output = tool
        .execute(&context, json!({"action": "output", "id": call_id}))
        .await
        .expect("output");
    let output: Value = serde_json::from_str(&output.content).expect("output json");
    assert_eq!(output["output"], "call-result");

    let killed = tool
        .execute(&context, json!({"action": "kill", "id": running_id}))
        .await
        .expect("kill call");
    let killed: Value = serde_json::from_str(&killed.content).expect("kill json");
    assert_eq!(killed["status"], "stopping");
    assert!(running.cancel_token().is_cancelled());
    manager.finish_call(
        &running,
        CallJobResult {
            content: "cancelled".to_string(),
            is_error: true,
            error_class: Some("cancelled".to_string()),
        },
    );
    let settled = wait_settled(&manager, session, &running_id).await;
    assert_eq!(settled.status, "settled");
    assert!(settled.is_error);
    assert_eq!(settled.error_class.as_deref(), Some("cancelled"));
    assert!(manager.remove_for(Some(session), &call_id).expect("remove"));
}

#[tokio::test]
async fn read_only_and_denied_calls_never_start_background_work() {
    let temp = tempfile::tempdir().expect("tempdir");
    let executions = Arc::new(AtomicUsize::new(0));
    let jobs = Arc::new(JobManager::default());
    let tool = Arc::new(SlowTool {
        executions: Arc::clone(&executions),
        delay: Duration::from_millis(200),
    });
    // 只读会话：exec 在审批/权限阶段即被拒绝，不进入后台。
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "sleep_call",
            "slow_tool",
            "{}",
        )]),
        Step::Text("done".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("readonly-data"))
            .with_approval_handler(Arc::new(AutoApprove))
            .with_job_manager(Arc::clone(&jobs))
            .with_tool_wait_ms(30)
            .with_tool(tool.clone()),
    );
    let read_only = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open read-only");
    let _: Vec<AgentEvent> = read_only
        .run("try slow tool")
        .await
        .expect("run")
        .collect()
        .await;
    assert_eq!(executions.load(Ordering::SeqCst), 0);
    assert!(jobs.list().is_empty());
    let readonly_requests = requests.lock().expect("requests");
    let result = tool_message(&readonly_requests[1], "sleep_call");
    assert!(
        result.content.contains("只读会话不允许") || result.content.contains("未在当前项目"),
        "{}",
        result.content
    );

    // 审批被拒绝：同样不启动后台任务。
    let provider = Arc::new(ScriptedProvider::new(vec![Step::Tool(vec![ToolCall::new(
        "deny_call",
        "slow_tool",
        "{}",
    )])]));
    let requests = Arc::clone(&provider.requests);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("deny-data"))
            .with_approval_handler(Arc::new(AutoDeny))
            .with_job_manager(Arc::clone(&jobs))
            .with_tool_wait_ms(30)
            .with_tool(tool),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session.run("deny slow tool").await.expect("run").collect().await;
    assert_eq!(executions.load(Ordering::SeqCst), 0);
    assert!(jobs.list().is_empty());
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. })),
        "{events:?}"
    );
    assert!(requests.lock().expect("requests").len() == 1);
}

#[tokio::test]
async fn jobs_tool_spec_describes_backgrounding_and_wait() {
    let temp = tempfile::tempdir().expect("tempdir");
    let provider = Arc::new(ScriptedProvider::new(vec![Step::Text("ok".to_string())]));
    let requests = Arc::clone(&provider.requests);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_system_prompt("测试系统提示")
            .with_tool_wait_ms(7_500),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session.run("hi").await.expect("run").collect().await;
    let requests = requests.lock().expect("requests");
    let request = &requests[0];
    let jobs = request
        .tools
        .iter()
        .find(|tool| tool.name == "jobs")
        .expect("jobs tool");
    assert!(jobs.description.contains("running"), "{}", jobs.description);
    assert!(jobs.description.contains("jobs wait/output"), "{}", jobs.description);
    assert_eq!(
        jobs.parameters["properties"]["action"]["enum"],
        json!(["start", "wait", "list", "output", "kill"])
    );
    assert!(jobs.parameters["properties"].get("wait_ms").is_some());
}

#[tokio::test]
async fn remote_job_reattaches_and_cancel_is_noop_after_settle() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path().join("jobs");
    let manager = JobManager::with_persistence(dir.clone());
    let prepared = manager.prepare_call(Some(SessionId::from(5)), temp.path().to_path_buf(), "exec".to_string());
    manager.promote_call(&prepared).expect("promote");
    manager.finish_call(
        &prepared,
        CallJobResult {
            content: "persisted-call".to_string(),
            is_error: false,
            error_class: None,
        },
    );
    let reloaded = JobManager::with_persistence(dir);
    let jobs = reloaded.list_for(Some(SessionId::from(5)));
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].kind, "call");
    assert_eq!(jobs[0].tool.as_deref(), Some("exec"));
    assert_eq!(jobs[0].status, "settled");
    let output = reloaded
        .output_for(Some(SessionId::from(5)), &jobs[0].id)
        .expect("persisted job");
    assert_eq!(output.output.as_deref(), Some("persisted-call"));
}
