use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, CancelToken, ContextPolicy,
    Core, CoreConfig, CoreError, FinishReason, GrepTool, ImageInput, JobManager,
    JsonlSessionStore, Message,
    ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream, ReadFileTool, Redactor, Role,
    SessionAccess, SessionOptions, SessionRecord, SessionStore, Tool, ToolCall, ToolContext,
    ToolError, ToolOutput, ToolSpec, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

const SUMMARY_REQUEST_PREFIX: &str = "[[agent-core:summarize]]";

fn archive_dir_for(data_dir: &std::path::Path, session_id: &str) -> std::path::PathBuf {
    data_dir
        .join("context")
        .join("sessions")
        .join(session_id)
        .join("compacted-history")
}

fn read_archive_batches(dir: &std::path::Path) -> (Vec<std::path::PathBuf>, String) {
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .expect("archive dir")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("batch-"))
        })
        .collect();
    files.sort();
    let mut combined = String::new();
    for path in &files {
        combined.push_str(&std::fs::read_to_string(path).expect("batch file"));
    }
    (files, combined)
}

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
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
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
        normal_usage: Usage::new(0, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(10_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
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
    let long_first = format!("u1 {}", "A".repeat(2_000));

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
            && *usage == Usage::new(0, 3)
            && *session_usage == Usage::new(0, 3)
    )));
    assert_eq!(session.usage(), Usage::new(0, 3));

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
            && *usage == Usage::new(10, 8)
            && *session_usage == Usage::new(10, 11)
    )));
    assert_eq!(session.usage(), Usage::new(10, 11));

    {
        let requests = provider.requests.lock().expect("requests lock");
        assert_eq!(requests.len(), 3);
        assert_eq!(
            requests[0].messages,
            vec![Message::user(long_first.clone())]
        );
        assert_eq!(
            &requests[1].messages[..2],
            &[
                Message::user(long_first.clone()),
                Message::assistant("assistant-reply"),
            ]
        );
        let instruction = requests[1].messages.last().expect("summary instruction");
        assert_eq!(instruction.role, Role::User);
        assert!(instruction.content.starts_with(SUMMARY_REQUEST_PREFIX));
        assert_eq!(requests[1].tools, requests[0].tools);
        assert_eq!(requests[1].tool_choice, requests[0].tool_choice);
        assert_eq!(requests[2].messages.len(), 5);
        assert_eq!(requests[2].messages[0].role, Role::System);
        assert!(requests[2].messages[0].content.contains("SUMMARY_OF_OLD"));
        assert_eq!(requests[2].messages[1].role, Role::System);
        assert!(requests[2].messages[1]
            .content
            .starts_with("[压缩后活跃状态]"));
        assert_eq!(requests[2].messages[2].role, Role::System);
        assert!(requests[2].messages[2]
            .content
            .starts_with("[压缩前用户消息原文]"));
        assert_eq!(requests[2].messages[3].role, Role::User);
        assert!(requests[2].messages[3].content.starts_with("u1 "));
        assert!(requests[2].messages[3].content.contains("已按预算截断"));
        assert_eq!(requests[2].messages[4], Message::user("u2"));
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
                ..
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
        vec![Usage::new(0, 3), Usage::new(10, 5), Usage::new(0, 3)]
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
    assert_eq!(resumed.usage(), Usage::new(10, 11));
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
            && *session_usage == Usage::new(11, 13)
    )));
    assert_eq!(resumed.usage(), Usage::new(11, 13));
    {
        let requests = resume_provider.requests.lock().expect("requests lock");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].messages.len(), 7);
        assert_eq!(requests[0].messages[0].role, Role::System);
        assert!(requests[0].messages[0].content.contains("SUMMARY_OF_OLD"));
        assert_eq!(requests[0].messages[1].role, Role::System);
        assert!(requests[0].messages[1]
            .content
            .starts_with("[压缩后活跃状态]"));
        assert!(requests[0].messages[2]
            .content
            .starts_with("[压缩前用户消息原文]"));
        assert_eq!(requests[0].messages[3].role, Role::User);
        assert!(requests[0].messages[3].content.starts_with("u1 "));
        assert_eq!(
            requests[0].messages[4..],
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
async fn summary_request_is_prefix_of_last_routed_request_like_dsh() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "PREFIX_SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(10_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(2)
        .with_keep_recent_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone()).with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let long_first = format!("u1 {}", "A".repeat(2_000));
    let first: Vec<AgentEvent> = session
        .run(&long_first)
        .await
        .expect("first turn")
        .collect()
        .await;
    assert!(!first
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let second: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second turn")
        .collect()
        .await;
    assert!(second.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction {
            summarized_messages: 1,
            summary,
            ..
        } if summary == "PREFIX_SUMMARY"
    )));
    let requests = provider.requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 3);
    let previous = &requests[0];
    let summary = &requests[1];
    let instruction = summary.messages.last().expect("summary instruction");
    assert_eq!(instruction.role, Role::User);
    assert!(instruction.content.starts_with(SUMMARY_REQUEST_PREFIX));
    assert_eq!(
        &summary.messages[..summary.messages.len() - 1],
        previous.messages.as_slice(),
        "摘要请求除尾随指令外必须与最近一次正常请求逐字一致，才能复用提供方前缀缓存"
    );
    assert_eq!(summary.tools, previous.tools);
    assert_eq!(summary.tool_choice, previous.tool_choice);
    session.close();
}

#[tokio::test]
async fn checkpoints_chain_ids_window_ranges_and_budget_inputs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let store = Arc::new(JsonlSessionStore::new(temp.path().join("data")));
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "CHAIN_SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 1),
        summary_usage: Usage::new(1, 1),
    });
    let policy = ContextPolicy::new(10_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_session_store(store.clone())
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let long_first = format!("u1 {}", "A".repeat(2_000));
    for prompt in [long_first.as_str(), "u2", "u3"] {
        let _: Vec<AgentEvent> = session.run(prompt).await.expect("run").collect().await;
    }
    session.close();
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let total_messages = loaded.messages.len();
    let checkpoints: Vec<_> = loaded
        .records
        .iter()
        .filter_map(|record| match record {
            SessionRecord::Summary {
                checkpoint: Some(checkpoint),
                ..
            } => Some(checkpoint.clone()),
            _ => None,
        })
        .collect();
    assert!(checkpoints.len() >= 2, "应连续产生检查点：{checkpoints:?}");
    for (index, checkpoint) in checkpoints.iter().enumerate() {
        assert_eq!(checkpoint.summary_id, index as u64 + 1);
        assert_eq!(
            checkpoint.previous_summary_id,
            (index > 0).then_some(index as u64)
        );
        assert!(checkpoint.summarized_count > 0);
        assert!(checkpoint.window_tail_count > 0);
        assert!(
            checkpoint.summarized_from + checkpoint.summarized_count <= total_messages,
            "检查点范围必须使用稳定消息序号"
        );
        let budget = checkpoint.budget_inputs.as_ref().expect("budget inputs");
        assert_eq!(budget.context_window, 10_000);
        assert_eq!(budget.algorithm_version, 1);
    }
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
        normal_usage: Usage::new(0, 1),
        summary_usage: Usage::new(1, 1),
    });
    let policy = ContextPolicy::new(10_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(0)
        .with_keep_recent_tokens(20)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let long_first = format!("u1 {}", "A".repeat(2_000));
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
    let last = requests[1].messages.last().expect("summary instruction");
    assert_eq!(last.role, Role::User);
    assert!(last.content.starts_with(SUMMARY_REQUEST_PREFIX));
    assert!(requests[1].messages.iter().any(|message| {
        message.role == Role::User && message.content.starts_with("u1 ")
    }));
    assert_eq!(
        requests[2].messages.len(),
        8,
        "compacted request: {:#?}",
        requests[2].messages
    );
    assert!(requests[2].messages[0]
        .content
        .starts_with("[会话笔记]"));
    assert!(requests[2].messages[1]
        .content
        .starts_with("[运行时权限]"));
    assert!(requests[2].messages[2].content.contains("SUMMARY_TOKEN"));
    assert!(requests[2].messages[3]
        .content
        .starts_with("[压缩后活跃状态]"));
    assert!(requests[2].messages[4]
        .content
        .starts_with("[压缩前用户消息原文]"));
    assert_eq!(requests[2].messages[5].role, Role::User);
    assert!(requests[2].messages[5].content.starts_with("u1 "));
    assert!(requests[2].messages[5].content.contains("已按预算截断"));
    assert_eq!(
        requests[2].messages[6],
        Message::assistant("assistant-reply")
    );
    assert_eq!(requests[2].messages[7], Message::user("u2"));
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
    request.messages.iter().any(|message| {
        message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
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
        let usage = Usage::new(0, 2);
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
    let policy = ContextPolicy::new(10_000)
        .with_compaction_threshold(20)
        .with_profitable_compaction_guard(false)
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
    let prompt = format!("hi {}", "A".repeat(1_000));
    let events: Vec<AgentEvent> = session
        .run(prompt.clone())
        .await
        .expect("run turn")
        .collect()
        .await;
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
    assert_eq!(requests[1].messages.len(), 4);
    assert_eq!(requests[1].messages[0].role, Role::System);
    assert_eq!(requests[1].messages[1].role, Role::System);
    assert_eq!(requests[1].messages[2], Message::user(prompt));
    assert_eq!(requests[1].messages[3].role, Role::User);
    assert!(requests[1].messages[3]
        .content
        .starts_with(SUMMARY_REQUEST_PREFIX));
    assert_eq!(requests[2].messages.len(), 8);
    assert_eq!(requests[2].messages[0].role, Role::System);
    assert!(requests[2].messages[0].content.starts_with("[会话笔记]"));
    assert!(requests[2].messages[1]
        .content
        .starts_with("[运行时权限]"));
    assert!(requests[2].messages[2].content.contains("SUM"));
    assert!(requests[2].messages[3]
        .content
        .starts_with("[压缩后活跃状态]"));
    assert!(requests[2].messages[4]
        .content
        .starts_with("[压缩前用户消息原文]"));
    assert_eq!(requests[2].messages[5].role, Role::User);
    assert!(requests[2].messages[5].content.starts_with("hi "));
    assert_eq!(requests[2].messages[6].role, Role::Assistant);
    assert_eq!(requests[2].messages[6].tool_calls[0].name, "echo");
    assert_eq!(requests[2].messages[7].role, Role::Tool);
    assert_eq!(requests[2].messages[7].content, "tool-output");
    session.close();
}

#[test]
fn context_policy_exposes_configuration() {
    let policy = ContextPolicy::new(1_000)
        .with_context_window(2_000)
        .with_compaction_threshold(1_500)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(3)
        .with_keep_recent_tokens(400)
        .with_keep_user_message_tokens(300)
        .with_output_reserve_tokens(100)
        .with_headroom_tokens(200)
        .with_min_reclaim_tokens(30)
        .with_overflow_retries(2)
        .with_tool_result_prune(100, 60, 20)
        .with_spill_policy(300, 100, 50)
        .with_skill_limits(500, 200)
        .with_session_notes_max_chars(700)
        .with_summary_max_retries(3);
    assert_eq!(policy.context_window, 2_000);
    assert_eq!(policy.compaction_threshold, 1_500);
    assert_eq!(policy.keep_recent_messages, 3);
    assert_eq!(policy.keep_recent_tokens, 400);
    assert_eq!(policy.keep_user_message_tokens, 300);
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
    assert_eq!(policy.skill_max_chars, 500);
    assert_eq!(policy.skill_reload_budget_chars, 200);
    assert_eq!(policy.session_notes_max_chars, 700);
    assert_eq!(policy.summary_max_retries, 3);
    let default = ContextPolicy::default();
    assert!(default.context_window > 0);
    assert!(default.compaction_threshold > 0);
    assert!(default.output_reserve_tokens > 0);
    assert!(default.headroom_tokens > 0);
    assert_eq!(default.skill_max_chars, 32_000);
    assert_eq!(default.skill_reload_budget_chars, 0);
    assert_eq!(default.session_notes_max_chars, 32_768);
    assert_eq!(default.summary_max_retries, 2);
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
        .with_profitable_compaction_guard(false)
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
            ("assistant-reply".to_string(), Usage::new(0, 1))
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
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0);
    let core = Core::new(CoreConfig::new(provider.clone()).with_context_policy(policy));
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    session
        .run(&format!("u1 {}", "A".repeat(2_000)))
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
async fn context_usage_uses_provider_anchor_when_usage_exceeds_estimate() {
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
    assert_eq!(usage.compaction_threshold, 101_035);
    session.close();
}

#[tokio::test]
async fn context_usage_anchor_corrects_estimate_downward_and_resets() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(20_000, 3),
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
    let anchored = session.context_usage().await;
    assert!(
        anchored.tokens >= 20_000,
        "anchor tokens: {}",
        anchored.tokens
    );
    assert!(
        anchored.tokens < 21_000,
        "delta should stay small: {}",
        anchored.tokens
    );
    session.set_context_policy(ContextPolicy::new(131_072));
    let reset = session.context_usage().await;
    assert!(
        reset.tokens < 20_000,
        "reset should fall back to heuristic: {}",
        reset.tokens
    );
    session.close();
}

#[tokio::test]
async fn context_usage_falls_back_to_heuristic_when_provider_usage_is_zero() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 3),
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
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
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
                    usage: Some(Usage::new(0, 1)),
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
                usage: Some(Usage::new(0, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn current_turn_huge_tool_output_is_pruned_before_request() {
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
        .with_profitable_compaction_guard(false)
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
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, .. } if kind == "tool_result_pruned"
    )));
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2, "工具调用 + 修剪后的最终请求");
    let final_request = requests.last().expect("final request");
    let tool = final_request
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(tool.content.len() < 20_000, "{}", tool.content.len());
    assert!(tool.content.contains("tool result middle pruned"));
    assert!(tool.content.contains("full content saved to:"));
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
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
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
        .with_profitable_compaction_guard(false)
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
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance {
            kind,
            spill_path: Some(_),
            at_ms,
            ..
        } if kind == "tool_result_pruned" && *at_ms > 0
    )));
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
        loaded.records.iter().any(|record| matches!(
            record,
            SessionRecord::ContextMaintenance {
                kind,
                spill_path: Some(_),
                at_ms,
                ..
            } if kind == "tool_result_pruned" && *at_ms > 0
        )),
        "应持久化上下文维护审计记录"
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
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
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
async fn context_overflow_prunes_and_retries_once() {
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
        .with_profitable_compaction_guard(false)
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
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, .. } if kind == "overflow_recovery"
    )));
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    assert_eq!(*summary_calls.lock().expect("summary calls"), 0);
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 3, "工具调用、溢出失败、修剪后的重试请求");
    let final_request = requests.last().expect("final request");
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
        .with_profitable_compaction_guard(false)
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
        .run(format!("first {}", "A".repeat(2_000)))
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
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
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
        .with_profitable_compaction_guard(false)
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
    let original_path = data_dir
        .join("context")
        .join("sessions")
        .join(session_id.to_string())
        .join("spill-originals")
        .join(
            std::path::Path::new(&spill_path)
                .file_name()
                .expect("spill file name"),
        );
    assert!(original_path.is_file(), "持久原文应与会话缓存同级保存");
    assert!(readback_core
        .delete_session(session_id)
        .await
        .expect("delete session"));
    assert!(!std::path::Path::new(&spill_path).exists());
    assert!(!original_path.exists(), "删除会话应一并删除持久原文");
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
        .with_profitable_compaction_guard(false)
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
        .run(format!("u1 {}", "A".repeat(2_000)))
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

