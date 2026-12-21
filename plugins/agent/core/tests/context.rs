use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, ContextPolicy, Core,
    CoreConfig, FinishReason, JsonlSessionStore, Message, ModelError, ModelEvent, ModelProvider,
    ModelRequest, ModelStream, Role, SessionAccess, SessionOptions, SessionRecord, SessionStore,
    Tool, ToolCall, ToolContext, ToolError, ToolOutput, ToolSpec, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

const SUMMARY_REQUEST_PREFIX: &str = "[[agent-core:summarize]]";

struct ContextProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    summary_text: String,
    reply_text: String,
    normal_usage: Usage,
    summary_usage: Usage,
}

#[async_trait]
impl ModelProvider for ContextProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.first().is_some_and(|message| {
            message.role == Role::System && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        let (message, usage) = if is_summary {
            (
                Message::assistant(self.summary_text.clone()),
                self.summary_usage,
            )
        } else {
            (
                Message::assistant(self.reply_text.clone()),
                self.normal_usage,
            )
        };
        let text = message.content.clone();
        self.requests.lock().expect("requests lock").push(request);
        let events = vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(text),
            ModelEvent::Usage(usage),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message,
                usage: Some(usage),
            },
        ];
        Ok(Box::pin(stream::iter(events)))
    }
}

