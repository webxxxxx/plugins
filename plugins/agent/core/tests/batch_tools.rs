use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, ContextPolicy, Core, CoreConfig,
    FinishReason, Message, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream, Role,
    SessionAccess, SessionOptions, Tool, ToolCall, ToolContext, ToolError, ToolOutput,
    ToolPermission, ToolSpec, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};
use tokio::sync::Barrier;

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
        self.requests.lock().expect("requests").push(request);
        let step = self.steps.lock().expect("steps").pop_front().expect("step");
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

struct ToolState {
    barrier: Option<Barrier>,
    active: AtomicUsize,
    max_active: AtomicUsize,
}

struct ProbeTool {
    name: &'static str,
    permission: ToolPermission,
    concurrency_safe: bool,
    body: String,
    state: Arc<ToolState>,
}

impl ProbeTool {
    fn read(name: &'static str, concurrency_safe: bool, state: Arc<ToolState>) -> Self {
        Self {
            name,
            permission: ToolPermission::ReadOnly,
            concurrency_safe,
            body: "probe ok".to_string(),
            state,
        }
    }
    fn write(name: &'static str) -> Self {
        Self {
            name,
            permission: ToolPermission::Write,
            concurrency_safe: true,
            body: "write ok".to_string(),
            state: Arc::new(ToolState {
                barrier: None,
                active: AtomicUsize::new(0),
                max_active: AtomicUsize::new(0),
            }),
        }
    }
}

#[async_trait]
impl Tool for ProbeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            self.name,
            "batch test probe",
            json!({
                "type": "object",
                "properties": {"delay_ms": {"type": "number"}},
                "additionalProperties": false
            }),
        )
    }

    fn permission(&self) -> ToolPermission {
        self.permission
    }

    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        self.concurrency_safe
    }

    async fn execute(&self, _context: &ToolContext, arguments: Value) -> Result<ToolOutput, ToolError> {
        let delay = arguments.get("delay_ms").and_then(Value::as_u64).unwrap_or(0);
        let active = self.state.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.state.max_active.fetch_max(active, Ordering::SeqCst);
        if let Some(barrier) = &self.state.barrier {
            tokio::time::timeout(Duration::from_secs(2), barrier.wait())
                .await
                .map_err(|_| ToolError::Failed("batch read 未并行".to_string()))?;
        }
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        self.state.active.fetch_sub(1, Ordering::SeqCst);
        Ok(ToolOutput::success(self.body.clone()))
    }
}

struct RecordingApproval {
    decision: ApprovalDecision,
    requests: Arc<Mutex<Vec<ApprovalRequest>>>,
}

#[async_trait]
impl ApprovalHandler for RecordingApproval {
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        self.requests.lock().expect("requests").push(request);
        self.decision
    }
}

fn batch_call(id: &str, calls: Value) -> ToolCall {
    ToolCall::new(id, "batch", json!({"calls": calls}).to_string())
}

fn tool_result(requests: &Arc<Mutex<Vec<ModelRequest>>>, id: &str) -> Value {
    let requests = requests.lock().expect("requests");
    let final_request = requests.last().expect("final request");
    let message = final_request
        .messages
        .iter()
        .find(|message| message.role == Role::Tool && message.tool_call_id.as_deref() == Some(id))
        .expect("batch tool result message");
    serde_json::from_str(&message.content).expect("batch result json")
}

#[tokio::test]
async fn batch_runs_readonly_subcalls_in_parallel_and_returns_one_result() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ToolState {
        barrier: Some(Barrier::new(2)),
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![batch_call(
            "b1",
            json!([
                {"name": "probe", "arguments": {"delay_ms": 120}},
                {"name": "probe", "arguments": {"delay_ms": 10}}
            ]),
        )]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_tool(Arc::new(ProbeTool::read("probe", true, Arc::clone(&state)))),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open");
    let events: Vec<AgentEvent> = session
        .run("batch reads")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events.iter().any(|event| matches!(event, AgentEvent::Error { .. })));
    let completed: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolCallCompleted {
                tool_call_id,
                success,
                ..
            } => {
                assert!(success);
                Some(tool_call_id.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(completed, vec!["b1".to_string()]);
    assert_eq!(state.max_active.load(Ordering::SeqCst), 2);
    let result = tool_result(&provider.requests, "b1");
    let calls = result["calls"].as_array().expect("calls");
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["ok"], json!(true));
    assert_eq!(calls[0]["content"], json!("probe ok"));
    assert_eq!(calls[1]["content"], json!("probe ok"));
    let requests = provider.requests.lock().expect("requests");
    let final_request = requests.last().expect("final");
    let tool_ids: Vec<&str> = final_request
        .messages
        .iter()
        .filter(|message| message.role == Role::Tool)
        .filter_map(|message| message.tool_call_id.as_deref())
        .collect();
    assert_eq!(tool_ids, vec!["b1"], "子调用不应各自成为模型消息");
    session.close();
}