#[tokio::test]
async fn summary_template_contains_fixed_sections_and_reuses_hot_prefix() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "STRUCTURED_SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_system_prompt("STATIC_PREFIX")
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(2_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "STRUCTURED_SUMMARY"
    )));
    let requests = provider.requests.lock().expect("requests lock");
    let main_request = &requests[0];
    let summary_request = requests
        .iter()
        .find(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::User
                    && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .expect("summary request");
    let instruction_index = summary_request
        .messages
        .iter()
        .position(|message| {
            message.role == Role::User
                && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        })
        .expect("summary instruction");
    let static_prefix_len = main_request
        .messages
        .iter()
        .take_while(|message| message.role == Role::System)
        .count();
    assert_eq!(
        instruction_index,
        summary_request.messages.len() - 1,
        "精确模式应把待摘要旧消息原文放在摘要指令之前，指令作为新后缀"
    );
    assert!(instruction_index > static_prefix_len + 1);
    assert_eq!(
        &summary_request.messages[..static_prefix_len],
        &main_request.messages[..static_prefix_len]
    );
    assert!(summary_request.messages[static_prefix_len]
        .content
        .starts_with("u1 "));
    assert!(summary_request
        .messages
        .iter()
        .any(|message| message.content == "assistant-reply"));
    assert_eq!(summary_request.messages[0].content, "STATIC_PREFIX");
    assert_eq!(summary_request.tools, main_request.tools);
    assert_eq!(summary_request.tool_choice, main_request.tool_choice);
    let instruction = &summary_request.messages[instruction_index].content;
    for section in [
        "## 目标与用户约束",
        "## 已确认结论与决策",
        "## 关键事实与精确标识",
        "## 文件与路径",
        "## 命令与结果",
        "## 未解决问题与下一步",
        "## 已加载技能与工具状态",
    ] {
        assert!(instruction.contains(section), "摘要模板缺少章节：{section}");
    }
    session.close();
}

#[tokio::test]
async fn summary_request_falls_back_to_bounded_when_exact_prefix_exceeds_safe_limit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "FALLBACK_SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(6_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_system_prompt("STATIC_PREFIX")
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(10_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "FALLBACK_SUMMARY"
    )));
    let requests = provider.requests.lock().expect("requests lock");
    let main_request = &requests[0];
    let summary_request = requests
        .iter()
        .find(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::User
                    && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .expect("summary request");
    let instruction_index = summary_request
        .messages
        .iter()
        .position(|message| {
            message.role == Role::User
                && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        })
        .expect("summary instruction");
    let static_prefix_len = main_request
        .messages
        .iter()
        .take_while(|message| message.role == Role::System)
        .count();
    assert_eq!(instruction_index, summary_request.messages.len() - 1);
    assert_eq!(
        &summary_request.messages[..static_prefix_len],
        &main_request.messages[..static_prefix_len]
    );
    let old_user = summary_request
        .messages
        .iter()
        .find(|message| message.role == Role::User && message.content.starts_with("u1 "))
        .expect("bounded old user");
    assert!(old_user.content.contains("摘要输入已截断"));
    assert!(old_user.content.chars().count() < 10_000);
    session.close();
}

#[tokio::test]
async fn summary_request_reuses_previous_summary_and_active_state_as_exact_prefix() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "EXACT_SUMMARY".to_string(),
        reply_text: format!("assistant-reply {}", "x".repeat(400)),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_system_prompt("STATIC_PREFIX")
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    for prompt in [format!("u1 {}", "A".repeat(300)), "u2".to_string(), "u3".to_string()] {
        let _: Vec<AgentEvent> = session.run(prompt).await.expect("run").collect().await;
    }
    let requests = provider.requests.lock().expect("requests lock");
    let summary_requests: Vec<&ModelRequest> = requests
        .iter()
        .filter(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::User
                    && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .collect();
    assert!(
        summary_requests.len() >= 2,
        "应至少发生两次摘要压缩：{}",
        summary_requests.len()
    );
    let summary_request = summary_requests.last().expect("last summary request");
    let main_request = &requests[0];
    let static_prefix_len = main_request
        .messages
        .iter()
        .take_while(|message| message.role == Role::System)
        .count();
    let instruction_index = summary_request
        .messages
        .iter()
        .position(|message| {
            message.role == Role::User
                && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        })
        .expect("summary instruction");
    assert_eq!(instruction_index, summary_request.messages.len() - 1);
    assert_eq!(
        &summary_request.messages[..static_prefix_len],
        &main_request.messages[..static_prefix_len]
    );
    assert!(summary_request.messages[static_prefix_len]
        .content
        .starts_with("[会话压缩摘要]"));
    assert!(summary_request.messages[static_prefix_len]
        .content
        .contains("EXACT_SUMMARY"));
    assert!(summary_request.messages[static_prefix_len + 1]
        .content
        .starts_with("[压缩后活跃状态]"));
    assert!(summary_request.messages[static_prefix_len + 2..instruction_index]
        .iter()
        .any(|message| message.role == Role::User && message.content == "u2"));
    assert!(summary_request.messages[static_prefix_len + 2..instruction_index]
        .iter()
        .any(|message| message.role == Role::Assistant
            && message.content.starts_with("assistant-reply ")));
    assert_eq!(summary_request.tools, main_request.tools);
    assert_eq!(summary_request.tool_choice, main_request.tool_choice);
    session.close();
}

struct OverflowSummaryProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    summary_calls: Mutex<usize>,
    normal_calls: Mutex<usize>,
    overflow: bool,
    overflow_via_stream: bool,
}