#[tokio::test]
async fn compaction_summarizes_old_messages_and_resume_rebuilds_context() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_root = temp.path().join("data");
    let store = Arc::new(JsonlSessionStore::new(&data_root));
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SUMMARY_OF_OLD".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(50)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_session_store(store.clone())
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let long_first = format!("u1 {}", "A".repeat(400));

    let first_events: Vec<AgentEvent> = session
        .run(&long_first)
        .await
        .expect("first turn")
        .collect()
        .await;
    assert!(!first_events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    assert!(first_events.iter().any(|event| matches!(
        event,
        AgentEvent::Usage {
            turn_id,
            usage,
            session_usage,
        } if turn_id.get() == 1
            && *usage == Usage::new(2, 3)
            && *session_usage == Usage::new(2, 3)
    )));
    assert_eq!(session.usage(), Usage::new(2, 3));

    let second_events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second turn")
        .collect()
        .await;
    let compaction = second_events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Compaction {
                turn_id,
                tokens_before,
                tokens_after,
                summarized_messages,
                summary,
            } => Some((
                *turn_id,
                *tokens_before,
                *tokens_after,
                *summarized_messages,
                summary.clone(),
            )),
            _ => None,
        })
        .expect("compaction event");
    assert_eq!(compaction.0.get(), 2);
    assert!(compaction.1 > compaction.2);
    assert_eq!(compaction.3, 2);
    assert_eq!(compaction.4, "SUMMARY_OF_OLD");
    assert!(second_events.iter().any(|event| matches!(
        event,
        AgentEvent::Usage {
            turn_id,
            usage,
            session_usage,
        } if turn_id.get() == 2
            && *usage == Usage::new(12, 8)
            && *session_usage == Usage::new(14, 11)
    )));
    assert_eq!(session.usage(), Usage::new(14, 11));

    {
        let requests = provider.requests.lock().expect("requests lock");
        assert_eq!(requests.len(), 3);
        assert_eq!(
            requests[0].messages,
            vec![Message::user(long_first.clone())]
        );
        assert_eq!(requests[1].messages[0].role, Role::System);
        assert!(requests[1].messages[0]
            .content
            .starts_with(SUMMARY_REQUEST_PREFIX));
        assert!(requests[1].tools.is_empty());
        assert_eq!(
            requests[1].messages[1..],
            [
                Message::user(long_first.clone()),
                Message::assistant("assistant-reply"),
            ]
        );
        assert_eq!(requests[2].messages.len(), 2);
        assert_eq!(requests[2].messages[0].role, Role::System);
        assert!(requests[2].messages[0].content.contains("SUMMARY_OF_OLD"));
        assert_eq!(requests[2].messages[1], Message::user("u2"));
    }

    let loaded = store
        .load_session(session_id)
        .await
        .expect("load session")
        .expect("session exists");
    assert_eq!(loaded.messages.len(), 4);
    assert_eq!(loaded.messages[0].content, long_first);
    let summary_record = loaded
        .records
        .iter()
        .find_map(|record| match record {
            SessionRecord::Summary {
                turn_id,
                content,
                retained_from,
            } => Some((*turn_id, content.clone(), *retained_from)),
            _ => None,
        })
        .expect("summary record");
    assert_eq!(summary_record.0.get(), 2);
    assert_eq!(summary_record.1, "SUMMARY_OF_OLD");
    assert_eq!(summary_record.2, 2);
    let usage_records: Vec<Usage> = loaded
        .records
        .iter()
        .filter_map(|record| match record {
            SessionRecord::Usage { usage, .. } => Some(*usage),
            _ => None,
        })
        .collect();
    assert_eq!(
        usage_records,
        vec![Usage::new(2, 3), Usage::new(10, 5), Usage::new(2, 3)]
    );
    session.close();

    let resume_provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "UNUSED_SUMMARY".to_string(),
        reply_text: "resumed-reply".to_string(),
        normal_usage: Usage::new(1, 2),
        summary_usage: Usage::new(0, 0),
    });
    let resumed_core = Core::new(
        CoreConfig::new(resume_provider.clone())
            .with_session_store(store.clone())
            .with_context_policy(
                ContextPolicy::new(1_000_000).with_compaction_threshold(1_000_000),
            ),
    );
    let resumed = resumed_core
        .resume_session(session_id)
        .await
        .expect("resume session");
    assert_eq!(resumed.usage(), Usage::new(14, 11));
    let run = resumed.run("u3").await.expect("third turn");
    assert_eq!(run.turn_id().get(), 3);
    let third_events: Vec<AgentEvent> = run.collect().await;
    assert!(third_events.iter().any(|event| matches!(
        event,
        AgentEvent::Usage {
            turn_id,
            usage,
            session_usage,
        } if turn_id.get() == 3
            && *usage == Usage::new(1, 2)
            && *session_usage == Usage::new(15, 13)
    )));
    assert_eq!(resumed.usage(), Usage::new(15, 13));
    {
        let requests = resume_provider.requests.lock().expect("requests lock");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].messages.len(), 4);
        assert_eq!(requests[0].messages[0].role, Role::System);
        assert!(requests[0].messages[0].content.contains("SUMMARY_OF_OLD"));
        assert_eq!(
            requests[0].messages[1..],
            [
                Message::user("u2"),
                Message::assistant("assistant-reply"),
                Message::user("u3"),
            ]
        );
    }
    resumed.close();
}

#[tokio::test]
async fn compaction_honors_keep_recent_token_budget() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SUMMARY_TOKEN".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(1, 1),
        summary_usage: Usage::new(1, 1),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(50)
        .with_keep_recent_messages(0)
        .with_keep_recent_tokens(20);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let long_first = format!("u1 {}", "A".repeat(400));
    let _: Vec<AgentEvent> = session
        .run(&long_first)
        .await
        .expect("first turn")
        .collect()
        .await;
    let second_events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second turn")
        .collect()
        .await;
    let summarized = second_events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Compaction {
                summarized_messages,
                summary,
                ..
            } => Some((*summarized_messages, summary.clone())),
            _ => None,
        })
        .expect("compaction event");
    assert_eq!(summarized.0, 1);
    assert_eq!(summarized.1, "SUMMARY_TOKEN");

    let requests = provider.requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].messages.len(), 2);
    assert_eq!(requests[1].messages[1], Message::user(long_first));
    assert_eq!(requests[2].messages.len(), 3);
    assert_eq!(
        requests[2].messages[1],
        Message::assistant("assistant-reply")
    );
    assert_eq!(requests[2].messages[2], Message::user("u2"));
    session.close();
}

struct AutoApprove;

