use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, Core, CoreConfig, CoreError,
    FinishReason, JsonlSessionStore, Message, ModelError,
    ModelEvent, ModelProvider, ModelRequest, ModelStream, Role, SessionAccess, SessionId,
    SessionMeta, SessionOptions, SessionRecord, SessionStore, StoredContent, StoredMessage,
    ToolCall, TurnId, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};

struct ScriptedProvider {
    requests: Arc<Mutex<Vec<Vec<Message>>>>,
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests
            .lock()
            .expect("requests lock")
            .push(request.messages.clone());
        let reply = "echo: hi";
        let usage = Usage::new(2, 9);
        let events = vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(reply.to_string()),
            ModelEvent::Usage(usage),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(reply),
                usage: Some(usage),
            },
        ];
        Ok(Box::pin(stream::iter(events)))
    }
}

struct WriteCallingProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for WriteCallingProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests
            .lock()
            .expect("requests lock")
            .push(request);
        let mut calls = self.calls.lock().expect("calls lock");
        let index = *calls;
        *calls += 1;
        let events = if index == 0 {
            vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![ToolCall::new(
                        "write-call",
                        "write_file",
                        r#"{"path":"a.txt","content":"x"}"#,
                    )]),
                    usage: Some(Usage::new(1, 1)),
                },
            ]
        } else {
            vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("done"),
                    usage: Some(Usage::new(1, 1)),
                },
            ]
        };
        Ok(Box::pin(stream::iter(events)))
    }
}

struct PolicyReadOnlyHandler;

#[async_trait]
impl ApprovalHandler for PolicyReadOnlyHandler {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }

    fn is_read_only(
        &self,
        _session_id: SessionId,
        _root_session_id: Option<SessionId>,
    ) -> bool {
        true
    }
}

#[tokio::test]
async fn policy_read_only_hides_and_denies_write_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(WriteCallingProvider {
        requests: Arc::clone(&requests),
        calls: Mutex::new(0),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(PolicyReadOnlyHandler)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("try write")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(!workspace.join("a.txt").exists());
    let requests = requests.lock().expect("requests lock");
    assert!(
        requests[0].tools.iter().all(|tool| tool.name != "write_file"),
        "策略只读时不应向模型暴露写工具"
    );
    let denied = requests[1]
        .messages
        .iter()
        .find(|message| {
            message.role == Role::Tool && message.tool_call_id.as_deref() == Some("write-call")
        })
        .expect("denied tool result");
    assert!(denied.content.contains("只读会话不允许执行写工具"));
}

#[tokio::test]
async fn text_turn_streams_normalized_events_and_keeps_history() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider: Arc<dyn ModelProvider> = Arc::new(ScriptedProvider {
        requests: Arc::clone(&requests),
    });
    let temp = tempfile::tempdir().expect("tempdir");
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path()));
    let workspace = std::env::current_dir().expect("current directory");
    let session = core
        .open_session(SessionOptions::new(
            workspace.clone(),
            SessionAccess::ReadOnly,
        ))
        .await
        .expect("open session");

    assert_ne!(session.id().get(), 0);
    assert_eq!(session.workspace(), workspace.as_path());
    assert_eq!(session.access(), SessionAccess::ReadOnly);

    let usage = Usage::new(2, 9);
    let run = session.run("hi").await.expect("run first turn");
    assert_eq!(run.session_id(), session.id());
    assert_eq!(run.turn_id().get(), 1);
    let events: Vec<AgentEvent> = run.collect().await;

    assert_eq!(events.len(), 7);
    let AgentEvent::TurnStarted { turn_id } = events[0] else {
        panic!("first event should be TurnStarted");
    };
    assert_eq!(turn_id.get(), 1);
    assert_eq!(events[1], AgentEvent::Model(ModelEvent::Started));
    assert_eq!(
        events[2],
        AgentEvent::Model(ModelEvent::TextDelta("echo: hi".to_string()))
    );
    assert_eq!(events[3], AgentEvent::Model(ModelEvent::Usage(usage)));
    assert_eq!(
        events[4],
        AgentEvent::Model(ModelEvent::Done {
            finish_reason: FinishReason::Stop,
            message: Message::assistant("echo: hi"),
            usage: Some(usage),
        })
    );
    assert_eq!(
        events[5],
        AgentEvent::Usage {
            turn_id,
            usage,
            session_usage: usage,
        }
    );
    assert_eq!(
        events[6],
        AgentEvent::TurnFinished {
            turn_id,
            usage: Some(usage),
        }
    );
    assert_eq!(session.usage(), usage);

    let second = session.run("second").await.expect("run second turn");
    let _: Vec<AgentEvent> = second.collect().await;
    assert_eq!(session.usage(), Usage::new(4, 18));

    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].len(), 3);
    assert!(requests[0][0].content.starts_with("[会话笔记]"));
    assert!(requests[0][1].content.starts_with("[运行时权限]"));
    assert_eq!(requests[0][2], Message::user("hi"));
    assert_eq!(
        requests[1][2..],
        [
            Message::user("hi"),
            Message::assistant("echo: hi"),
            Message::user("second"),
        ]
    );

    session.close();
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