#[async_trait]
impl ModelProvider for OverflowSummaryProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        self.requests.lock().expect("requests lock").push(request);
        if is_summary {
            let mut calls = self.summary_calls.lock().expect("summary calls");
            let index = *calls;
            *calls += 1;
            if index == 0 {
                if self.overflow {
                    if self.overflow_via_stream {
                        return Ok(Box::pin(stream::iter(vec![
                            ModelEvent::Started,
                            ModelEvent::Error(ModelError::ContextWindowExceeded(
                                "摘要请求流内超限".to_string(),
                            )),
                        ])));
                    }
                    return Err(ModelError::ContextWindowExceeded(
                        "摘要请求超限".to_string(),
                    ));
                }
                return Err(ModelError::Provider("摘要请求临时失败".to_string()));
            }
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("RETRY_SUMMARY"),
                    usage: Some(Usage::new(2, 1)),
                },
            ])));
        }
        let mut calls = self.normal_calls.lock().expect("normal calls");
        let index = *calls;
        *calls += 1;
        let text = if index == 0 { "assistant-one" } else { "assistant-two" };
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(text),
                usage: Some(Usage::new(0, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn summary_request_overflow_shrinks_budget_and_retries() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(OverflowSummaryProvider {
        requests: Arc::clone(&requests),
        summary_calls: Mutex::new(0),
        normal_calls: Mutex::new(0),
        overflow: true,
        overflow_via_stream: false,
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(6_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "RETRY_SUMMARY"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance {
            kind,
            tokens_before: Some(_),
            tokens_after: Some(_),
            chars_before: Some(_),
            chars_after: Some(_),
            ..
        } if kind == "summary_recovered"
    )));
    assert_eq!(*provider.summary_calls.lock().expect("summary calls"), 2);
    let requests = requests.lock().expect("requests lock");
    let summary_requests: Vec<&ModelRequest> = requests
        .iter()
        .filter(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::User
                    && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .collect();
    assert_eq!(summary_requests.len(), 2);
    let first_instruction = summary_requests[0]
        .messages
        .iter()
        .position(|message| {
            message.role == Role::User
                && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        })
        .expect("first instruction");
    assert_eq!(
        first_instruction,
        summary_requests[0].messages.len() - 1,
        "首次摘要应使用精确历史前缀，指令在最后"
    );
    let second_instruction = summary_requests[1]
        .messages
        .iter()
        .position(|message| {
            message.role == Role::User
                && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        })
        .expect("second instruction");
    assert_eq!(
        second_instruction,
        summary_requests[1].messages.len() - 1,
        "失败重试应保留截断后的历史前缀，指令仍作为最后一条 user 消息追加"
    );
    assert!(
        !summary_requests[0].tools.is_empty(),
        "非 overflow 的首次摘要应继续携带工具定义以复用主请求前缀"
    );
    assert!(
        summary_requests[1].tools.is_empty(),
        "摘要请求因上下文超限失败后，重试必须去掉 tools"
    );
    assert_eq!(
        summary_requests[1].tool_choice,
        summary_requests[0].tool_choice
    );
    assert!(
        summary_requests[0].options.max_output_tokens.is_some(),
        "摘要请求应带输出上限"
    );
    assert!(summary_requests[1].options.max_output_tokens.is_some());
    assert!(
        summary_requests[1].options.max_output_tokens
            <= summary_requests[0].options.max_output_tokens,
        "溢出重试的输出上限不得放宽"
    );
    let second_instruction_text = &summary_requests[1].messages[second_instruction].content;
    assert!(
        second_instruction_text.contains("上下文窗口超限")
            && second_instruction_text.contains("去掉工具定义"),
        "溢出重试应附加针对性说明：{second_instruction_text}"
    );
    let first_old = summary_requests[0]
        .messages
        .iter()
        .find(|message| message.role == Role::User)
        .expect("first old user");
    let second_old = summary_requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::User)
        .expect("second old user");
    assert!(
        second_old.content.chars().count() < first_old.content.chars().count(),
        "摘要请求溢出后应缩小输入预算"
    );
    assert!(summary_requests[1].messages.iter().any(|message| {
        message.content.contains("摘要输入已截断")
    }));
    session.close();
}

#[tokio::test]
async fn summary_request_stream_overflow_removes_tools_and_retries() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(OverflowSummaryProvider {
        requests: Arc::clone(&requests),
        summary_calls: Mutex::new(0),
        normal_calls: Mutex::new(0),
        overflow: true,
        overflow_via_stream: true,
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(6_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "RETRY_SUMMARY"
    )));
    let requests = requests.lock().expect("requests lock");
    let summary_requests: Vec<&ModelRequest> = requests
        .iter()
        .filter(|request| is_summary_request(request))
        .collect();
    assert_eq!(summary_requests.len(), 2);
    assert!(!summary_requests[0].tools.is_empty());
    assert!(
        summary_requests[1].tools.is_empty(),
        "流内上下文超限后的摘要重试也必须去掉 tools"
    );
    assert!(summary_requests[1].options.max_output_tokens.is_some());
    let instruction = summary_requests[1]
        .messages
        .last()
        .expect("retry instruction")
        .content
        .clone();
    assert!(
        instruction.contains("上下文窗口超限") && instruction.contains("去掉工具定义"),
        "{instruction}"
    );
    session.close();
}

struct ShrinkRetryProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    summary_calls: Mutex<usize>,
    normal_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for ShrinkRetryProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        self.requests.lock().expect("requests lock").push(request);
        if is_summary {
            let mut calls = self.summary_calls.lock().expect("summary calls");
            let index = *calls;
            *calls += 1;
            let text = if index == 0 {
                "S".repeat(5_000)
            } else {
                "SHRUNK_SUMMARY".to_string()
            };
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(text),
                    usage: Some(Usage::new(2, 1)),
                },
            ])));
        }
        let mut calls = self.normal_calls.lock().expect("normal calls");
        let index = *calls;
        *calls += 1;
        let text = if index == 0 { "assistant-one" } else { "assistant-two" };
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(text),
                usage: Some(Usage::new(0, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn summary_non_overflow_failure_also_shrinks_input_budget() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(OverflowSummaryProvider {
        requests: Arc::clone(&requests),
        summary_calls: Mutex::new(0),
        normal_calls: Mutex::new(0),
        overflow: false,
        overflow_via_stream: false,
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(6_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "RETRY_SUMMARY"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance {
            kind,
            tokens_before: Some(_),
            tokens_after: Some(_),
            chars_before: Some(_),
            chars_after: Some(_),
            ..
        } if kind == "summary_recovered"
    )));
    assert_eq!(*provider.summary_calls.lock().expect("summary calls"), 2);
    let requests = requests.lock().expect("requests lock");
    let summary_requests: Vec<&ModelRequest> = requests
        .iter()
        .filter(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::User
                    && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .collect();
    assert_eq!(summary_requests.len(), 2);
    assert_eq!(summary_requests[1].tools, summary_requests[0].tools);
    let first_old = summary_requests[0]
        .messages
        .iter()
        .find(|message| message.role == Role::User)
        .expect("first old user");
    let second_old = summary_requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::User)
        .expect("second old user");
    assert!(
        second_old.content.chars().count() < first_old.content.chars().count(),
        "普通摘要请求失败后也应缩小输入预算"
    );
    session.close();
}

#[tokio::test]
async fn summary_shrink_validation_retries_with_shorter_instruction() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ShrinkRetryProvider {
        requests: Arc::clone(&requests),
        summary_calls: Mutex::new(0),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_summary_max_retries(2);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(2_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "SHRUNK_SUMMARY"
    )));
    assert_eq!(*provider.summary_calls.lock().expect("summary calls"), 2);
    let requests = requests.lock().expect("requests lock");
    let summary_requests: Vec<&ModelRequest> = requests
        .iter()
        .filter(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::User
                    && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .collect();
    assert_eq!(summary_requests.len(), 2);
    assert!(summary_requests[1].messages.iter().any(|message| {
        message.content.contains("上一次摘要没有明显缩短上下文")
    }));
    session.close();
}

struct SkillCompactionProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for SkillCompactionProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        self.requests.lock().expect("requests lock").push(request);
        if is_summary {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("COMPACTED_SUMMARY"),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let mut calls = self.normal_calls.lock().expect("normal calls");
        let index = *calls;
        *calls += 1;
        if index == 0 {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![
                        ToolCall::new(
                            "skill_call",
                            "Skill",
                            json!({"name": "demo"}).to_string(),
                        ),
                        ToolCall::new(
                            "read_call",
                            "read_file",
                            json!({"path": "notes.txt"}).to_string(),
                        ),
                    ]),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let text = if index == 1 {
            "after-skill"
        } else {
            "compaction-done"
        };
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(text),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

fn write_demo_skill(skills: &std::path::Path) {
    let dir = skills.join("demo");
    std::fs::create_dir_all(&dir).expect("skill dir");
    std::fs::write(
        dir.join("SKILL.md"),
        format!(
            "---\nname: demo\ndescription: demo skill\n---\n# Demo\n{}\n",
            "DEMO_SKILL_BODY ".repeat(40)
        ),
    )
    .expect("skill file");
}

#[tokio::test]
async fn active_state_reinjects_paths_skills_notes_and_survives_resume() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("notes.txt"), "project notes").expect("notes.txt");
    let skills = temp.path().join("skills");
    write_demo_skill(&skills);
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(SkillCompactionProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(64_000)
        .with_compaction_threshold(200)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_skill_limits(120, 500);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_skill_root(&skills)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(3_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run(format!("u2 {}", "B".repeat(1_000)))
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "COMPACTED_SUMMARY"
    )));
    let notes_path = data_dir
        .join("context")
        .join("sessions")
        .join(session_id.to_string())
        .join("notes.md");
    {
        let requests = requests.lock().expect("requests lock");
        let final_request = requests.last().expect("final request");
        let active_state = final_request
            .messages
            .iter()
            .find(|message| message.content.starts_with("[压缩后活跃状态]"))
            .expect("active state system message");
        assert!(active_state.content.contains("notes.txt"));
        assert!(active_state.content.contains("### 技能 demo"));
        assert!(active_state.content.contains("DEMO_SKILL_BODY"));
        assert!(active_state.content.contains("会话笔记"));
        assert!(active_state.content.contains(&notes_path.display().to_string()));
        assert!(active_state.content.contains("最近用户消息/约束"));
    }
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let (active_state, checkpoint) = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                active_state,
                checkpoint,
                ..
            } => Some((active_state.clone(), checkpoint.clone())),
            _ => None,
        })
        .expect("summary record");
    let active_state = active_state.expect("persisted active state");
    assert!(active_state.contains("### 技能 demo"));
    assert!(active_state.contains(&notes_path.display().to_string()));
    assert!(checkpoint
        .expect("checkpoint")
        .loaded_skills
        .contains(&"demo".to_string()));
    session.close();

    let resumed_requests = Arc::new(Mutex::new(Vec::new()));
    let resumed_provider = Arc::new(ContextProvider {
        requests: Arc::clone(&resumed_requests),
        summary_text: "UNUSED".to_string(),
        reply_text: "resumed-reply".to_string(),
        normal_usage: Usage::new(1, 1),
        summary_usage: Usage::new(0, 0),
    });
    let resumed_core = Core::new(
        CoreConfig::new(resumed_provider)
            .with_data_dir(&data_dir)
            .with_skill_root(&skills),
    );
    let resumed = resumed_core
        .resume_session(session_id)
        .await
        .expect("resume");
    let _: Vec<AgentEvent> = resumed
        .run("after-resume")
        .await
        .expect("resume run")
        .collect()
        .await;
    let resumed_requests = resumed_requests.lock().expect("requests lock");
    let request = resumed_requests.first().expect("resumed request");
    assert!(request
        .messages
        .iter()
        .any(|message| message.content.contains("COMPACTED_SUMMARY")));
    let active = request
        .messages
        .iter()
        .find(|message| message.content.starts_with("[压缩后活跃状态]"))
        .expect("restored active state");
    assert!(active.content.contains("### 技能 demo"));
    assert!(active.content.contains(&notes_path.display().to_string()));
    resumed.close();
}

#[tokio::test]
async fn active_state_lists_skill_names_and_paths_without_bodies_when_reload_budget_is_zero() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let skills = temp.path().join("skills");
    write_demo_skill(&skills);
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(SkillCompactionProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(64_000)
        .with_compaction_threshold(200)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_skill_limits(120, 0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_skill_root(&skills)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(3_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run(format!("u2 {}", "B".repeat(1_000)))
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "COMPACTED_SUMMARY"
    )));
    let requests = requests.lock().expect("requests lock");
    let active_state = requests
        .last()
        .expect("final request")
        .messages
        .iter()
        .find(|message| message.content.starts_with("[压缩后活跃状态]"))
        .expect("active state system message");
    assert!(active_state.content.contains("demo"));
    assert!(active_state
        .content
        .contains(&skills.join("demo").display().to_string()));
    assert!(active_state.content.contains("用 Skill 重新加载"));
    assert!(!active_state.content.contains("DEMO_SKILL_BODY"));
    assert!(!active_state.content.contains("### 技能 demo"));
    session.close();
}

#[tokio::test]
async fn oversized_model_summary_is_rejected_and_falls_back_under_hard_cap() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ContextProvider {
        requests: Arc::clone(&requests),
        summary_text: "S".repeat(9_000),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 3),
        summary_usage: Usage::new(2, 1),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_summary_max_retries(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(2_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    let summary = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Compaction { summary, .. } => Some(summary.clone()),
            _ => None,
        })
        .expect("degraded compaction event");
    assert!(summary.contains("自动摘要降级"), "{summary}");
    assert!(summary.chars().count() <= 8_000, "{}", summary.chars().count());
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, .. } if kind == "summary_degraded"
    )));
    let summary_requests = requests
        .lock()
        .expect("requests lock")
        .iter()
        .filter(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::User
                    && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .count();
    assert_eq!(summary_requests, 1);
    session.close();
}