#[async_trait]
impl ApprovalHandler for AutoApprove {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

struct EchoTool;

#[async_trait]
impl Tool for EchoTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new("echo", "返回固定工具输出", json!({"type": "object"}))
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success("tool-output"))
    }
}

struct ToolThenSummaryProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

fn is_summary_request(request: &ModelRequest) -> bool {
    request.messages.first().is_some_and(|message| {
        message.role == Role::System && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
    })
}

#[async_trait]
impl ModelProvider for ToolThenSummaryProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let summary = is_summary_request(&request);
        let normal_index = {
            let mut requests = self.requests.lock().expect("requests lock");
            let index = requests
                .iter()
                .filter(|stored| !is_summary_request(stored))
                .count();
            requests.push(request);
            index
        };
        if summary {
            let usage = Usage::new(1, 1);
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("SUM"),
                    usage: Some(usage),
                },
            ])));
        }
        let usage = Usage::new(2, 2);
        if normal_index == 0 {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![ToolCall::new(
                        "call_1", "echo", "{}",
                    )]),
                    usage: Some(usage),
                },
            ])));
        }
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("final"),
                usage: Some(usage),
            },
        ])))
    }
}

#[tokio::test]
async fn compaction_does_not_orphan_tool_results() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ToolThenSummaryProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(20)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy)
            .with_tool(Arc::new(EchoTool))
            .with_approval_handler(Arc::new(AutoApprove)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session.run("hi").await.expect("run turn").collect().await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction {
            summarized_messages: 1,
            summary,
            ..
        } if summary == "SUM"
    )));

    let requests = provider.requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].messages.len(), 2);
    assert_eq!(requests[1].messages[1], Message::user("hi"));
    assert_eq!(requests[2].messages.len(), 3);
    assert_eq!(requests[2].messages[0].role, Role::System);
    assert!(requests[2].messages[0].content.contains("SUM"));
    assert_eq!(requests[2].messages[1].role, Role::Assistant);
    assert_eq!(requests[2].messages[1].tool_calls[0].name, "echo");
    assert_eq!(requests[2].messages[2].role, Role::Tool);
    assert_eq!(requests[2].messages[2].content, "tool-output");
    session.close();
}

#[test]
fn context_policy_exposes_configuration() {
    let policy = ContextPolicy::new(1_000)
        .with_context_window(2_000)
        .with_compaction_threshold(1_500)
        .with_keep_recent_messages(3)
        .with_keep_recent_tokens(400)
        .with_output_reserve_tokens(100)
        .with_headroom_tokens(200)
        .with_min_reclaim_tokens(30)
        .with_overflow_retries(2)
        .with_tool_result_prune(100, 60, 20)
        .with_spill_policy(300, 100, 50);
    assert_eq!(policy.context_window, 2_000);
    assert_eq!(policy.compaction_threshold, 1_500);
    assert_eq!(policy.keep_recent_messages, 3);
    assert_eq!(policy.keep_recent_tokens, 400);
    assert_eq!(policy.output_reserve_tokens, 100);
    assert_eq!(policy.headroom_tokens, 200);
    assert_eq!(policy.min_reclaim_tokens, 30);
    assert_eq!(policy.overflow_retries, 2);
    assert_eq!(policy.tool_result_prune_threshold_chars, 100);
    assert_eq!(policy.tool_result_prune_head_chars, 60);
    assert_eq!(policy.tool_result_prune_tail_chars, 20);
    assert_eq!(policy.spill_threshold_chars, 300);
    assert_eq!(policy.spill_preview_head_chars, 100);
    assert_eq!(policy.spill_preview_tail_chars, 50);
    let default = ContextPolicy::default();
    assert!(default.context_window > 0);
    assert!(default.compaction_threshold > 0);
    assert!(default.output_reserve_tokens > 0);
    assert!(default.headroom_tokens > 0);
    // DSH 风格：min(0.8W, W - O - B)；1M 窗口为 800k，保留预算 16%。
    let million = ContextPolicy::new(1_000_000);
    assert_eq!(million.compaction_threshold, 800_000);
    assert_eq!(million.keep_recent_tokens, 158_689);
    let tuned = ContextPolicy::new(128_000)
        .with_output_reserve_tokens(8_192)
        .with_headroom_tokens(64_000);
    assert_eq!(tuned.compaction_threshold, 55_808);
    assert_eq!(tuned.keep_recent_tokens, 19_169);
    assert_eq!(tuned.output_reserve_tokens, 8_192);
    assert_eq!(tuned.headroom_tokens, 64_000);
    let explicit = ContextPolicy::new(128_000)
        .with_compaction_threshold(1_000)
        .with_keep_recent_tokens(500)
        .with_min_reclaim_tokens(25)
        .with_headroom_tokens(64_000);
    assert_eq!(explicit.compaction_threshold, 1_000);
    assert_eq!(explicit.keep_recent_tokens, 500);
    assert_eq!(explicit.min_reclaim_tokens, 25);
    let resized = ContextPolicy::new(128_000).with_context_window(1_000_000);
    assert_eq!(resized.compaction_threshold, 800_000);
}