#[tokio::test]
async fn cancel_emits_cancelled_and_ends_the_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let core = Core::new(CoreConfig::new(Arc::new(HangingProvider)).with_data_dir(temp.path()));
    let workspace = std::env::current_dir().expect("current directory");
    let session = core
        .open_session(SessionOptions::new(workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let mut run = session.run("stop me").await.expect("run turn");

    let mut saw_delta = false;
    while let Some(event) = tokio::time::timeout(Duration::from_secs(1), run.next())
        .await
        .expect("timed out waiting for text delta")
    {
        if matches!(event, AgentEvent::Model(ModelEvent::TextDelta(_))) {
            saw_delta = true;
            break;
        }
    }
    assert!(
        saw_delta,
        "provider should emit a text delta before hanging"
    );

    run.cancel();
    let rest = tokio::time::timeout(Duration::from_secs(1), run.collect::<Vec<_>>())
        .await
        .expect("timed out waiting for cancellation");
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
    assert!(!rest
        .iter()
        .any(|event| matches!(event, AgentEvent::TurnFinished { .. })));

    session.close();
}

struct FailingProvider;

#[async_trait]
impl ModelProvider for FailingProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        Err(ModelError::Provider("boom".to_string()))
    }
}

#[tokio::test]
async fn provider_setup_error_becomes_an_error_event() {
    let temp = tempfile::tempdir().expect("tempdir");
    let core = Core::new(CoreConfig::new(Arc::new(FailingProvider)).with_data_dir(temp.path()));
    let workspace = std::env::current_dir().expect("current directory");
    let session = core
        .open_session(SessionOptions::new(workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let run = session.run("hi").await.expect("run turn");
    let events: Vec<AgentEvent> = run.collect().await;

    assert_eq!(events.len(), 2);
    let AgentEvent::TurnStarted { turn_id } = events[0] else {
        panic!("first event should be TurnStarted");
    };
    assert_eq!(
        events[1],
        AgentEvent::Error {
            turn_id,
            error: CoreError::Model(ModelError::Provider("boom".to_string())),
        }
    );

    session.close();
}

#[tokio::test]
async fn closing_session_prevents_new_turns() {
    let temp = tempfile::tempdir().expect("tempdir");
    let core = Core::new(CoreConfig::new(Arc::new(FailingProvider)).with_data_dir(temp.path()));
    let workspace = std::env::current_dir().expect("current directory");
    let session = core
        .open_session(SessionOptions::new(workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    session.close();
    assert!(session.is_closed());

    let error = match session.run("again").await {
        Ok(_) => panic!("closed session should reject a new turn"),
        Err(error) => error,
    };
    assert_eq!(error, CoreError::SessionClosed);
}

struct BurstProvider;

#[async_trait]
impl ModelProvider for BurstProvider {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        let mut events = Vec::with_capacity(302);
        events.push(ModelEvent::Started);
        for _ in 0..300 {
            events.push(ModelEvent::TextDelta("x".to_string()));
        }
        events.push(ModelEvent::Done {
            finish_reason: FinishReason::Stop,
            message: Message::assistant("done"),
            usage: None,
        });
        Ok(Box::pin(stream::iter(events)))
    }
}

#[tokio::test]
async fn full_event_channel_applies_backpressure_without_loss() {
    let temp = tempfile::tempdir().expect("tempdir");
    let core = Core::new(CoreConfig::new(Arc::new(BurstProvider)).with_data_dir(temp.path()));
    let workspace = std::env::current_dir().expect("current directory");
    let session = core
        .open_session(SessionOptions::new(workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let run = session.run("burst").await.expect("run turn");

    tokio::time::sleep(Duration::from_millis(20)).await;
    let events: Vec<AgentEvent> = run.collect().await;
    let text_count = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::Model(ModelEvent::TextDelta(_))))
        .count();
    assert_eq!(text_count, 300);
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::TurnFinished { .. })));
    session.close();
}