struct DuplicateSkillProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for DuplicateSkillProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let mut calls = self.normal_calls.lock().expect("normal calls");
        let index = *calls;
        *calls += 1;
        if index < 2 {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![ToolCall::new(
                        format!("skill_call_{index}"),
                        "Skill",
                        json!({"name": "demo"}).to_string(),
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

fn long_running_argv() -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            "ping".to_string(),
            "-n".to_string(),
            "30".to_string(),
            "127.0.0.1".to_string(),
        ]
    }
    #[cfg(unix)]
    {
        vec!["sleep".to_string(), "30".to_string()]
    }
    #[cfg(not(any(windows, unix)))]
    {
        Vec::new()
    }
}

#[tokio::test]
async fn active_state_lists_running_background_jobs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let jobs = Arc::new(JobManager::default());
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "JOB_SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 1),
        summary_usage: Usage::new(1, 1),
    });
    let policy = ContextPolicy::new(64_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_job_manager(Arc::clone(&jobs))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let job = jobs
        .start(
            Some(session.id()),
            workspace.clone(),
            workspace.clone(),
            long_running_argv(),
        )
        .await
        .expect("start job");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(2_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { .. }
    )));
    let requests = provider.requests.lock().expect("requests lock");
    let active_state = requests
        .last()
        .expect("final request")
        .messages
        .iter()
        .find(|message| message.content.starts_with("[压缩后活跃状态]"))
        .expect("active state");
    assert!(active_state.content.contains("运行中的后台任务"));
    assert!(active_state.content.contains(&job.id));
    let _ = jobs.kill_for(Some(session.id()), &job.id);
    session.close();
}

#[tokio::test]
async fn skill_body_budget_and_duplicate_load_notice() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let skills = temp.path().join("skills");
    write_demo_skill(&skills);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(DuplicateSkillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000).with_skill_limits(80, 0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(&skills)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("load the skill twice")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().expect("requests lock");
    let first_result = requests[1]
        .messages
        .iter()
        .find(|message| {
            message.role == Role::Tool && message.tool_call_id.as_deref() == Some("skill_call_0")
        })
        .expect("first skill result");
    assert!(first_result.content.contains("技能正文已截断"));
    assert!(first_result.content.contains("Base directory") || first_result.content.contains("技能目录"));
    let second_result = requests[2]
        .messages
        .iter()
        .find(|message| {
            message.role == Role::Tool && message.tool_call_id.as_deref() == Some("skill_call_1")
        })
        .expect("second skill result");
    assert!(second_result.content.contains("已在当前会话加载"));
    assert!(!second_result.content.contains("DEMO_SKILL_BODY"));
    session.close();
}

#[tokio::test]
async fn explicit_skill_injection_respects_budget_and_marks_loaded() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let skills = temp.path().join("skills");
    write_demo_skill(&skills);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(DuplicateSkillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000).with_skill_limits(80, 0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(&skills)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("/skill:demo do work")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().expect("requests lock");
    let injected = requests[0]
        .messages
        .iter()
        .find(|message| message.content.contains("<skill_content name=\"demo\">"))
        .expect("explicit skill context");
    assert!(injected.content.contains("技能正文已截断"));
    let duplicated = requests[1]
        .messages
        .iter()
        .find(|message| {
            message.role == Role::Tool && message.tool_call_id.as_deref() == Some("skill_call_0")
        })
        .expect("duplicate Skill result");
    assert!(duplicated.content.contains("已在当前会话加载"));
    assert!(!duplicated.content.contains("DEMO_SKILL_BODY"));
    session.close();
}

struct BadSummaryProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    summary_calls: Mutex<usize>,
    normal_calls: Mutex<usize>,
    fail_second_normal: bool,
}

#[async_trait]
impl ModelProvider for BadSummaryProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        self.requests.lock().expect("requests lock").push(request);
        if is_summary {
            *self.summary_calls.lock().expect("summary calls") += 1;
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("S".repeat(5_000)),
                    usage: Some(Usage::new(2, 1)),
                },
            ])));
        }
        let mut calls = self.normal_calls.lock().expect("normal calls");
        let index = *calls;
        *calls += 1;
        if index == 1 && self.fail_second_normal {
            return Err(ModelError::ContextWindowExceeded(
                "模型请求上下文超限".to_string(),
            ));
        }
        let text = if index == 0 { "assistant-one" } else { "assistant-two" };
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(text),
                usage: Some(Usage::new(0, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn summary_retries_exhausted_degrade_to_deterministic_summary() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(BadSummaryProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_calls: Mutex::new(0),
        normal_calls: Mutex::new(0),
        fail_second_normal: false,
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_summary_max_retries(1);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(2_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert_eq!(*provider.summary_calls.lock().expect("summary calls"), 2);
    let summary = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Compaction { summary, .. } => Some(summary.clone()),
            _ => None,
        })
        .expect("degraded compaction event");
    assert!(summary.contains("自动摘要降级"));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, .. } if kind == "summary_degraded"
    )));
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    assert!(loaded.records.iter().any(|record| matches!(
        record,
        SessionRecord::Summary { content, .. } if content.contains("自动摘要降级")
    )));
    session.close();
}

#[tokio::test]
async fn overflow_recovery_reports_error_when_fallback_cannot_shrink() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(BadSummaryProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_calls: Mutex::new(0),
        normal_calls: Mutex::new(0),
        fail_second_normal: true,
    });
    let provider_requests = Arc::clone(&provider.requests);
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(1_000)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_summary_max_retries(0);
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
        .run("hi")
        .await
        .expect("first")
        .collect()
        .await;
    assert!(!first
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let second: Vec<AgentEvent> = session
        .run("second")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(second.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::Model(ModelError::Protocol(message)),
            ..
        } if message.contains("压缩摘要失败")
    )));
    assert!(!second
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let requests = provider_requests.lock().expect("requests lock");
    let summary_request = requests
        .iter()
        .find(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::User
                    && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
            })
        })
        .expect("overflow summary request");
    let instruction_index = summary_request
        .messages
        .iter()
        .position(|message| {
            message.role == Role::User
                && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        })
        .expect("summary instruction");
    assert_eq!(
        instruction_index,
        summary_request.messages.len() - 1,
        "摘要指令应作为最后一条 user 消息追加"
    );
    session.close();
}

struct SecretEchoTool;

#[async_trait]
impl Tool for SecretEchoTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "multi_line_tool",
            "返回包含密钥的输出用于脱敏测试",
            json!({"type": "object", "properties": {}, "additionalProperties": false}),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success("token=known-secret-123"))
    }
}

#[tokio::test]
async fn disabled_spill_still_redacts_tool_results_in_live_context() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(100_000)
        .with_profitable_compaction_guard(false)
        .with_context_toggles(false, true, true);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(SecretEchoTool))
            .with_redactor(Redactor::new())
            .with_secret("known-secret-123")
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let events: Vec<AgentEvent> = session
        .run("inspect secret")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().expect("requests lock");
    let tool = requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(tool.content.contains("[REDACTED]"));
    assert!(!tool.content.contains("known-secret-123"));
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let stored = loaded
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("stored tool result");
    assert!(!stored.content.contains("known-secret-123"));
    session.close();
}

struct ErrorLogTool;

#[async_trait]
impl Tool for ErrorLogTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "multi_line_tool",
            "返回带错误行的长日志用于预览质量测试",
            json!({"type": "object", "properties": {}, "additionalProperties": false}),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let mut output = String::new();
        for line in 1..=220 {
            if line == 109 {
                output.push_str("context-before upstream timeout\n");
            } else if line == 110 {
                output.push_str("ERROR upstream timeout while connecting\n");
            } else if line == 111 {
                output.push_str("context-after upstream timeout\n");
            } else {
                output.push_str(&format!(
                    "line-{line:03} {}\n",
                    "payload ".repeat(10)
                ));
            }
        }
        Ok(ToolOutput::success(output))
    }
}

struct TableOutputTool;

#[async_trait]
impl Tool for TableOutputTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "multi_line_tool",
            "返回长表格用于结构感知 spill 预览测试",
            json!({"type": "object", "properties": {}, "additionalProperties": false}),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let mut output = String::new();
        for row in 1..=700 {
            output.push_str(&format!("| row-{row:03} | value-{row} | ok |\n"));
        }
        Ok(ToolOutput::success(output))
    }
}

struct SilentErrorTool;

#[async_trait]
impl Tool for SilentErrorTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "multi_line_tool",
            "返回无错误关键词但标记 is_error 的长输出",
            json!({"type": "object", "properties": {}, "additionalProperties": false}),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let mut output = String::new();
        for line in 1..=120 {
            output.push_str(&format!("line-{line:03} {}\n", "payload ".repeat(10)));
        }
        Ok(ToolOutput {
            content: output,
            is_error: true,
            tool_references: Vec::new(),
        })
    }
}

struct VaryingBigTool;

#[async_trait]
impl Tool for VaryingBigTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "multi_line_tool",
            "按 variant 返回大输出用于去重测试",
            json!({
                "type": "object",
                "properties": {"variant": {"type": "string"}},
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        match arguments.get("variant").and_then(Value::as_str).unwrap_or("a") {
            "b" => Ok(ToolOutput::success("B".repeat(20_000))),
            "error" => Ok(ToolOutput {
                content: "A".repeat(40_000),
                is_error: true,
                tool_references: Vec::new(),
            }),
            _ => Ok(ToolOutput::success("A".repeat(20_000))),
        }
    }
}

struct ToolStepsProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
    steps: Vec<Vec<ToolCall>>,
}

#[async_trait]
impl ModelProvider for ToolStepsProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let current = *calls;
            *calls += 1;
            current
        };
        let events = if let Some(calls) = self.steps.get(index) {
            vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(calls.clone()),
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

struct SmallOutputTool;

#[async_trait]
impl Tool for SmallOutputTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "multi_line_tool",
            "返回略高于修剪阈值的输出用于 never-worse 测试",
            json!({"type": "object", "properties": {}, "additionalProperties": false}),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success("x".repeat(250)))
    }
}

#[tokio::test]
async fn error_output_uses_higher_spill_threshold_and_preserves_error_context_when_pruned() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");

    // 错误输出约 17.6k 字符：高于普通 16k 阈值，但低于错误翻倍后的 32k 阈值，不应自动 spill。
    let data_dir = temp.path().join("data-spill");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(100_000)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(ErrorLogTool))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect error log")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().expect("requests lock");
    let tool = requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(tool.content.chars().count() > 16_384);
    assert!(!tool.content.contains("[... tool result spilled"));
    assert!(tool.content.contains("ERROR upstream timeout"));
    drop(requests);
    assert_eq!(spill_file_count(&data_dir), 0);
    session.close();

    // 压力修剪时错误输出按翻倍阈值 16k 触发，预览保留省略区错误行及 ±1 上下文与行号。
    let data_dir = temp.path().join("data-prune");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_tool_result_prune(8_192, 4_096, 1_024)
        .with_spill_policy(0, 4_096, 1_024)
        .with_context_toggles(true, true, false);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(ErrorLogTool))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect error log")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().expect("requests lock");
    let tool = requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(tool.content.contains("[... tool result middle pruned ...]"));
    assert!(tool.content.contains("L110: ERROR upstream timeout"));
    assert!(tool.content.contains("L109: context-before"));
    assert!(tool.content.contains("L111: context-after"));
    assert!(tool.content.chars().count() < 17_000);
    drop(requests);
    assert_eq!(spill_file_count(&data_dir), 1);
    session.close();
}

#[tokio::test]
async fn never_worse_gate_skips_unbeneficial_prune() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_tool_result_prune(100, 60, 20)
        .with_spill_policy(0, 4_096, 1_024)
        .with_context_toggles(true, true, false);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(SmallOutputTool))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect small output")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, .. } if kind == "tool_result_pruned"
    )));
    let requests = requests.lock().expect("requests lock");
    let tool = requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(tool.content.contains(&"x".repeat(250)));
    assert!(!tool.content.contains("[... tool result middle pruned ...]"));
    session.close();
}

