use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    AgentEvent, Core, CoreConfig, FinishReason, Message, ModelError, ModelEvent, ModelProvider,
    ModelRequest, ModelStream, Role, SessionAccess, SessionOptions, Tool, ToolCall, ToolContext,
    ToolError, ToolOutput, ToolSpec, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};
use tokio::sync::Barrier;

struct ProbeState {
    barrier: Barrier,
    active: AtomicUsize,
    max_active: AtomicUsize,
}

struct ProbeTool {
    state: Arc<ProbeState>,
    concurrency_safe: bool,
}

#[async_trait]
impl Tool for ProbeTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "probe",
            "并发测试用探针工具",
            json!({
                "type": "object",
                "properties": {
                    "delay_ms": {"type": "number"}
                },
                "required": ["delay_ms"],
                "additionalProperties": false
            }),
        )
    }

    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        self.concurrency_safe
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let delay_ms = arguments
            .get("delay_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let active = self.state.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.state.max_active.fetch_max(active, Ordering::SeqCst);
        if self.concurrency_safe {
            tokio::time::timeout(Duration::from_secs(2), self.state.barrier.wait())
                .await
                .map_err(|_| ToolError::Failed("并发安全工具未并行启动".to_string()))?;
        }
        if delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        self.state.active.fetch_sub(1, Ordering::SeqCst);
        Ok(ToolOutput::success("probe ok"))
    }
}

enum Step {
    Tool(Vec<ToolCall>),
    Text(String),
}

struct ScriptedProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    steps: Mutex<std::collections::VecDeque<Step>>,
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
            .expect("fake provider step");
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

#[tokio::test]
async fn concurrency_safe_tools_run_in_parallel_and_commit_in_model_order() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ProbeState {
        barrier: Barrier::new(2),
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![
            ToolCall::new("c1", "probe", r#"{"delay_ms":120}"#),
            ToolCall::new("c2", "probe", r#"{"delay_ms":10}"#),
        ]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_tool(Arc::new(ProbeTool {
                state: Arc::clone(&state),
                concurrency_safe: true,
            })),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("run both probes")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert_eq!(
        state.max_active.load(Ordering::SeqCst),
        2,
        "并发安全工具应同时处于执行中"
    );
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
    assert_eq!(
        completed,
        vec!["c1".to_string(), "c2".to_string()],
        "工具完成事件应按模型顺序提交"
    );
    let requests = provider.requests.lock().expect("requests lock");
    let final_request = requests.last().expect("final request");
    let tool_ids: Vec<&str> = final_request
        .messages
        .iter()
        .filter(|message| message.role == Role::Tool)
        .filter_map(|message| message.tool_call_id.as_deref())
        .collect();
    assert_eq!(
        tool_ids,
        vec!["c1", "c2"],
        "工具结果消息应按模型顺序写入历史"
    );
    session.close();
}

#[tokio::test]
async fn exclusive_tools_remain_serial() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let state = Arc::new(ProbeState {
        barrier: Barrier::new(1),
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
    });
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![
            ToolCall::new("c1", "probe", r#"{"delay_ms":40}"#),
            ToolCall::new("c2", "probe", r#"{"delay_ms":40}"#),
        ]),
        Step::Text("done".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_tool(Arc::new(ProbeTool {
                state: Arc::clone(&state),
                concurrency_safe: false,
            })),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("run both probes")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert_eq!(
        state.max_active.load(Ordering::SeqCst),
        1,
        "未声明并发安全的工具必须独占执行"
    );
    session.close();
}

struct ReviewProvider {
    barrier: Arc<Barrier>,
    seen_parent_tool_result: AtomicBool,
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

fn text_events(text: &str) -> Vec<ModelEvent> {
    vec![
        ModelEvent::Started,
        ModelEvent::Done {
            finish_reason: FinishReason::Stop,
            message: Message::assistant(text),
            usage: Some(Usage::new(1, 1)),
        },
    ]
}

#[async_trait]
impl ModelProvider for ReviewProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests
            .lock()
            .expect("requests lock")
            .push(request.clone());
        let last_user = request
            .messages
            .iter()
            .rev()
            .find(|message| message.role == Role::User)
            .map(|message| message.content.clone())
            .unwrap_or_default();
        if last_user.contains("child-alpha") || last_user.contains("child-beta") {
            tokio::time::timeout(Duration::from_secs(2), self.barrier.wait())
                .await
                .map_err(|_| ModelError::Provider("两个子代理未并行启动".to_string()))?;
            let reply = if last_user.contains("child-alpha") {
                "alpha done"
            } else {
                "beta done"
            };
            return Ok(Box::pin(stream::iter(text_events(reply))));
        }
        if self.seen_parent_tool_result.swap(true, Ordering::SeqCst) {
            return Ok(Box::pin(stream::iter(text_events("parent done"))));
        }
        let events = vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::ToolCalls,
                message: Message::assistant_tool_calls(vec![
                    ToolCall::new(
                        "sub_a",
                        "subagent",
                        r#"{"prompt":"inspect child-alpha","access":"read","name":"Standards 审查"}"#,
                    ),
                    ToolCall::new(
                        "sub_b",
                        "subagent",
                        r#"{"prompt":"inspect child-beta","access":"read","name":"Spec 审查"}"#,
                    ),
                ]),
                usage: Some(Usage::new(1, 1)),
            },
        ];
        Ok(Box::pin(stream::iter(events)))
    }
}

#[tokio::test]
async fn model_can_spawn_two_subagents_in_one_parallel_step() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ReviewProvider {
        barrier: Arc::new(Barrier::new(2)),
        seen_parent_tool_result: AtomicBool::new(false),
        requests: Arc::clone(&requests),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_max_subagents(2),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open parent");
    let events: Vec<AgentEvent> = parent
        .run("run both reviews")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. })),
        "并行子代理不应报错：{events:?}"
    );
    let started = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::SubagentStarted { .. }))
        .count();
    assert_eq!(started, 2, "两个子代理都应启动");
    let requests = requests.lock().expect("requests lock");
    let tool_results = requests
        .iter()
        .find(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::Tool
                    && matches!(message.tool_call_id.as_deref(), Some("sub_a") | Some("sub_b"))
            })
        })
        .expect("父会话后续请求应携带两个子代理结果");
    let mut outputs = Vec::new();
    for id in ["sub_a", "sub_b"] {
        let result = tool_results
            .messages
            .iter()
            .find(|message| {
                message.role == Role::Tool && message.tool_call_id.as_deref() == Some(id)
            })
            .expect("子代理工具结果");
        let payload: Value = serde_json::from_str(&result.content).expect("subagent JSON result");
        outputs.push(payload["output"].as_str().unwrap_or_default().to_string());
    }
    assert_eq!(outputs, vec!["alpha done", "beta done"]);
    parent.close();
}