struct RetrySummaryProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    summary_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for RetrySummaryProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let summary = is_summary_request(&request);
        self.requests.lock().expect("requests lock").push(request);
        let (text, usage) = if summary {
            let mut calls = self.summary_calls.lock().expect("summary calls");
            *calls += 1;
            if *calls == 1 {
                (
                    "已确认全部按推荐。<｜｜DSML｜｜ calls>\n<｜｜DSML｜｜ invoke name=\"write_file\">x</｜｜DSML｜｜ invoke>\n</｜｜DSML｜｜ calls>".to_string(),
                    Usage::new(1, 1),
                )
            } else {
                ("VALID_RETRY_SUMMARY".to_string(), Usage::new(2, 1))
            }
        } else {
            ("assistant-reply".to_string(), Usage::new(1, 1))
        };
        let message = Message::assistant(text.clone());
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(text),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message,
                usage: Some(usage),
            },
        ])))
    }
}

#[tokio::test]
async fn compaction_retries_summary_with_tool_call_markup() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(RetrySummaryProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(50)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0);
    let core = Core::new(CoreConfig::new(provider.clone()).with_context_policy(policy));
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    session
        .run(&format!("u1 {}", "A".repeat(400)))
        .await
        .expect("first turn")
        .collect::<Vec<_>>()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second turn")
        .collect()
        .await;
    let compaction = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Compaction { summary, .. } => Some(summary),
            _ => None,
        })
        .expect("compaction event");
    assert_eq!(compaction, "VALID_RETRY_SUMMARY");
    assert_eq!(*provider.summary_calls.lock().expect("summary calls"), 2);
    assert!(events
        .iter()
        .all(|event| !matches!(event, AgentEvent::Error { .. })));
    session.close();
}


#[tokio::test]
async fn context_usage_uses_provider_anchor_when_not_lower_than_estimate() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(50_000, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(131_072);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run("hello")
        .await
        .expect("run")
        .collect()
        .await;
    let usage = session.context_usage().await;
    assert!(usage.tokens >= 50_000, "anchor tokens: {}", usage.tokens);
    assert!(usage.tokens < 51_000, "delta should stay small: {}", usage.tokens);
    assert_eq!(usage.window, 131_072);
    assert_eq!(usage.compaction_threshold, 57_344);
    session.close();
}

#[tokio::test]
async fn context_usage_falls_back_to_heuristic_when_provider_usage_is_too_low() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(ContextPolicy::new(131_072)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run("hello")
        .await
        .expect("run")
        .collect()
        .await;
    let usage = session.context_usage().await;
    assert!(usage.tokens > 2, "should use heuristic, got {}", usage.tokens);
    assert!(usage.tokens < 50_000);
    session.close();
}

struct HugeOutputTool;

#[async_trait]
impl Tool for HugeOutputTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "huge_output",
            "返回超大输出的测试工具",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success("A".repeat(400_000)))
    }
}