#[tokio::test]
async fn spill_preview_is_structured_and_respects_never_worse_gate() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");

    // 表格输出自动 spill：保留头尾与带行号的省略区采样行，完整原文落盘。
    let data_dir = temp.path().join("data-table");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(TableOutputTool))
            .with_context_policy(ContextPolicy::new(100_000).with_compaction_threshold(100_000)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run("inspect table")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests lock");
    let tool = requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(tool.content.contains("[... tool result spilled:"));
    assert!(tool.content.contains("[... preserved context lines ...]"));
    assert!(tool.content.contains("L"));
    let spill_path = tool
        .content
        .split("full content saved to: ")
        .nth(1)
        .expect("spill locator")
        .split(" ...]")
        .next()
        .expect("spill path");
    let saved = std::fs::read_to_string(spill_path).expect("spill file");
    assert_eq!(saved.lines().count(), 700);
    assert!(tool.content.chars().count() < 12_000);
    session.close();

    // 预览收益不足时保持原文且不写 spill、不产生维护事件。
    let data_dir = temp.path().join("data-gate");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(100_000)
        .with_profitable_compaction_guard(false)
        .with_spill_policy(100, 50, 20);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(SmallOutputTool))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect small output")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, .. } if kind == "tool_result_spilled"
    )));
    let requests = requests.lock().expect("requests lock");
    let tool = requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(!tool.content.contains("[... tool result spilled:"));
    assert_eq!(tool.content, "x".repeat(250));
    drop(requests);
    assert_eq!(spill_file_count(&data_dir), 0);
    session.close();
}

#[tokio::test]
async fn persisted_tool_error_metadata_raises_prune_threshold_without_keywords() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_tool_result_prune(8_192, 4_096, 1_024)
        .with_spill_policy(0, 4_096, 1_024)
        .with_context_toggles(true, true, false);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(SilentErrorTool))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect silent error")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, .. } if kind == "tool_result_pruned"
    )));
    let requests = requests.lock().expect("requests lock");
    let tool = requests[1]
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(!tool.content.contains("[... tool result middle pruned ...]"));
    assert!(tool.content.chars().count() > 8_192);
    assert!(tool.content.chars().count() < 16_384);
    session.close();
}

fn dedupe_steps(variant_a: &str, variant_b: &str) -> Vec<Vec<ToolCall>> {
    vec![
        vec![ToolCall::new(
            "big_1",
            "multi_line_tool",
            json!({"variant": variant_a}).to_string(),
        )],
        vec![ToolCall::new(
            "big_2",
            "multi_line_tool",
            json!({"variant": variant_b}).to_string(),
        )],
    ]
}

async fn run_dedupe_case(
    workspace: &std::path::Path,
    data_dir: &std::path::Path,
    steps: Vec<Vec<ToolCall>>,
    ttl_secs: u64,
) -> (Vec<AgentEvent>, Vec<ModelRequest>, usize) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ToolStepsProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
        steps,
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(100_000)
        .with_profitable_compaction_guard(false)
        .with_dedupe_ttl_secs(ttl_secs);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(data_dir)
            .with_tool(Arc::new(VaryingBigTool))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect duplicate outputs")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests lock").clone();
    let spill_files = spill_file_count(data_dir);
    session.close();
    (events, requests, spill_files)
}

#[tokio::test]
async fn duplicate_large_tool_output_is_deduped_with_readable_spill_stub() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let (events, requests, spill_files) = run_dedupe_case(
        &workspace,
        &data_dir,
        dedupe_steps("a", "a"),
        600,
    )
    .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert_eq!(spill_files, 1, "重复输出不应再写一份 spill");
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance {
            kind,
            spill_path: Some(_),
            tokens_before: Some(_),
            tokens_after: Some(_),
            chars_before: Some(_),
            chars_after: Some(_),
            ..
        } if kind == "tool_result_deduped"
    )));
    let final_request = requests.last().expect("final request");
    let first = final_request
        .messages
        .iter()
        .find(|message| {
            message.role == Role::Tool && message.tool_call_id.as_deref() == Some("big_1")
        })
        .expect("first tool result");
    assert!(first.content.contains("[... tool result spilled:"));
    let second = final_request
        .messages
        .iter()
        .find(|message| {
            message.role == Role::Tool && message.tool_call_id.as_deref() == Some("big_2")
        })
        .expect("second tool result");
    assert!(second.content.contains("tool result duplicate"));
    assert!(second.content.contains("big_1"));
    let spill_path = second
        .content
        .split("完整原文保存在: ")
        .nth(1)
        .expect("stub spill path")
        .split(" ...]")
        .next()
        .expect("path");
    let saved = std::fs::read_to_string(spill_path).expect("spill file");
    assert_eq!(saved, "A".repeat(20_000));
}

#[tokio::test]
async fn dedupe_skips_disabled_different_content_and_error_outputs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let cases = [
        ("ttl-off", "a", "a", 0, 2),
        ("different", "a", "b", 600, 2),
        ("error", "error", "error", 600, 2),
    ];
    for (name, left, right, ttl, expected_spills) in cases {
        let data_dir = temp.path().join(format!("data-{name}"));
        let (events, requests, spill_files) = run_dedupe_case(
            &workspace,
            &data_dir,
            dedupe_steps(left, right),
            ttl,
        )
        .await;
        assert!(!events.iter().any(|event| matches!(
            event,
            AgentEvent::ContextMaintenance { kind, .. } if kind == "tool_result_deduped"
        )));
        assert_eq!(spill_files, expected_spills, "{name} 应各自写 spill");
        let final_request = requests.last().expect("final request");
        for call_id in ["big_1", "big_2"] {
            let message = final_request
                .messages
                .iter()
                .find(|message| {
                    message.role == Role::Tool
                        && message.tool_call_id.as_deref() == Some(call_id)
                })
                .expect("tool result");
            assert!(
                message.content.contains("[... tool result spilled:"),
                "{name}/{call_id} 不应被去重"
            );
        }
    }
}

fn spill_file_count(data_dir: &std::path::Path) -> usize {
    let sessions = data_dir.join("context").join("sessions");
    let Ok(entries) = std::fs::read_dir(sessions) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| {
            std::fs::read_dir(entry.path().join("spill"))
                .map(|spill| spill.flatten().count())
                .unwrap_or(0)
        })
        .sum()
}

#[tokio::test]
async fn rollback_switches_require_spill_for_prune_and_stay_independent() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");

    for (case, spill_enabled, prune_enabled, expect_pruned) in [
        ("spill-and-prune", true, true, true),
        ("prune-off", true, false, false),
        ("spill-off", false, true, false),
    ] {
        let data_dir = temp.path().join(case);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let provider = Arc::new(AutoSpillProvider {
            requests: Arc::clone(&requests),
            normal_calls: Mutex::new(0),
        });
        let policy = ContextPolicy::new(100_000)
            .with_compaction_threshold(50)
            .with_profitable_compaction_guard(false)
            .with_keep_recent_messages(1)
            .with_keep_recent_tokens(0)
            .with_min_reclaim_tokens(0)
            .with_spill_policy(0, 4_096, 1_024)
            .with_context_toggles(spill_enabled, prune_enabled, false);
        let core = Core::new(
            CoreConfig::new(provider)
                .with_data_dir(&data_dir)
                .with_context_policy(policy)
                .with_tool(Arc::new(MultiLineTool)),
        );
        let session = core
            .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
            .await
            .expect("open session");
        let events: Vec<AgentEvent> = session
            .run("inspect big output")
            .await
            .expect("run")
            .collect()
            .await;
        assert!(!events
            .iter()
            .any(|event| matches!(event, AgentEvent::Compaction { .. })));
        if expect_pruned {
            assert!(events.iter().all(|event| match event {
                AgentEvent::ContextMaintenance { kind, .. } => kind == "tool_result_pruned",
                _ => true,
            }));
        } else {
            assert!(!events
                .iter()
                .any(|event| matches!(event, AgentEvent::ContextMaintenance { .. })));
        }
        let requests = requests.lock().expect("requests lock");
        let tool = requests[1]
            .messages
            .iter()
            .find(|message| message.role == Role::Tool)
            .expect("tool result");
        if expect_pruned {
            assert!(tool.content.contains("[... tool result middle pruned ...]"));
            assert!(tool.content.chars().count() < 16_384);
            assert!(events.iter().any(|event| matches!(
                event,
                AgentEvent::ContextMaintenance {
                    kind,
                    spill_path: Some(_),
                    ..
                } if kind == "tool_result_pruned"
            )));
            assert_eq!(spill_file_count(&data_dir), 1);
        } else {
            assert!(tool.content.starts_with("row-0000-"));
            assert!(tool.content.chars().count() > 60_000);
            assert_eq!(spill_file_count(&data_dir), 0);
        }
        session.close();
    }
}

struct OverflowSecondProvider {
    normal_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for OverflowSecondProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let _ = request;
        let mut calls = self.normal_calls.lock().expect("normal calls");
        let index = *calls;
        *calls += 1;
        if index == 1 {
            return Err(ModelError::ContextWindowExceeded(
                "模型请求上下文超限".to_string(),
            ));
        }
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("assistant-reply"),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn context_compaction_disabled_blocks_manual_compact_and_overflow_recovery() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(OverflowSecondProvider {
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(1_000)
        .with_profitable_compaction_guard(false)
        .with_min_reclaim_tokens(0)
        .with_context_toggles(false, false, false);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let _: Vec<AgentEvent> = session
        .run("hi")
        .await
        .expect("first")
        .collect()
        .await;
    let manual = session
        .execute_command("/compact")
        .await
        .expect_err("manual compact should be disabled");
    assert!(
        manual.to_string().contains("上下文压缩已关闭"),
        "unexpected manual error: {manual}"
    );
    let events: Vec<AgentEvent> = session
        .run("second")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::Model(ModelError::ContextWindowExceeded(_)),
            ..
        }
    )));
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { .. } | AgentEvent::ContextMaintenance { .. }
    )));
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    assert!(loaded
        .records
        .iter()
        .any(|record| matches!(record, SessionRecord::Error { .. })));
    session.close();
}