#[tokio::test]
async fn resume_repairs_interrupted_tool_calls_for_next_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path());
    let session_id = SessionId::from(7);
    let meta = SessionMeta {
        id: session_id,
        workspace: temp.path().to_path_buf(),
        access: SessionAccess::ReadOnly,
        root_session_id: None,
    };
    store.create_session(meta).await.expect("create session");
    store
        .append(
            session_id,
            SessionRecord::Message {
                turn_id: TurnId::from(1),
                message: StoredMessage {
                    role: Role::Assistant,
                    content: StoredContent::Text {
                        text: String::new(),
                    },
                    tool_calls: vec![
                        ToolCall::new("call-1", "exec", r#"{"argv":["echo","hi"]}"#),
                        ToolCall::new("call-2", "read_file", r#"{"path":"a.txt"}"#),
                    ],
                    tool_call_id: None,
                    images: Vec::new(),
                    tool_references: Vec::new(),
                    metadata: None,
                reasoning_content: None,
                reasoning_signature: None,},
            },
        )
        .await
        .expect("append dangling assistant");
    store
        .append(
            session_id,
            SessionRecord::Message {
                turn_id: TurnId::from(1),
                message: StoredMessage {
                    role: Role::Tool,
                    content: StoredContent::Text {
                        text: "partial result".to_string(),
                    },
                    tool_calls: Vec::new(),
                    tool_call_id: Some("call-1".to_string()),
                    images: Vec::new(),
                    tool_references: Vec::new(),
                    metadata: None,
                reasoning_content: None,
                reasoning_signature: None,},
            },
        )
        .await
        .expect("append existing result");

    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider: Arc<dyn ModelProvider> = Arc::new(ScriptedProvider {
        requests: Arc::clone(&requests),
    });
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path()));
    let session = core.resume_session(session_id).await.expect("resume");
    let _: Vec<AgentEvent> = session.run("next").await.expect("run").collect().await;
    let first = requests.lock().expect("requests").remove(0);
    let tool_messages: Vec<&Message> = first
        .iter()
        .filter(|message| message.role == Role::Tool)
        .collect();
    assert!(tool_messages
        .iter()
        .any(|message| message.tool_call_id.as_deref() == Some("call-1")
            && message.content == "partial result"));
    assert!(tool_messages
        .iter()
        .any(|message| message.tool_call_id.as_deref() == Some("call-2")
            && message.content.contains("中断")));
    assert_eq!(
        tool_messages
            .iter()
            .filter(|message| message.tool_call_id.as_deref() == Some("call-2"))
            .count(),
        1
    );
    assert_eq!(
        first
            .iter()
            .filter(|message| message.role == Role::Assistant && !message.tool_calls.is_empty())
            .count(),
        1
    );
    session.close();
    let resumed_again = core.resume_session(session_id).await.expect("resume again");
    let _: Vec<AgentEvent> = resumed_again
        .run("again")
        .await
        .expect("run again")
        .collect()
        .await;
    let second = requests.lock().expect("requests").remove(0);
    assert_eq!(
        second
            .iter()
            .filter(|message| {
                message.role == Role::Tool
                    && message.tool_call_id.as_deref() == Some("call-2")
                    && message.content.contains("中断")
            })
            .count(),
        1
    );
}


#[tokio::test]
async fn hidden_system_runtime_and_workspace_rules_are_injected_once_and_not_persisted() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("AGENTS.md"), "RULES_TEXT\n").expect("rules");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider: Arc<dyn ModelProvider> = Arc::new(ScriptedProvider {
        requests: Arc::clone(&requests),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_system_prompt("SYSTEM_TEXT")
            .with_runtime_context("RUNTIME_TEXT")
            .with_workspace_instructions(true),
    );
    let session = core
        .open_session(SessionOptions::new(
            workspace.clone(),
            SessionAccess::ReadWrite,
        ))
        .await
        .expect("open session");
    let session_id = session.id();
    let _: Vec<AgentEvent> = session.run("hi").await.expect("run").collect().await;
    let first = requests.lock().expect("requests").remove(0);
    let systems: Vec<&Message> = first
        .iter()
        .filter(|message| message.role == Role::System)
        .collect();
    assert_eq!(systems.len(), 5);
    assert_eq!(systems[0].content, "SYSTEM_TEXT");
    assert!(systems[1].content.contains("[运行时上下文]"));
    assert!(systems[1].content.contains(&workspace.display().to_string()));
    assert!(systems[1].content.contains("读写（read_write）"));
    assert!(systems[1].content.contains("RUNTIME_TEXT"));
    assert!(systems[2].content.contains("[工作区规则]"));
    assert!(systems[2].content.contains("RULES_TEXT"));
    assert!(systems[3].content.contains("[会话笔记]"));
    assert!(systems[4].content.contains("[运行时权限]"));
    assert!(systems[4].content.contains("限制在当前项目工作区内"));

    let store = JsonlSessionStore::new(temp.path().join("data"));
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load session")
        .expect("session exists");
    assert!(loaded
        .messages
        .iter()
        .all(|message| message.role != Role::System));
    session.close();
    let resumed = core.resume_session(session_id).await.expect("resume");
    let _: Vec<AgentEvent> = resumed
        .run("again")
        .await
        .expect("run again")
        .collect()
        .await;
    let second = requests.lock().expect("requests").remove(0);
    assert_eq!(
        second
            .iter()
            .filter(|message| message.role == Role::System)
            .count(),
        5
    );
    assert_eq!(
        second
            .iter()
            .filter(|message| message.content.contains("SYSTEM_TEXT"))
            .count(),
        1
    );
    assert_eq!(
        second
            .iter()
            .filter(|message| message.content.contains("RULES_TEXT"))
            .count(),
        1
    );
}