#[tokio::test]
async fn batch_authorizes_write_subcalls_individually() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ToolState {
        barrier: None,
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let requests = Arc::new(Mutex::new(Vec::new()));
    let approval = Arc::new(RecordingApproval {
        decision: ApprovalDecision::Approve,
        requests: Arc::clone(&requests),
    });
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![batch_call(
            "b1",
            json!([
                {"name": "write_probe", "arguments": {}},
                {"name": "probe", "arguments": {"delay_ms": 0}}
            ]),
        )]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(approval)
            .with_tool(Arc::new(ProbeTool::write("write_probe")))
            .with_tool(Arc::new(ProbeTool::read("probe", true, state))),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open");
    let events: Vec<AgentEvent> = session
        .run("batch write")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events.iter().any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().expect("approval requests");
    assert_eq!(requests.len(), 1, "只应为写子调用请求一次审批");
    assert_eq!(requests[0].tool_name, "write_probe");
    assert_eq!(requests[0].tool_call_id, "b1:batch:0");
    assert_eq!(requests[0].permission, ToolPermission::Write);
    let result = tool_result(&provider.requests, "b1");
    assert_eq!(result["calls"][0]["ok"], json!(true));
    assert_eq!(result["calls"][0]["content"], json!("write ok"));
    assert_eq!(result["calls"][1]["ok"], json!(true));
    session.close();
}

#[tokio::test]
async fn batch_reports_denied_write_subcall_and_still_runs_other_subcalls() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ToolState {
        barrier: None,
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let requests = Arc::new(Mutex::new(Vec::new()));
    let approval = Arc::new(RecordingApproval {
        decision: ApprovalDecision::Deny,
        requests: Arc::clone(&requests),
    });
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![batch_call(
            "b1",
            json!([
                {"name": "write_probe", "arguments": {}},
                {"name": "probe", "arguments": {"delay_ms": 0}}
            ]),
        )]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(approval)
            .with_tool(Arc::new(ProbeTool::write("write_probe")))
            .with_tool(Arc::new(ProbeTool::read("probe", true, state))),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open");
    let events: Vec<AgentEvent> = session
        .run("batch deny")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events.iter().any(|event| matches!(event, AgentEvent::Error { .. })));
    assert_eq!(requests.lock().expect("approval").len(), 1);
    let result = tool_result(&provider.requests, "b1");
    assert_eq!(result["calls"][0]["ok"], json!(false));
    assert!(result["calls"][0]["error"].as_str().unwrap().contains("审批被拒绝"));
    assert_eq!(result["calls"][1]["ok"], json!(true));
    session.close();
}

#[tokio::test]
async fn batch_deferred_approval_pauses_without_error() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ToolState {
        barrier: None,
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let requests = Arc::new(Mutex::new(Vec::new()));
    let approval = Arc::new(RecordingApproval {
        decision: ApprovalDecision::Defer,
        requests: Arc::clone(&requests),
    });
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![batch_call(
            "b1",
            json!([
                {"name": "write_probe", "arguments": {}},
                {"name": "probe", "arguments": {"delay_ms": 0}}
            ]),
        )]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(approval)
            .with_tool(Arc::new(ProbeTool::write("write_probe")))
            .with_tool(Arc::new(ProbeTool::read("probe", true, state))),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open");
    let events: Vec<AgentEvent> = session
        .run("batch defer")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events.iter().any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ToolCallCompleted {
            tool_call_id,
            tool_name,
            success: false,
            kind,
            ..
        } if tool_call_id == "b1" && tool_name == "batch" && kind == "awaiting_approval"
    )));
    assert_eq!(requests.lock().expect("approval").len(), 1);
    assert_eq!(provider.requests.lock().expect("requests").len(), 1);
    session.close();
}