#[tokio::test]
async fn compaction_archive_footer_keeps_prompt_cache_prefix_and_records_messages() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "ARCHIVE_SUMMARY".to_string(),
        reply_text: format!("assistant-reply {}", "x".repeat(3_000)),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_system_prompt("STATIC_PREFIX")
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let mut summaries_seen = Vec::new();
    for prompt in [
        format!("u1 {}", "A".repeat(4_000)),
        "u2".to_string(),
        "u3".to_string(),
    ] {
        let events: Vec<AgentEvent> = session.run(prompt).await.expect("run").collect().await;
        for event in events {
            if let AgentEvent::Compaction { summary, .. } = event {
                summaries_seen.push(summary);
            }
        }
    }
    assert!(summaries_seen.len() >= 2);
    assert!(summaries_seen
        .iter()
        .all(|summary| summary == "ARCHIVE_SUMMARY"));

    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    assert!(
        archive_dir.is_dir(),
        "archive directory should exist: {}",
        archive_dir.display()
    );
    let (batch_files, archive) = read_archive_batches(&archive_dir);
    assert!(!batch_files.is_empty());
    for path in &batch_files {
        let bytes = std::fs::metadata(path).expect("batch metadata").len();
        assert!(bytes < 2 * 1024 * 1024, "batch too large: {path:?}");
    }
    assert!(archive.contains("u1 AAAA"));
    assert!(archive.contains("assistant-reply"));
    assert!(!archive.contains("旧摘要"));
    assert!(!archive.contains("ARCHIVE_SUMMARY"));
    assert!(!archive.contains("旧活跃状态"));
    assert!(!archive.contains("已按预算截断"));

    let requests = provider.requests.lock().expect("requests lock");
    let summary_positions: Vec<usize> = requests
        .iter()
        .enumerate()
        .filter(|(_, request)| is_summary_request(request))
        .map(|(index, _)| index)
        .collect();
    assert!(summary_positions.len() >= 2);
    let last_summary_index = *summary_positions.last().expect("last summary");
    let last_summary = &requests[last_summary_index];
    let summary_system = last_summary
        .messages
        .iter()
        .find(|message| {
            message.role == Role::System && message.content.starts_with("[会话压缩摘要]")
        })
        .expect("summary system message");
    assert!(summary_system.content.contains("[压缩前原文回查]"));
    assert!(summary_system.content.contains("compacted-history"));
    assert!(summary_system.content.contains("index-"));
    assert!(summary_system
        .content
        .contains("最新实际用户消息 > 当前压缩摘要 > 保留的历史用户消息 > 归档"));
    assert!(
        last_summary
            .messages
            .iter()
            .any(|message| message.role == Role::System
                && message.content.starts_with("[压缩前用户消息原文]")),
        "previous retained user messages must be part of the summary request prefix"
    );
    let previous_main = requests[..last_summary_index]
        .iter()
        .rev()
        .find(|request| !is_summary_request(request))
        .expect("previous main request");
    assert_eq!(
        &last_summary.messages[..previous_main.messages.len()],
        previous_main.messages.as_slice(),
        "摘要请求必须逐字复用主请求前缀（含回查页脚与保留用户消息）"
    );

    let last_main = requests
        .iter()
        .rev()
        .find(|request| !is_summary_request(request))
        .expect("last main request");
    let label_index = last_main
        .messages
        .iter()
        .position(|message| {
            message.role == Role::System
                && message.content.starts_with("[压缩前用户消息原文]")
        })
        .expect("retained user label");
    let retained: Vec<&Message> = last_main.messages[label_index + 1..]
        .iter()
        .take_while(|message| message.role == Role::User)
        .collect();
    assert!(retained.iter().any(|message| message.content.starts_with("u1 ")));
    assert!(retained.iter().any(|message| message.content == "u2"));
    drop(requests);
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let summary_records: Vec<_> = loaded
        .records
        .iter()
        .rev()
        .filter_map(|record| match record {
            SessionRecord::Summary {
                content,
                retained_user_messages,
                retained_from,
                recovery_archive_index,
                recovery_archive_gaps,
                ..
            } => Some((
                content.clone(),
                retained_user_messages.clone(),
                recovery_archive_index.clone(),
                recovery_archive_gaps.clone(),
                *retained_from,
            )),
            _ => None,
        })
        .collect();
    let summary_record = summary_records.first().expect("summary record");
    assert_eq!(summary_record.0, "ARCHIVE_SUMMARY");
    assert!(!summary_record.0.contains("[压缩前原文回查]"));
    assert!(!summary_record.1.is_empty());
    let index_name = summary_record.2.clone().expect("archive index");
    assert!(index_name.starts_with("index-"), "{index_name}");
    assert!(summary_record.3.is_empty());
    let previous_index_name = summary_records
        .get(1)
        .and_then(|record| record.2.clone())
        .expect("previous archive index");
    assert_ne!(index_name, previous_index_name);
    let index = std::fs::read_to_string(archive_dir.join(&index_name)).expect("archive index");
    assert!(index.contains("## 批次"));
    assert!(index.contains("compacted-history"));
    assert!(!index.contains("旧摘要"));

    let requests = provider.requests.lock().expect("requests lock");
    let last_summary = requests
        .iter()
        .rev()
        .find(|request| is_summary_request(request))
        .expect("last summary request");
    let previous_index_path = archive_dir.join(&previous_index_name);
    let current_index_path = archive_dir.join(&index_name);
    assert!(last_summary.messages.iter().any(|message| {
        message.content.contains(&previous_index_path.display().to_string())
    }));
    assert!(last_summary.messages.iter().all(|message| {
        !message.content.contains(&current_index_path.display().to_string())
    }));
    let previous_summary = summary_records.get(1).expect("previous summary");
    let old_message_count = summary_record.4.saturating_sub(previous_summary.4);
    assert!(old_message_count > 0);
    let instruction_index = last_summary.messages.len() - 1;
    assert_eq!(last_summary.messages[instruction_index].role, Role::User);
    assert!(last_summary.messages[instruction_index]
        .content
        .starts_with(SUMMARY_REQUEST_PREFIX));
    let old_start = instruction_index
        .checked_sub(old_message_count)
        .expect("old messages fit");
    let summary_label = old_start
        .checked_sub(previous_summary.1.len() + 1)
        .expect("retained label fits");
    assert!(last_summary.messages[summary_label].role == Role::System);
    assert!(last_summary.messages[summary_label]
        .content
        .starts_with("[压缩前用户消息原文]"));
    for (offset, expected) in previous_summary.1.iter().enumerate() {
        let message = &last_summary.messages[summary_label + 1 + offset];
        assert_eq!(message.role, Role::User);
        assert_eq!(message.content, *expected);
    }
    drop(requests);

    let context_dir = data_dir
        .join("context")
        .join("sessions")
        .join(session_id.to_string());
    let tool_context = ToolContext {
        workspace: workspace.clone(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: vec![context_dir],
        session_id: None,
        full_access: false,
        read_only: true,
        spill: None,
        spill_preview_head_chars: 0,
        spill_preview_tail_chars: 0,
        notes_path: None,
        notes_max_chars: 0,
    };
    let read_index = ReadFileTool
        .execute(
            &tool_context,
            json!({"path": current_index_path.display().to_string()}),
        )
        .await
        .expect("read index");
    assert!(read_index.content.contains("批次"));
    let grep = GrepTool
        .execute(
            &tool_context,
            json!({
                "pattern": "u1 AAAA",
                "path": archive_dir.display().to_string(),
                "mode": "content"
            }),
        )
        .await
        .expect("grep archive");
    assert!(grep.content.contains("u1 AAAA"));
    session.close();
}

#[tokio::test]
async fn compaction_archive_write_failure_records_gap_and_still_compacts() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "FAILED_ARCHIVE_SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_system_prompt("STATIC_PREFIX")
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    std::fs::create_dir_all(archive_dir.parent().expect("context dir"))
        .expect("context dir");
    std::fs::write(&archive_dir, b"block archive directory").expect("block archive");
    let _: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(2_000)))
        .await
        .expect("first turn")
        .collect()
        .await;
    let second: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second turn")
        .collect()
        .await;
    assert!(second
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let requests = provider.requests.lock().expect("requests lock");
    let last_main = requests
        .iter()
        .rev()
        .find(|request| !is_summary_request(request))
        .expect("last main request");
    assert!(last_main.messages.iter().any(|message| {
        message.content.contains("[压缩前原文回查]")
            && message.content.contains("归档缺口")
            && message.content.contains("创建归档目录失败")
    }));
    let summary_request = requests
        .iter()
        .rev()
        .find(|request| is_summary_request(request))
        .expect("summary request");
    assert!(!summary_request
        .messages
        .iter()
        .any(|message| message.content.contains("[压缩前原文回查]")));
    drop(requests);
    assert!(archive_dir.is_file());
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let summary_record = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                recovery_archive_gaps,
                ..
            } => Some((
                recovery_archive_index.clone(),
                recovery_archive_gaps.clone(),
            )),
            _ => None,
        })
        .expect("summary record");
    assert!(summary_record.0.is_none());
    assert_eq!(summary_record.1.len(), 1);
    assert!(summary_record.1[0].contains("创建归档目录失败"));
    session.close();
}

#[tokio::test]
async fn archive_failure_preserves_old_index_and_gap_survives_next_compaction() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "ARCHIVE_SUMMARY".to_string(),
        reply_text: format!("assistant-reply {}", "x".repeat(3_000)),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_system_prompt("STATIC_PREFIX")
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    for prompt in [format!("u1 {}", "A".repeat(4_000)), "u2".to_string()] {
        let events: Vec<AgentEvent> = session
            .run(prompt)
            .await
            .expect("run")
            .collect()
            .await;
        assert!(!events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. })));
    }
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let history_len = loaded.messages.len();
    let old_index = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                ..
            } => recovery_archive_index.clone(),
            _ => None,
        })
        .expect("first archive index");
    let blocked_batch = archive_dir.join(format!("batch-{history_len:08}-0001.md"));
    std::fs::create_dir_all(&blocked_batch).expect("block next batch");

    let events: Vec<AgentEvent> = session
        .run("u3")
        .await
        .expect("third turn")
        .collect()
        .await;
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let failed_summary = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                recovery_archive_gaps,
                ..
            } => Some((
                recovery_archive_index.clone(),
                recovery_archive_gaps.clone(),
            )),
            _ => None,
        })
        .expect("failed summary");
    assert_eq!(failed_summary.0.as_deref(), Some(old_index.as_str()));
    assert!(failed_summary
        .1
        .iter()
        .any(|gap| gap.contains("写入归档批次失败")));
    let old_index_path = archive_dir.join(&old_index).display().to_string();
    {
        let requests = provider.requests.lock().expect("requests lock");
        let last_main = requests
            .iter()
            .rev()
            .find(|request| !is_summary_request(request))
            .expect("last main");
        assert!(last_main
            .messages
            .iter()
            .any(|message| message.content.contains(&old_index_path)));
        assert!(last_main
            .messages
            .iter()
            .any(|message| message.content.contains("归档缺口")));
    }

    let events: Vec<AgentEvent> = session
        .run("u4")
        .await
        .expect("fourth turn")
        .collect()
        .await;
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let new_summary = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                recovery_archive_gaps,
                ..
            } => Some((
                recovery_archive_index.clone(),
                recovery_archive_gaps.clone(),
            )),
            _ => None,
        })
        .expect("new summary");
    let new_index = new_summary.0.clone().expect("new index");
    assert_ne!(new_index, old_index);
    assert_eq!(new_summary.1, failed_summary.1);
    let index = std::fs::read_to_string(archive_dir.join(&new_index)).expect("new index");
    assert_eq!(index.matches("## 批次").count(), 2);
    assert!(!index.contains(&format!("批次 {history_len:08}")));
    assert!(archive_dir.join(&old_index).is_file());
    assert!(blocked_batch.is_dir());
    let new_index_path = archive_dir.join(&new_index).display().to_string();
    let requests = provider.requests.lock().expect("requests lock");
    let last_main = requests
        .iter()
        .rev()
        .find(|request| !is_summary_request(request))
        .expect("last main");
    assert!(last_main
        .messages
        .iter()
        .any(|message| message.content.contains(&new_index_path)));
    assert!(last_main
        .messages
        .iter()
        .any(|message| message.content.contains("归档缺口")));
    drop(requests);
    session.close();
}

#[tokio::test]
async fn clear_starts_new_archive_generation() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "CLEAR_SUMMARY".to_string(),
        reply_text: format!("assistant-reply {}", "x".repeat(3_000)),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    for prompt in [format!("u1 {}", "A".repeat(4_000)), "u2".to_string()] {
        let _: Vec<AgentEvent> = session
            .run(prompt)
            .await
            .expect("run")
            .collect()
            .await;
    }
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let old_index = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                ..
            } => recovery_archive_index.clone(),
            _ => None,
        })
        .expect("old archive index");
    let (old_batch_files, _) = read_archive_batches(&archive_dir);
    let old_index_path = archive_dir.join(&old_index).display().to_string();

    let _: Vec<AgentEvent> = session
        .run("/clear")
        .await
        .expect("clear")
        .collect()
        .await;
    let _: Vec<AgentEvent> = session
        .run("u3")
        .await
        .expect("u3")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("u4")
        .await
        .expect("u4")
        .collect()
        .await;
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let new_summary = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                recovery_archive_gaps,
                ..
            } => Some((
                recovery_archive_index.clone(),
                recovery_archive_gaps.clone(),
            )),
            _ => None,
        })
        .expect("new summary");
    let new_index = new_summary.0.clone().expect("new index");
    assert_ne!(new_index, old_index);
    assert!(new_summary.1.is_empty());
    let index = std::fs::read_to_string(archive_dir.join(&new_index)).expect("new index");
    assert_eq!(index.matches("## 批次").count(), 1);
    for path in &old_batch_files {
        let name = path.file_name().expect("batch name").to_string_lossy();
        assert!(!index.contains(name.as_ref()), "old batch referenced: {name}");
        assert!(path.is_file(), "old batch should remain on disk: {path:?}");
    }
    assert!(archive_dir.join(&old_index).is_file());
    let new_index_path = archive_dir.join(&new_index).display().to_string();
    let requests = provider.requests.lock().expect("requests lock");
    let last_main = requests
        .iter()
        .rev()
        .find(|request| !is_summary_request(request))
        .expect("last main");
    assert!(last_main.messages.iter().all(|message| {
        !message.content.contains("u1 ") && !message.content.contains(&old_index_path)
    }));
    assert!(last_main
        .messages
        .iter()
        .any(|message| message.content.contains(&new_index_path)));
    drop(requests);
    session.close();
}