struct SteeringProvider {
    requests: Arc<Mutex<Vec<Vec<Message>>>>,
    started: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl ModelProvider for SteeringProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let index = {
            let mut requests = self.requests.lock().expect("requests lock");
            requests.push(request.messages.clone());
            requests.len() - 1
        };
        if index == 0 {
            self.started.notify_one();
            self.release.notified().await;
            let events = vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![ToolCall::new(
                        "call-1",
                        "glob",
                        r#"{"pattern":"*"}"#,
                    )]),
                    usage: Some(Usage::new(1, 1)),
                },
            ];
            return Ok(Box::pin(stream::iter(events)));
        }
        let events = vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("done"),
                usage: Some(Usage::new(2, 2)),
            },
        ];
        Ok(Box::pin(stream::iter(events)))
    }
}

#[tokio::test]
async fn steering_is_delivered_before_the_next_model_step() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let provider = Arc::new(SteeringProvider {
        requests: Arc::clone(&requests),
        started: Arc::clone(&started),
        release: Arc::clone(&release),
    });
    let core = Core::new(
        CoreConfig::new(provider).with_data_dir(temp.path().join("data")),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let run = session.run("original").await.expect("run");
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("first model request");
    session
        .steer("插话：先想想方案", Vec::new())
        .expect("steer running turn");
    release.notify_one();
    let events: Vec<AgentEvent> = tokio::time::timeout(Duration::from_secs(2), run.collect::<Vec<_>>())
        .await
        .expect("turn finishes");
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Steered { message, .. } if message.content == "插话：先想想方案"
    )));
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2);
    let second = &requests[1];
    let users: Vec<&str> = second
        .iter()
        .filter(|message| message.role == Role::User)
        .map(|message| message.content.as_str())
        .collect();
    assert_eq!(users, vec!["original", "插话：先想想方案"]);
    let tool_index = second
        .iter()
        .position(|message| message.role == Role::Tool)
        .expect("tool result");
    let steering_index = second
        .iter()
        .position(|message| message.role == Role::User && message.content == "插话：先想想方案")
        .expect("steering message");
    assert!(tool_index < steering_index);
    assert!(matches!(
        session.steer("late", Vec::new()),
        Err(agent_core::CoreError::NotRunning)
    ));
    session.close();
}


struct CapturingProvider {
    requests: Arc<Mutex<Vec<Vec<Message>>>>,
}

#[async_trait]
impl ModelProvider for CapturingProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests
            .lock()
            .expect("requests lock")
            .push(request.messages.clone());
        let events = vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("ok"),
                usage: Some(Usage::new(1, 1)),
            },
        ];
        Ok(Box::pin(stream::iter(events)))
    }
}

struct FullAccessApproval;

#[async_trait]
impl ApprovalHandler for FullAccessApproval {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }

    fn allows_outside_workspace(
        &self,
        _session_id: agent_core::SessionId,
        _root_session_id: Option<agent_core::SessionId>,
    ) -> bool {
        true
    }
}

#[tokio::test]
async fn full_access_policy_reaches_model_runtime_context() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(Arc::new(CapturingProvider {
            requests: Arc::clone(&requests),
        }))
        .with_data_dir(temp.path().join("data"))
        .with_runtime_context("测试运行时")
        .with_approval_handler(Arc::new(FullAccessApproval)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run("hi")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests lock");
    let system: String = requests[0]
        .iter()
        .filter(|message| message.role == Role::System)
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(system.contains("[运行时权限]"));
    assert!(system.contains("full_access（完全权限）"));
    assert!(system.contains("可以访问当前项目工作区之外的路径"));
    session.close();
}