#[tokio::test]
async fn batch_reports_invalid_nested_and_readonly_denied_subcalls_without_stopping_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ToolState {
        barrier: None,
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![batch_call(
            "b1",
            json!([
                {"name": "missing_tool", "arguments": {}},
                {"name": "batch", "arguments": {"calls": []}},
                {"name": "write_probe", "arguments": {}},
                {"name": "probe", "arguments": {"delay_ms": 0}}
            ]),
        )]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_tool(Arc::new(ProbeTool::write("write_probe")))
            .with_tool(Arc::new(ProbeTool::read("probe", true, state))),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open");
    let events: Vec<AgentEvent> = session
        .run("batch invalid")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(
        !events.iter().any(|event| matches!(event, AgentEvent::Error { .. })),
        "子调用失败不应终止回合"
    );
    let result = tool_result(&provider.requests, "b1");
    let calls = result["calls"].as_array().expect("calls");
    assert_eq!(calls[0]["ok"], json!(false));
    assert!(calls[0]["error"].as_str().unwrap().contains("未知工具"));
    assert_eq!(calls[1]["ok"], json!(false));
    assert!(calls[1]["error"].as_str().unwrap().contains("嵌套"));
    assert_eq!(calls[2]["ok"], json!(false));
    assert!(calls[2]["error"].as_str().unwrap().contains("只读会话不允许"));
    assert_eq!(calls[3]["ok"], json!(true));
    assert_eq!(calls[3]["content"], json!("probe ok"));
    session.close();
}

#[tokio::test]
async fn batch_spills_large_outputs_with_recovery_markers() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ToolState {
        barrier: None,
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let mut huge = ProbeTool::read("huge", false, state);
    huge.body = "x".repeat(20_000);
    let calls: Vec<Value> = (0..5)
        .map(|_| json!({"name": "huge", "arguments": {}}))
        .collect();
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![batch_call("b1", Value::Array(calls))]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_storage(temp.path().join("context"))
            .with_context_policy(ContextPolicy {
                tool_result_prune_threshold_chars: 0,
                spill_threshold_chars: 0,
                ..Default::default()
            })
            .with_tool(Arc::new(huge)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open");
    let _events: Vec<AgentEvent> = session
        .run("batch huge")
        .await
        .expect("run")
        .collect()
        .await;
    let result = tool_result(&provider.requests, "b1");
    assert_eq!(result["truncated"], json!(true));
    let rows = result["calls"].as_array().expect("calls");
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|row| row["ok"] == json!(true)));
    let mut preview_total = 0usize;
    for row in rows {
        assert_eq!(row["truncated"], json!(true));
        assert_eq!(row["original_chars"], json!(20_000));
        let preview_chars = row["preview_chars"].as_u64().expect("preview_chars") as usize;
        assert!(preview_chars <= 8 * 1024);
        preview_total += preview_chars;
        let content = row["content"].as_str().expect("content");
        let spill_path = row["spill_path"].as_str().expect("spill_path");
        assert!(content.contains("batch 子结果已截断"), "{content}");
        assert!(content.contains(spill_path), "{content}");
        assert!(content.contains("read_file"), "{content}");
        assert_eq!(std::fs::read_to_string(spill_path).expect("spill"), "x".repeat(20_000));
    }
    assert!(preview_total <= 32 * 1024, "preview_total={preview_total}");
    session.close();
}

#[tokio::test]
async fn batch_without_spill_reports_unrecovered_truncation_explicitly() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ToolState {
        barrier: None,
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let mut huge = ProbeTool::read("huge", false, state);
    huge.body = "y".repeat(20_000);
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![batch_call(
            "b1",
            json!([{"name": "huge", "arguments": {}}]),
        )]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(ContextPolicy {
                tool_result_prune_threshold_chars: 0,
                spill_threshold_chars: 0,
                spill_enabled: false,
                ..Default::default()
            })
            .with_tool(Arc::new(huge)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open");
    let _events: Vec<AgentEvent> = session
        .run("batch huge no spill")
        .await
        .expect("run")
        .collect()
        .await;
    let result = tool_result(&provider.requests, "b1");
    assert_eq!(result["truncated"], json!(true));
    let row = &result["calls"][0];
    assert_eq!(row["truncated"], json!(true));
    assert_eq!(row["original_chars"], json!(20_000));
    assert!(row.get("spill_path").is_none());
    assert!(row["spill_error"].as_str().is_some());
    let content = row["content"].as_str().expect("content");
    assert!(content.contains("未保存完整内容"), "{content}");
    assert!(content.contains("不可猜测"), "{content}");
    session.close();
}