#[tokio::test]
async fn compaction_archive_splits_oversized_batch_below_grep_limit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "LARGE_ARCHIVE_SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let first: Vec<AgentEvent> = session
        .run(format!("u1 {}", "A".repeat(2_100_000)))
        .await
        .expect("first")
        .collect()
        .await;
    assert!(!first
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let second: Vec<AgentEvent> = session
        .run("u2")
        .await
        .expect("second")
        .collect()
        .await;
    assert!(second
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    let (batch_files, _) = read_archive_batches(&archive_dir);
    assert!(batch_files.len() >= 3, "oversized batch should be split");
    for path in &batch_files {
        let bytes = std::fs::metadata(path).expect("metadata").len();
        assert!(bytes < 2 * 1024 * 1024, "batch too large: {path:?}");
    }
    let context_dir = data_dir
        .join("context")
        .join("sessions")
        .join(session_id.to_string());
    let tool_context = ToolContext {
        workspace: workspace.clone(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: vec![context_dir],
        session_id: None,
        full_access: false,
        read_only: true,
        spill: None,
        spill_preview_head_chars: 0,
        spill_preview_tail_chars: 0,
        notes_path: None,
        notes_max_chars: 0,
    };
    let byte_read = ReadFileTool
        .execute(
            &tool_context,
            json!({
                "path": batch_files[0].display().to_string(),
                "byte_offset": 0,
                "byte_limit": 1024
            }),
        )
        .await
        .expect("byte read archive");
    assert!(byte_read.content.contains("mode=bytes"));
    assert!(byte_read.content.contains("returned_bytes=1024"));
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let index = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                ..
            } => recovery_archive_index.clone(),
            _ => None,
        })
        .expect("archive index");
    let index_content =
        std::fs::read_to_string(archive_dir.join(index)).expect("read index");
    assert_eq!(
        index_content.matches("- 文件：").count(),
        batch_files.len()
    );
    session.close();
}

#[tokio::test]
async fn compaction_prunes_cached_old_tool_result_before_summary() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(AutoSpillProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(100_000)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_spill_policy(1_000_000, 4_096, 1_024);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy)
            .with_tool(Arc::new(MultiLineTool)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("inspect cached tool result")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let compact_events = session.compact_context().await.expect("manual compact");
    assert!(compact_events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 3);
    let summary = requests
        .iter()
        .rev()
        .find(|request| is_summary_request(request))
        .expect("summary request");
    let tool = summary
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(
        tool.content.contains("[... tool result middle pruned ...]"),
        "{}",
        tool.content
    );
    assert!(tool.content.contains("full content saved to:"));
    assert!(tool.content.chars().count() < 20_000);
    assert_eq!(summary.tools, requests[1].tools);
    session.close();
}

#[tokio::test]
async fn restore_missing_archive_index_reports_gap_without_dead_link() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "ARCHIVE_SUMMARY".to_string(),
        reply_text: format!("assistant-reply {}", "x".repeat(3_000)),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    for prompt in [format!("u1 {}", "A".repeat(4_000)), "u2".to_string()] {
        let _: Vec<AgentEvent> = session
            .run(prompt)
            .await
            .expect("run")
            .collect()
            .await;
    }
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let index = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                ..
            } => recovery_archive_index.clone(),
            _ => None,
        })
        .expect("archive index");
    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    std::fs::remove_file(archive_dir.join(&index)).expect("remove index");
    session.close();
    drop(session);
    drop(core);

    let resume_provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "UNUSED".to_string(),
        reply_text: "resumed".to_string(),
        normal_usage: Usage::new(1, 1),
        summary_usage: Usage::new(0, 0),
    });
    let resumed_core = Core::new(
        CoreConfig::new(resume_provider.clone())
            .with_data_dir(&data_dir)
            .with_context_policy(
                ContextPolicy::new(1_000_000).with_compaction_threshold(1_000_000),
            ),
    );
    let resumed = resumed_core
        .resume_session(session_id)
        .await
        .expect("resume");
    let _: Vec<AgentEvent> = resumed
        .run("after missing index")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = resume_provider.requests.lock().expect("requests lock");
    let request = requests.first().expect("resumed request");
    let summary = request
        .messages
        .iter()
        .find(|message| {
            message.role == Role::System && message.content.starts_with("[会话压缩摘要]")
        })
        .expect("summary system");
    assert!(summary.content.contains("ARCHIVE_SUMMARY"));
    assert!(summary.content.contains("[压缩前原文回查]"));
    assert!(summary.content.contains("归档索引缺失"));
    assert!(summary.content.contains("当前没有可用的归档索引"));
    assert!(!summary.content.contains("当前索引："));
    assert!(request.messages.iter().any(|message| {
        message.role == Role::System && message.content.starts_with("[压缩前用户消息原文]")
    }));
    resumed.close();
}

#[tokio::test]
async fn recovery_archive_toggle_off_writes_no_archive_or_footer() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "ARCHIVE_SUMMARY".to_string(),
        reply_text: format!("assistant-reply {}", "x".repeat(3_000)),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_recovery_archive_enabled(false);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    for prompt in [format!("u1 {}", "A".repeat(4_000)), "u2".to_string()] {
        let _: Vec<AgentEvent> = session
            .run(prompt)
            .await
            .expect("run")
            .collect()
            .await;
    }
    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    assert!(!archive_dir.exists());
    let loaded = JsonlSessionStore::new(&data_dir)
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let summary = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                recovery_archive_index,
                recovery_archive_gaps,
                ..
            } => Some((
                recovery_archive_index.clone(),
                recovery_archive_gaps.clone(),
            )),
            _ => None,
        })
        .expect("summary record");
    assert!(summary.0.is_none());
    assert!(summary.1.is_empty());
    assert!(provider
        .requests
        .lock()
        .expect("requests lock")
        .iter()
        .all(|request| request
            .messages
            .iter()
            .all(|message| !message.content.contains("[压缩前原文回查]"))));
    session.close();
}

#[tokio::test]
async fn clear_context_drops_retained_user_messages_and_recovery_footer() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "CLEAR_SUMMARY".to_string(),
        reply_text: format!("assistant-reply {}", "x".repeat(3_000)),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_system_prompt("STATIC_PREFIX")
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    for prompt in [format!("u1 {}", "A".repeat(4_000)), "u2".to_string()] {
        let _: Vec<AgentEvent> = session.run(prompt).await.expect("run").collect().await;
    }
    let _: Vec<AgentEvent> = session
        .run("/clear")
        .await
        .expect("clear")
        .collect()
        .await;
    let _: Vec<AgentEvent> = session
        .run("u3")
        .await
        .expect("run after clear")
        .collect()
        .await;
    let requests = provider.requests.lock().expect("requests lock");
    let last = requests.last().expect("last request");
    assert!(last
        .messages
        .iter()
        .any(|message| message.role == Role::User && message.content == "u3"));
    assert!(last.messages.iter().all(|message| {
        !message.content.contains("CLEAR_SUMMARY")
            && !message.content.contains("[压缩前原文回查]")
            && !message.content.contains("[压缩前用户消息原文]")
            && !message.content.contains("u1 ")
            && !message.content.contains("u2")
    }));
    drop(requests);
    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let summary_record = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                content,
                retained_user_messages,
                recovery_archive_index,
                recovery_archive_gaps,
                ..
            } => Some((
                content.clone(),
                retained_user_messages.clone(),
                recovery_archive_index.clone(),
                recovery_archive_gaps.clone(),
            )),
            _ => None,
        })
        .expect("summary record");
    assert!(summary_record.0.is_empty());
    assert!(summary_record.1.is_empty());
    assert!(summary_record.2.is_none());
    assert!(summary_record.3.is_empty());
    session.close();
}