struct HugeCompactionProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for HugeCompactionProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.first().is_some_and(|message| {
            message.role == Role::System && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        self.requests.lock().expect("requests lock").push(request);
        if is_summary {
            let text = "SUMMARY_AFTER_HUGE".to_string();
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::TextDelta(text.clone()),
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(text),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let call_index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let index = *calls;
            *calls += 1;
            index
        };
        if call_index == 0 {
            let calls = vec![ToolCall::new("huge_1", "huge_output", "{}")];
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(calls),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let text = "done".to_string();
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(text.clone()),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(text),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn compaction_drops_oversized_retained_tool_outputs_and_bounds_summary_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(HugeCompactionProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(500)
        .with_keep_recent_messages(8)
        .with_keep_recent_tokens(100)
        .with_spill_policy(0, 0, 0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy)
            .with_tool(Arc::new(HugeOutputTool)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect huge output")
        .await
        .expect("run")
        .collect()
        .await;
    let compaction = events.iter().find_map(|event| match event {
        AgentEvent::Compaction {
            tokens_before,
            tokens_after,
            summary,
            ..
        } => Some((*tokens_before, *tokens_after, summary.clone())),
        _ => None,
    });
    let (tokens_before, tokens_after, summary) = compaction.expect("compaction event");
    assert_eq!(summary, "SUMMARY_AFTER_HUGE");
    assert!(
        tokens_before > tokens_after,
        "压缩后应明显变小：{tokens_before} -> {tokens_after}"
    );
    assert!(
        tokens_after < 2_000,
        "超大工具结果不应留在保留窗口：{tokens_after}"
    );
    let requests = requests.lock().expect("requests lock");
    let summary_request = requests
        .iter()
        .find(|request| {
            request.messages.first().is_some_and(|message| {
                message.role == Role::System && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .expect("summary request");
    let total_chars: usize = summary_request
        .messages
        .iter()
        .map(|message| message.content.len())
        .sum();
    assert!(
        total_chars < 20_000,
        "摘要请求应受字符预算限制：{total_chars}"
    );
    assert!(summary_request
        .messages
        .iter()
        .any(|message| message.content.contains("摘要输入已截断")));
    let final_request = requests.last().expect("final request");
    assert!(
        final_request
            .messages
            .iter()
            .all(|message| message.content.len() < 100_000),
        "压缩后的模型请求不应再包含超大工具正文"
    );
    session.close();
}

struct PruneOnlyProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
    summary_calls: Arc<Mutex<usize>>,
}

#[async_trait]
impl ModelProvider for PruneOnlyProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.first().is_some_and(|message| {
            message.role == Role::System && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        self.requests.lock().expect("requests lock").push(request);
        if is_summary {
            *self.summary_calls.lock().expect("summary calls") += 1;
            let text = "UNEXPECTED_SUMMARY".to_string();
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(text),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let call_index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let index = *calls;
            *calls += 1;
            index
        };
        let text = if call_index == 0 {
            let calls = vec![ToolCall::new("huge_1", "huge_output", "{}")];
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(calls),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        } else if call_index == 1 {
            "pruned done".to_string()
        } else {
            "resumed done".to_string()
        };
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(text.clone()),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(text),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn pressure_prunes_oversized_tool_results_without_summary_and_resume_reapplies() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let summary_calls = Arc::new(Mutex::new(0));
    let provider = Arc::new(PruneOnlyProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
        summary_calls: Arc::clone(&summary_calls),
    });
    let policy = ContextPolicy::new(20_000)
        .with_compaction_threshold(15_000)
        .with_keep_recent_tokens(8_000)
        .with_spill_policy(0, 0, 0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy)
            .with_tool(Arc::new(HugeOutputTool)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let events: Vec<AgentEvent> = session
        .run("inspect huge output")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    assert_eq!(*summary_calls.lock().expect("summary calls"), 0);
    {
        let requests = requests.lock().expect("requests lock");
        let second = requests.get(1).expect("second request");
        let tool = second
            .messages
            .iter()
            .find(|message| message.role == Role::Tool)
            .expect("tool result message");
        assert!(tool.content.contains("[... tool result middle pruned ...]"));
        assert!(tool.content.chars().count() < TOOL_RESULT_LIMIT);
        let spill_path = tool
            .content
            .split("full content saved to: ")
            .nth(1)
            .expect("prune spill locator")
            .split("; use read_file")
            .next()
            .expect("spill path");
        let saved = std::fs::read_to_string(spill_path).expect("pruned original spill file");
        assert_eq!(saved.chars().count(), 400_000);
    }
    session.close();

    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    assert!(
        loaded
            .records
            .iter()
            .any(|record| matches!(record, SessionRecord::ToolResultPruned { .. })),
        "应持久化修剪记录"
    );
    assert!(
        loaded
            .messages
            .iter()
            .any(|message| message.role == Role::Tool && message.content.len() > 100_000),
        "存储层仍保留原始工具结果供查看"
    );

    let resumed = core
        .resume_session(session_id)
        .await
        .expect("resume session");
    let resumed_events: Vec<AgentEvent> = resumed
        .run("after resume")
        .await
        .expect("resume run")
        .collect()
        .await;
    assert!(!resumed_events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().expect("requests lock");
    let last = requests.last().expect("last request");
    let tool = last
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("resumed tool result message");
    assert!(tool.content.contains("[... tool result middle pruned ...]"));
    assert!(tool.content.len() < 100_000);
    resumed.close();
}

const TOOL_RESULT_LIMIT: usize = 8_192;

struct OverflowRecoveryProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
    summary_calls: Arc<Mutex<usize>>,
}

#[async_trait]
impl ModelProvider for OverflowRecoveryProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.first().is_some_and(|message| {
            message.role == Role::System && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        self.requests.lock().expect("requests lock").push(request);
        if is_summary {
            *self.summary_calls.lock().expect("summary calls") += 1;
            let text = "OVERFLOW_SUMMARY".to_string();
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(text),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let call_index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let index = *calls;
            *calls += 1;
            index
        };
        if call_index == 0 {
            let calls = vec![ToolCall::new("huge_1", "huge_output", "{}")];
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(calls),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        if call_index == 1 {
            return Err(ModelError::ContextWindowExceeded(
                "HTTP 400: {\"error\":{\"message\":\"This model's maximum context length is 1048576 tokens. However, you requested 1301933 tokens.\"}}".to_string(),
            ));
        }
        let text = "recovered done".to_string();
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(text.clone()),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(text),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn context_overflow_prunes_compacts_and_retries_once() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let summary_calls = Arc::new(Mutex::new(0));
    let provider = Arc::new(OverflowRecoveryProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
        summary_calls: Arc::clone(&summary_calls),
    });
    let policy = ContextPolicy::new(1_000_000)
        .with_compaction_threshold(750_000)
        .with_spill_policy(0, 0, 0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy)
            .with_tool(Arc::new(HugeOutputTool)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect huge output")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. })),
        "溢出重试成功后不应报错：{events:?}"
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { summary, .. } if summary == "OVERFLOW_SUMMARY")));
    assert_eq!(*summary_calls.lock().expect("summary calls"), 1);
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 4, "工具调用、溢出失败、摘要、重试请求");
    let final_request = requests.last().expect("final request");
    assert!(final_request
        .messages
        .iter()
        .any(|message| message.content.contains("OVERFLOW_SUMMARY")));
    assert!(final_request
        .messages
        .iter()
        .all(|message| message.content.len() < 100_000));
    drop(requests);
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session.id())
        .await
        .expect("load")
        .expect("session");
    assert!(loaded
        .records
        .iter()
        .any(|record| matches!(record, SessionRecord::ToolResultPruned { .. })));
    assert!(!loaded
        .records
        .iter()
        .any(|record| matches!(record, SessionRecord::Error { .. })));
    session.close();
}

#[test]
fn model_error_classifies_context_window_exceeded() {
    let normalized = ModelError::ContextWindowExceeded(
        "HTTP 400: {\"error\":{\"message\":\"This model's maximum context length is 1048576 tokens.\"}}"
            .to_string(),
    );
    assert!(normalized.is_context_window_exceeded());
    let provider_text = ModelError::Provider(
        "HTTP 400: {\"error\":{\"message\":\"This model's maximum context length is 1048576 tokens.\"}}"
            .to_string(),
    );
    assert!(
        !provider_text.is_context_window_exceeded(),
        "会话层不能对未归一化的 Provider 文本做关键词猜测"
    );
    let other = ModelError::Provider("HTTP 400: invalid model".to_string());
    assert!(!other.is_context_window_exceeded());
    assert!(!ModelError::Transport("timeout".to_string()).is_context_window_exceeded());
}

#[tokio::test]
async fn compaction_uses_anchored_context_pressure() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(50_000, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(49_000)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let first: Vec<AgentEvent> = session
        .run("first")
        .await
        .expect("first")
        .collect()
        .await;
    assert!(!first.iter().any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let second: Vec<AgentEvent> = session
        .run("second")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(second
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    session.close();
}

struct TwoHugeToolsProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
    summary_calls: Arc<Mutex<usize>>,
}

#[async_trait]
impl ModelProvider for TwoHugeToolsProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::System && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        self.requests.lock().expect("requests lock").push(request);
        if is_summary {
            *self.summary_calls.lock().expect("summary calls") += 1;
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("UNEXPECTED_SUMMARY"),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let call_index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let index = *calls;
            *calls += 1;
            index
        };
        if call_index == 0 {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![
                        ToolCall::new("huge_a", "huge_output", "{}"),
                        ToolCall::new("huge_b", "huge_output", "{}"),
                    ]),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("done"),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn pressure_prunes_newest_tool_results_first_to_preserve_cache_prefix() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let summary_calls = Arc::new(Mutex::new(0));
    let provider = Arc::new(TwoHugeToolsProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
        summary_calls: Arc::clone(&summary_calls),
    });
    let policy = ContextPolicy::new(400_000)
        .with_compaction_threshold(150_000)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_spill_policy(0, 0, 0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy)
            .with_tool(Arc::new(HugeOutputTool)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let events: Vec<AgentEvent> = session
        .run("inspect two huge outputs")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    assert_eq!(*summary_calls.lock().expect("summary calls"), 0);
    {
        let requests = requests.lock().expect("requests lock");
        let second = requests.get(1).expect("second request");
        let first = second
            .messages
            .iter()
            .find(|message| {
                message.role == Role::Tool && message.tool_call_id.as_deref() == Some("huge_a")
            })
            .expect("first tool result");
        let latest = second
            .messages
            .iter()
            .find(|message| {
                message.role == Role::Tool && message.tool_call_id.as_deref() == Some("huge_b")
            })
            .expect("second tool result");
        assert_eq!(
            first.content.chars().count(),
            400_000,
            "较旧的工具结果应保持原样，避免无谓改写缓存前缀"
        );
        assert!(latest.content.contains("[... tool result middle pruned ...]"));
    }
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let pruned_ids: Vec<&str> = loaded
        .records
        .iter()
        .filter_map(|record| match record {
            SessionRecord::ToolResultPruned { tool_call_id, .. } => Some(tool_call_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(pruned_ids, vec!["huge_b"]);
    session.close();
}

struct MultiLineTool;

#[async_trait]
impl Tool for MultiLineTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "multi_line_tool",
            "返回多行大输出的测试工具",
            json!({"type": "object", "properties": {}, "additionalProperties": false}),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let mut output = String::new();
        for index in 0..2_000 {
            output.push_str(&format!("row-{index:04}-{}\n", "x".repeat(24)));
        }
        Ok(ToolOutput::success(output))
    }
}

struct AutoSpillProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for AutoSpillProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let call_index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let index = *calls;
            *calls += 1;
            index
        };
        if call_index == 0 {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![ToolCall::new(
                        "big_call",
                        "multi_line_tool",
                        "{}",
                    )]),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("done"),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

struct ReadbackProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    spill_path: String,
    normal_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for ReadbackProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let call_index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let index = *calls;
            *calls += 1;
            index
        };
        if call_index == 0 {
            let read_args = json!({
                "path": self.spill_path,
                "offset": 1_000,
                "limit": 2
            })
            .to_string();
            let grep_args = json!({"pattern": "row-1500", "path": self.spill_path}).to_string();
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![
                        ToolCall::new("read_call", "read_file", read_args),
                        ToolCall::new("grep_call", "grep", grep_args),
                    ]),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("readback done"),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn auto_spill_keeps_full_tool_output_readable_through_session_tools_and_cleans_up() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(MultiLineTool)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let events: Vec<AgentEvent> = session
        .run("inspect big output")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let spill_path = {
        let requests = requests.lock().expect("requests lock");
        let second = requests.get(1).expect("second request");
        let tool = second
            .messages
            .iter()
            .find(|message| message.role == Role::Tool)
            .expect("tool message");
        assert!(tool.content.contains("[... tool result spilled"));
        assert!(tool.content.chars().count() < 16_384);
        tool.content
            .split("full content saved to: ")
            .nth(1)
            .expect("spill locator")
            .split(" ...]")
            .next()
            .expect("spill path")
            .to_string()
    };
    let saved = std::fs::read_to_string(&spill_path).expect("spill file");
    assert_eq!(saved.lines().count(), 2_000);
    session.close();

    let readback_requests = Arc::new(Mutex::new(Vec::new()));
    let readback_provider = Arc::new(ReadbackProvider {
        requests: Arc::clone(&readback_requests),
        spill_path: spill_path.clone(),
        normal_calls: Mutex::new(0),
    });
    let readback_core = Core::new(
        CoreConfig::new(readback_provider).with_data_dir(&data_dir),
    );
    let resumed = readback_core
        .resume_session(session_id)
        .await
        .expect("resume session");
    let readback_events: Vec<AgentEvent> = resumed
        .run("read the spill file")
        .await
        .expect("readback run")
        .collect()
        .await;
    assert!(!readback_events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    {
        let requests = readback_requests.lock().expect("requests lock");
        let second = requests.get(1).expect("second readback request");
        let read_tool = second
            .messages
            .iter()
            .find(|message| {
                message.role == Role::Tool && message.tool_call_id.as_deref() == Some("read_call")
            })
            .expect("read_file result");
        assert!(
            read_tool.content.starts_with("row-0999-"),
            "会话 read_file 应能回读 spill：{}",
            read_tool.content
        );
        assert!(read_tool.content.contains("row-1000-"));
        assert!(read_tool.content.contains("total_lines=2000"));
        let grep_tool = second
            .messages
            .iter()
            .find(|message| {
                message.role == Role::Tool && message.tool_call_id.as_deref() == Some("grep_call")
            })
            .expect("grep result");
        assert!(
            grep_tool.content.contains("row-1500-"),
            "会话 grep 应能搜索 spill：{}",
            grep_tool.content
        );
    }
    resumed.close();
    assert!(readback_core
        .delete_session(session_id)
        .await
        .expect("delete session"));
    assert!(!std::path::Path::new(&spill_path).exists());
    assert!(!data_dir
        .join("context")
        .join("sessions")
        .join(session_id.to_string())
        .exists());
}

#[tokio::test]
async fn cache_aware_min_reclaim_skips_summary_that_cannot_pay_for_cache_rebuild() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(50)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(5_000);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let first: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(400)))
        .await
        .expect("first")
        .collect()
        .await;
    assert!(!first
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let second: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(!second
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let requests = provider.requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2, "不应发起注定达不到最小回收量的摘要请求");
    session.close();
}