struct EvictAndReadProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
    read_path: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ModelProvider for EvictAndReadProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let index = *calls;
            *calls += 1;
            index
        };
        if index == 0 {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![
                        ToolCall::new("big_1", "multi_line_tool", "{}"),
                        ToolCall::new("big_2", "multi_line_tool", "{}"),
                    ]),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        if index == 1 {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("done"),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let path = self.read_path.lock().expect("read path lock").take();
        if let Some(path) = path {
            let arguments = json!({"path": path, "limit": 3}).to_string();
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![ToolCall::new(
                        "read_spill",
                        "read_file",
                        arguments,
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

struct SingleReadProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    read_path: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl ModelProvider for SingleReadProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let path = self.read_path.lock().expect("read path lock").take();
        if let Some(path) = path {
            let arguments = json!({"path": path, "limit": 3}).to_string();
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![ToolCall::new(
                        "read_spill",
                        "read_file",
                        arguments,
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

fn tool_spill_path_from_requests(requests: &[ModelRequest]) -> Option<String> {
    for request in requests {
        for message in &request.messages {
            if message.role == Role::Tool && message.content.contains("full content saved to: ") {
                let path = message
                    .content
                    .split("full content saved to: ")
                    .nth(1)?
                    .split(" ...]")
                    .next()?
                    .to_string();
                return Some(path);
            }
        }
    }
    None
}

#[tokio::test]
async fn spill_cache_eviction_keeps_tool_output_readable_through_durable_original() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let read_path = Arc::new(Mutex::new(None));
    let provider = Arc::new(EvictAndReadProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
        read_path: Arc::clone(&read_path),
    });
    let policy = ContextPolicy::new(100_000)
        .with_spill_policy(1_000, 200, 100)
        .with_spill_limits(1024 * 1024, 1024 * 1024, 1)
        .with_dedupe_ttl_secs(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy)
            .with_tool(Arc::new(MultiLineTool)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let events: Vec<AgentEvent> = session
        .run("inspect two big outputs")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let first_path = {
        let requests = requests.lock().expect("requests lock");
        tool_spill_path_from_requests(&requests).expect("spill path")
    };
    assert!(
        !std::path::Path::new(&first_path).exists(),
        "spill 缓存满时应清理最旧文件"
    );
    let original = data_dir
        .join("context")
        .join("sessions")
        .join(session_id.to_string())
        .join("spill-originals")
        .join(
            std::path::Path::new(&first_path)
                .file_name()
                .expect("spill file name"),
        );
    assert!(original.is_file(), "完整原文应持久保存到 spill-originals");
    let usage = session.spill_usage().expect("spill usage");
    assert_eq!(usage.files, 1);
    assert_eq!(usage.original_files, 2);

    *read_path.lock().expect("read path lock") = Some(first_path.clone());
    let events: Vec<AgentEvent> = session
        .run("read evicted spill")
        .await
        .expect("read turn")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    {
        let requests = requests.lock().expect("requests lock");
        let last = requests.last().expect("last request");
        let read_result = last
            .messages
            .iter()
            .find(|message| {
                message.role == Role::Tool
                    && message.tool_call_id.as_deref() == Some("read_spill")
            })
            .expect("read result");
        assert!(
            read_result.content.contains("row-0000-"),
            "被回收缓存的 spill 应从持久原文读取：{}",
            read_result.content
        );
    }

    let _: Vec<AgentEvent> = session
        .run("/clear")
        .await
        .expect("clear")
        .collect()
        .await;
    *read_path.lock().expect("read path lock") = Some(first_path.clone());
    let events: Vec<AgentEvent> = session
        .run("read after clear")
        .await
        .expect("read after clear")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    {
        let requests = requests.lock().expect("requests lock");
        let last = requests.last().expect("last request");
        let read_result = last
            .messages
            .iter()
            .find(|message| {
                message.role == Role::Tool
                    && message.tool_call_id.as_deref() == Some("read_spill")
            })
            .expect("read result after clear");
        assert!(
            read_result.content.contains("row-0000-"),
            "/clear 不应删除持久原文：{}",
            read_result.content
        );
    }
    session.close();

    let resume_requests = Arc::new(Mutex::new(Vec::new()));
    *read_path.lock().expect("read path lock") = Some(first_path.clone());
    let resume_provider = Arc::new(SingleReadProvider {
        requests: Arc::clone(&resume_requests),
        read_path: Arc::clone(&read_path),
    });
    let resume_core = Core::new(
        CoreConfig::new(resume_provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let resumed = resume_core
        .resume_session(session_id)
        .await
        .expect("resume");
    let events: Vec<AgentEvent> = resumed
        .run("read after restart")
        .await
        .expect("read after restart")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    {
        let requests = resume_requests.lock().expect("requests lock");
        let last = requests.last().expect("last request");
        let read_result = last
            .messages
            .iter()
            .find(|message| {
                message.role == Role::Tool
                    && message.tool_call_id.as_deref() == Some("read_spill")
            })
            .expect("read result after restart");
        assert!(
            read_result.content.contains("row-0000-"),
            "重启后持久原文仍应可读：{}",
            read_result.content
        );
    }
    resumed.close();
}

struct SpillArchiveProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    normal_calls: Mutex<usize>,
}

#[async_trait]
impl ModelProvider for SpillArchiveProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let summary = is_summary_request(&request);
        self.requests.lock().expect("requests lock").push(request);
        if summary {
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant("SPILL_SUMMARY"),
                    usage: Some(Usage::new(1, 1)),
                },
            ])));
        }
        let index = {
            let mut calls = self.normal_calls.lock().expect("normal calls");
            let index = *calls;
            *calls += 1;
            index
        };
        if index == 0 {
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
                message: Message::assistant(format!("done {}", "x".repeat(5_000))),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn compaction_archive_keeps_spill_visible_text_without_copying_full_output() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(SpillArchiveProvider {
        requests: Arc::clone(&requests),
        normal_calls: Mutex::new(0),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_spill_policy(1_000, 200, 100);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy)
            .with_tool(Arc::new(MultiLineTool)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    for prompt in ["first", "second"] {
        let events: Vec<AgentEvent> = session
            .run(prompt)
            .await
            .expect("run")
            .collect()
            .await;
        assert!(!events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. })));
    }
    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    let (_, archive) = read_archive_batches(&archive_dir);
    let spill_path = {
        let requests = requests.lock().expect("requests lock");
        tool_spill_path_from_requests(&requests).expect("spill path")
    };
    assert!(
        archive.contains(&spill_path),
        "归档批次应保留当时模型可见的 spill 路径"
    );
    assert!(
        archive.len() < 30_000,
        "归档不应复制 spill 全文：len={}",
        archive.len()
    );
    assert!(
        !archive.contains("row-1500-"),
        "归档只应包含预览，不应包含 spill 中部全文"
    );
    session.close();
}

struct ToolReferenceProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait]
impl ModelProvider for ToolReferenceProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let mut message = Message::assistant("done");
        message.tool_references = vec!["deferred_tool".to_string()];
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message,
                usage: Some(Usage::new(0, 1)),
            },
        ])))
    }
}

struct DeferredTool;

#[async_trait]
impl Tool for DeferredTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "deferred_tool",
            "deferred tool description ".repeat(200),
            json!({"type": "object", "properties": {}}),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success("ok"))
    }
}

#[tokio::test]
async fn clear_context_drops_tool_references_and_applies_output_limit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ToolReferenceProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
    });
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_deferred_host_tools(vec![Arc::new(DeferredTool)]),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    session.set_native_deferred_tools(true);
    session.set_max_output_tokens(Some(2_048));
    let _: Vec<AgentEvent> = session
        .run("hello")
        .await
        .expect("run")
        .collect()
        .await;
    {
        let requests = provider.requests.lock().expect("requests lock");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].options.max_output_tokens, Some(2_048));
    }
    let with_reference = session.context_usage().await.tokens;
    session.clear_context().await.expect("clear");
    let cleared = session.context_usage().await.tokens;
    assert!(
        cleared + 1_000 < with_reference,
        "清零后不应再计入已加载延迟工具：{with_reference} -> {cleared}"
    );
    session.close();

    let resumed_core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_deferred_host_tools(vec![Arc::new(DeferredTool)]),
    );
    let resumed = resumed_core
        .resume_session(session_id)
        .await
        .expect("resume session");
    resumed.set_native_deferred_tools(true);
    let resumed_tokens = resumed.context_usage().await.tokens;
    assert!(
        resumed_tokens + 1_000 < with_reference,
        "恢复会话时只应扫描活动窗口：{with_reference} -> {resumed_tokens}"
    );
    resumed.close();
}

#[tokio::test]
async fn unprofitable_prefix_pressure_skips_compaction_and_advises_new_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SHOULD_NOT_SUMMARIZE".to_string(),
        reply_text: "ok".to_string(),
        normal_usage: Usage::new(0, 1),
        summary_usage: Usage::new(1, 1),
    });
    let policy = ContextPolicy::new(10_000)
        .with_compaction_threshold(50)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_profitable_compaction_guard(true);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("hello")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let advice = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::ContextMaintenance { kind, detail, .. }
                if kind == "new_session_advised" =>
            {
                Some(detail.clone())
            }
            _ => None,
        })
        .expect("new session advice");
    assert!(advice.contains("固定前缀"), "{advice}");
    assert!(advice.contains("建议新建会话"), "{advice}");
    assert_eq!(
        provider.requests.lock().expect("requests lock").len(),
        1,
        "不应发起摘要请求"
    );
    session.close();
}

#[tokio::test]
async fn pressure_compaction_keeps_current_user_image_in_tail() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SHOULD_NOT_SUMMARIZE".to_string(),
        reply_text: "ok".to_string(),
        normal_usage: Usage::new(0, 1),
        summary_usage: Usage::new(1, 1),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(3_000)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(100)
        .with_min_reclaim_tokens(0)
        .with_profitable_compaction_guard(true);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run(format!("hello {}", "A".repeat(2_000)))
        .await
        .expect("first")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run_with_images(
            "look",
            vec![ImageInput::new(
                "image/png",
                "data:image/png;base64,AAAA",
            )],
        )
        .await
        .expect("second")
        .collect()
        .await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Compaction { .. })),
        "{events:?}"
    );
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, detail, .. }
            if kind == "new_session_advised" && detail.contains("图片")
    )));
    let requests = provider.requests.lock().expect("requests lock");
    let final_main = requests
        .iter()
        .rev()
        .find(|request| !is_summary_request(request))
        .expect("final main request");
    assert!(final_main.messages.iter().any(|message| {
        message.role == Role::User
            && message
                .images
                .iter()
                .any(|image| image.data_url.contains("data:image/png;base64,AAAA"))
    }));
    session.close();
}

struct AlwaysOverflowProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait]
impl ModelProvider for AlwaysOverflowProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        Err(ModelError::ContextWindowExceeded(
            "模型上下文超限".to_string(),
        ))
    }
}

#[tokio::test]
async fn overflow_with_unprofitable_prefix_advises_new_session_without_forced_compaction() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(AlwaysOverflowProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
    });
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(1_000)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_profitable_compaction_guard(true);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("hello")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. })));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ContextMaintenance { kind, .. } if kind == "new_session_advised"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::Model(ModelError::Protocol(message)),
            ..
        } if message.contains("固定前缀") && message.contains("新建会话")
    )));
    assert_eq!(
        provider.requests.lock().expect("requests lock").len(),
        1,
        "不应发起摘要请求"
    );
    session.close();
}

#[tokio::test]
async fn summary_fixed_prefix_overflow_reuses_new_session_guard_without_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "SHOULD_NOT_SUMMARIZE".to_string(),
        reply_text: "ok".to_string(),
        normal_usage: Usage::new(0, 1),
        summary_usage: Usage::new(1, 1),
    });
    let policy = ContextPolicy::new(10_000)
        .with_compaction_threshold(10_000)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_profitable_compaction_guard(true);
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_system_prompt("P".repeat(30_000))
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
    let error = session
        .compact_context()
        .await
        .expect_err("compaction must be refused when the summary prefix cannot fit");
    let message = format!("{error}");
    assert!(message.contains("固定前缀"), "{message}");
    assert!(message.contains("摘要输出预算"), "{message}");
    assert!(message.contains("建议新建会话"), "{message}");
    assert_eq!(
        provider.requests.lock().expect("requests lock").len(),
        1,
        "摘要固定前缀超限时不应发起摘要请求"
    );
    session.close();
}

#[tokio::test]
async fn ten_compactions_keep_original_content_reachable_from_latest_archive_index() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ContextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        summary_text: "PROBE_SUMMARY".to_string(),
        reply_text: "assistant-reply".to_string(),
        normal_usage: Usage::new(0, 1),
        summary_usage: Usage::new(10, 1),
    });
    let policy = ContextPolicy::new(10_000)
        .with_compaction_threshold(50)
        .with_profitable_compaction_guard(false)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let marker = "ORIGINAL_MARKER_TEN_ROUNDS";
    let first = format!("{marker} {}", "A".repeat(2_000));
    let mut compactions = 0_usize;
    for turn in 0..11_u64 {
        let prompt = if turn == 0 {
            first.clone()
        } else {
            format!("turn-{turn}")
        };
        let events: Vec<AgentEvent> = session.run(prompt).await.expect("run").collect().await;
        compactions += events
            .iter()
            .filter(|event| matches!(event, AgentEvent::Compaction { .. }))
            .count();
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, AgentEvent::Error { .. })),
            "turn {turn} 产生错误事件：{events:?}"
        );
    }
    session.close();
    assert!(compactions >= 10, "至少触发 10 次压缩：{compactions}");

    let store = JsonlSessionStore::new(&data_dir);
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let summaries: Vec<_> = loaded
        .records
        .iter()
        .filter_map(|record| match record {
            SessionRecord::Summary {
                content,
                recovery_archive_index,
                checkpoint,
                ..
            } => Some((
                content.clone(),
                recovery_archive_index.clone(),
                checkpoint.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(summaries.len(), compactions);
    let (summary_content, index_name, checkpoint) =
        summaries.last().expect("latest summary");
    assert!(summary_content.contains("PROBE_SUMMARY"));
    assert_eq!(
        checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.summary_id),
        Some(compactions as u64)
    );
    let index_name = index_name.clone().expect("latest archive index");
    let archive_dir = archive_dir_for(&data_dir, &session_id.to_string());
    let index = std::fs::read_to_string(archive_dir.join(index_name)).expect("archive index");
    let (batches, combined) = read_archive_batches(&archive_dir);
    assert!(batches.len() >= 10, "归档批次数：{}", batches.len());
    assert_eq!(index.matches("## 批次").count(), batches.len());
    assert!(combined.contains(marker), "10 轮后原始内容应仍在归档批次中");
    assert!(!summary_content.contains(marker));
    for path in &batches {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("batch name");
        assert!(
            index.contains(name),
            "最新累积索引必须仍引用历史批次：{name}"
        );
    }
}
