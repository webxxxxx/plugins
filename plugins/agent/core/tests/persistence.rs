use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    ImageInput,
    ToolPermission,
    ApprovalDecision, ApprovalHandler, ApprovalRequest, BlobRef, Core, CoreConfig, FinishReason,
    JsonlSessionStore, LoadedSession, Message, ModelError, ModelEvent, ModelProvider, ModelRequest,
    ModelStream, Redactor, Role, SessionAccess, SessionId, SessionMeta, SessionOptions,
    SessionRecord, SessionStore, SessionStoreError, StoredContent, StoredMessage, Tool, ToolCall,
    ToolContext, ToolError, ToolOutput, ToolRegistry, ToolSpec, TurnId, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

fn transcript_path(store: &JsonlSessionStore, session_id: SessionId) -> PathBuf {
    store
        .root()
        .join("sessions")
        .join(session_id.to_string())
        .join("transcript-000001.jsonl")
}

fn append_raw(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .append(true)
        .open(path)
        .expect("open transcript for raw append");
    file.write_all(bytes).expect("append raw bytes");
}

fn meta(session_id: SessionId, root: &Path) -> SessionMeta {
    SessionMeta {
        id: session_id,
        workspace: root.join("workspace"),
        access: SessionAccess::ReadWrite,
        root_session_id: None,
    }
}

fn text_message(role: Role, content: &str) -> StoredMessage {
    StoredMessage {
        role,
        content: StoredContent::Text {
            text: content.to_string(),
        },
        reasoning_content: None,
        reasoning_signature: None,
        tool_calls: Vec::new(),
        tool_call_id: None,
        images: Vec::new(),
        tool_references: Vec::new(),
        metadata: None,
    }
}

fn text_record(turn: u64, role: Role, content: &str) -> SessionRecord {
    SessionRecord::Message {
        turn_id: TurnId::from(turn),
        message: text_message(role, content),
    }
}

fn blob_record(turn: u64, tool_call_id: &str, blob_id: BlobRef, bytes: usize) -> SessionRecord {
    let _ = tool_call_id;
    SessionRecord::MessageBlob {
        turn_id: TurnId::from(turn),
        blob_id,
        bytes,
        role: Role::Tool,
    }
}

fn all_file_contents(root: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(root) {
        let entry = entry.expect("walk test data");
        if entry.file_type().is_file() {
            let bytes = std::fs::read(entry.path()).expect("read test data file");
            files.push((
                entry.path().to_path_buf(),
                String::from_utf8_lossy(&bytes).into_owned(),
            ));
        }
    }
    files
}

#[tokio::test]
async fn jsonl_store_persists_records_and_ignores_unknown_types() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path());
    let session_id = SessionId::from(7);
    let session_meta = meta(session_id, temp.path());
    store
        .create_session(session_meta.clone())
        .await
        .expect("create session");

    store
        .append(session_id, text_record(1, Role::User, "hi"))
        .await
        .expect("append message");
    store
        .append(
            session_id,
            SessionRecord::Approval {
                turn_id: TurnId::from(1),
                tool_call_id: "call_1".to_string(),
                tool_name: "write_file".to_string(),
                arguments: json!({"path": "a.txt"}),
                decision: ApprovalDecision::Approve,
            },
        )
        .await
        .expect("append approval");
    store
        .append(
            session_id,
            SessionRecord::Summary {
                turn_id: TurnId::from(1),
                content: "summary".to_string(),
                active_state: None,
                retained_from: 0,
                retained_user_messages: Vec::new(),
                recovery_archive_index: None,
                recovery_archive_gaps: Vec::new(),
                checkpoint: None,
            },
        )
        .await
        .expect("append summary");
    store
        .append(
            session_id,
            SessionRecord::Usage {
                turn_id: TurnId::from(1),
                usage: Usage::new(1, 2),
            },
        )
        .await
        .expect("append usage");

    append_raw(
        &transcript_path(&store, session_id),
        b"{\"version\":1,\"type\":\"future_record\",\"payload\":true}\n",
    );

    let raw_transcript =
        std::fs::read_to_string(transcript_path(&store, session_id)).expect("read transcript");
    assert!(raw_transcript
        .lines()
        .all(|line| !line.is_empty() && line.contains("\"version\":1")));

    let loaded = store
        .load_session(session_id)
        .await
        .expect("load session")
        .expect("session exists");
    assert_eq!(loaded.meta, session_meta);
    assert_eq!(loaded.records.len(), 4);
    assert!(loaded.records.iter().any(|record| matches!(
        record,
        SessionRecord::Approval {
            decision: ApprovalDecision::Approve,
            ..
        }
    )));
    assert!(loaded.records.iter().any(
        |record| matches!(record, SessionRecord::Summary { content, .. } if content == "summary")
    ));
    assert!(loaded.records.iter().any(
        |record| matches!(record, SessionRecord::Usage { usage, .. } if *usage == Usage::new(1, 2))
    ));
    assert_eq!(loaded.messages, vec![Message::user("hi")]);

    let duplicate = store.create_session(meta(session_id, temp.path())).await;
    assert!(matches!(
        duplicate,
        Err(SessionStoreError::SessionExists(id)) if id == session_id
    ));
}

#[tokio::test]
async fn jsonl_store_recovers_to_last_complete_record_without_rewriting_valid_history() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path());
    let session_id = SessionId::from(8);
    store
        .create_session(meta(session_id, temp.path()))
        .await
        .expect("create session");
    store
        .append(session_id, text_record(1, Role::User, "first"))
        .await
        .expect("append first");
    store
        .append(session_id, text_record(1, Role::Assistant, "second"))
        .await
        .expect("append second");

    let transcript = transcript_path(&store, session_id);
    let valid_bytes = std::fs::read(&transcript).expect("read valid transcript");
    append_raw(&transcript, b"{\"type\":\"message\",\"turn_id\":1,\"mes");

    let loaded = store
        .load_session(session_id)
        .await
        .expect("load session")
        .expect("session exists");
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.records.len(), 2);
    assert_eq!(loaded.messages[0], Message::user("first"));
    assert_eq!(loaded.messages[1], Message::assistant("second"));
    let after_load = std::fs::read(&transcript).expect("read transcript after load");
    assert!(
        after_load.starts_with(&valid_bytes),
        "valid history must be preserved byte for byte"
    );
    assert!(
        after_load.len() > valid_bytes.len(),
        "loading must not silently rewrite the corrupted tail"
    );

    // 用新的存储实例追加，模拟重启后不依赖 load_session 的内存状态。
    let fresh_store = JsonlSessionStore::new(temp.path());
    fresh_store
        .append(session_id, text_record(2, Role::User, "third"))
        .await
        .expect("append after recovery");
    let after_append = std::fs::read(&transcript).expect("read transcript after append");
    assert!(after_append.starts_with(&valid_bytes));
    assert!(
        !after_append.ends_with(b"\"mes"),
        "append must discard the corrupt tail before appending"
    );
    let reloaded = fresh_store
        .load_session(session_id)
        .await
        .expect("reload session")
        .expect("session exists");
    assert_eq!(reloaded.messages.len(), 3);
    assert_eq!(reloaded.messages[2], Message::user("third"));
}

#[tokio::test]
async fn jsonl_store_blob_refs_and_delete_clean_unreferenced_blobs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path());
    let session_a = SessionId::from(9);
    let session_b = SessionId::from(10);
    store
        .create_session(meta(session_a, temp.path()))
        .await
        .expect("create session a");
    store
        .create_session(meta(session_b, temp.path()))
        .await
        .expect("create session b");

    let shared_bytes = serde_json::to_vec(&text_message(Role::Tool, "shared output")).expect("json");
    let only_a_bytes = serde_json::to_vec(&text_message(Role::Tool, "only a output")).expect("json");
    let only_b_bytes = serde_json::to_vec(&text_message(Role::Tool, "only b output")).expect("json");
    let shared = store
        .write_blob(&shared_bytes)
        .await
        .expect("shared blob");
    let only_a = store.write_blob(&only_a_bytes).await.expect("a blob");
    let only_b = store.write_blob(&only_b_bytes).await.expect("b blob");

    store
        .append(session_a, blob_record(1, "call_a1", shared.clone(), shared_bytes.len()))
        .await
        .expect("append a shared");
    store
        .append(session_a, blob_record(1, "call_a2", only_a.clone(), only_a_bytes.len()))
        .await
        .expect("append a only");
    store
        .append(session_b, blob_record(1, "call_b1", shared.clone(), shared_bytes.len()))
        .await
        .expect("append b shared");
    store
        .append(session_b, blob_record(1, "call_b2", only_b.clone(), only_b_bytes.len()))
        .await
        .expect("append b only");

    let loaded_a = store
        .load_session(session_a)
        .await
        .expect("load a")
        .expect("a exists");
    assert_eq!(loaded_a.messages.len(), 2);
    assert_eq!(loaded_a.messages[0].content, "shared output");
    assert_eq!(loaded_a.messages[1].content, "only a output");

    assert!(store.delete_session(session_a).await.expect("delete a"));
    assert!(store
        .load_session(session_a)
        .await
        .expect("load deleted a")
        .is_none());
    assert!(matches!(
        store.read_blob(&only_a).await,
        Err(SessionStoreError::MissingBlob(_))
    ));
    assert_eq!(
        store
            .read_blob(&shared)
            .await
            .expect("shared still referenced"),
            shared_bytes
    );
    assert_eq!(
        store.read_blob(&only_b).await.expect("b blob remains"),
        only_b_bytes
    );
    assert!(!store
        .delete_session(session_a)
        .await
        .expect("delete missing a"));

    assert!(store.delete_session(session_b).await.expect("delete b"));
    assert!(matches!(
        store.read_blob(&shared).await,
        Err(SessionStoreError::MissingBlob(_))
    ));
    assert!(matches!(
        store.read_blob(&only_b).await,
        Err(SessionStoreError::MissingBlob(_))
    ));
}

#[tokio::test]
async fn jsonl_store_cleanup_removes_historical_orphan_blobs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path()).with_blob_grace(Duration::ZERO);
    let session = SessionId::from(11);
    store
        .create_session(meta(session, temp.path()))
        .await
        .expect("create session");
    let kept_bytes = serde_json::to_vec(&text_message(Role::Tool, "kept")).expect("json");
    let referenced = store.write_blob(&kept_bytes).await.expect("referenced blob");
    let historical_store = JsonlSessionStore::new(temp.path());
    let orphan = historical_store
        .write_blob(b"orphan")
        .await
        .expect("orphan blob");
    store
        .append(session, blob_record(1, "call_kept", referenced.clone(), kept_bytes.len()))
        .await
        .expect("append referenced");
    store
        .cleanup_orphaned_blobs()
        .await
        .expect("cleanup orphans");
    assert_eq!(
        store.read_blob(&referenced).await.expect("referenced remains"),
        kept_bytes
    );
    assert!(matches!(
        store.read_blob(&orphan).await,
        Err(SessionStoreError::MissingBlob(_))
    ));
}

#[tokio::test]
async fn corrupt_middle_transcript_line_does_not_truncate_later_valid_records() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path());
    let session = SessionId::from(12);
    store
        .create_session(meta(session, temp.path()))
        .await
        .expect("create session");
    store
        .append(session, text_record(1, Role::User, "first"))
        .await
        .expect("append first");
    let transcript = transcript_path(&store, session);
    append_raw(&transcript, b"not-json-middle-line\n");
    let mut second = serde_json::to_value(text_record(2, Role::Assistant, "second"))
        .expect("serialize record");
    second["version"] = json!(1);
    append_raw(&transcript, format!("{}\n", second).as_bytes());

    let loaded = store
        .load_session(session)
        .await
        .expect("load")
        .expect("session");
    assert_eq!(
        loaded.messages,
        vec![Message::user("first"), Message::assistant("second")],
        "中间坏行应被跳过而不是丢弃后续记录"
    );
    let before = std::fs::read(&transcript).expect("read transcript");
    let fresh_store = JsonlSessionStore::new(temp.path());
    fresh_store
        .append(session, text_record(3, Role::User, "third"))
        .await
        .expect("append third");
    let after = std::fs::read(&transcript).expect("read after append");
    assert!(
        after.starts_with(&before),
        "append 不应截断中间坏行之后的有效记录"
    );
    let reloaded = fresh_store
        .load_session(session)
        .await
        .expect("reload")
        .expect("session");
    assert_eq!(reloaded.messages.len(), 3);
    assert_eq!(reloaded.messages[2], Message::user("third"));
}

#[tokio::test]
async fn in_flight_blob_survives_delete_session_before_append_reference() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path()).with_blob_grace(Duration::ZERO);
    let session = SessionId::from(14);
    store
        .create_session(meta(session, temp.path()))
        .await
        .expect("create session");
    let inflight = store.write_blob(b"awaiting append").await.expect("write blob");
    assert!(store.delete_session(session).await.expect("delete session"));
    assert_eq!(
        store.read_blob(&inflight).await.expect("inflight blob protected"),
        b"awaiting append"
    );
}

#[tokio::test]
async fn blob_cleanup_protects_fresh_unreferenced_blobs_during_grace_period() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path());
    let session = SessionId::from(13);
    store
        .create_session(meta(session, temp.path()))
        .await
        .expect("create session");
    let fresh = store.write_blob(b"just written").await.expect("write blob");
    store
        .cleanup_orphaned_blobs()
        .await
        .expect("cleanup with grace");
    assert_eq!(
        store.read_blob(&fresh).await.expect("fresh blob protected"),
        b"just written"
    );
}

#[tokio::test]
async fn stored_messages_preserve_reasoning_content() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path());
    let session = SessionId::from(12);
    store
        .create_session(meta(session, temp.path()))
        .await
        .expect("create session");
    store
        .append(
            session,
            SessionRecord::Message {
                turn_id: TurnId::from(1),
                message: StoredMessage {
                    role: Role::Assistant,
                    content: StoredContent::Text {
                        text: "answer".to_string(),
                    },
                    reasoning_content: Some("thinking".to_string()),
                    reasoning_signature: None,
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                    images: Vec::new(),
                    tool_references: Vec::new(),
                    metadata: None,
                },
            },
        )
        .await
        .expect("append reasoning message");
    let loaded = store
        .load_session(session)
        .await
        .expect("load")
        .expect("session");
    assert_eq!(loaded.messages[0].reasoning.as_deref(), Some("thinking"));
}

struct RecordingProvider {
    requests: Arc<Mutex<Vec<Vec<Message>>>>,
}

impl RecordingProvider {
    fn new() -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[async_trait]
impl ModelProvider for RecordingProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests
            .lock()
            .expect("requests lock")
            .push(request.messages.clone());
        let reply = "reply";
        let usage = Usage::new(1, 1);
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(reply.to_string()),
            ModelEvent::Usage(usage),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(reply),
                usage: Some(usage),
            },
        ])))
    }
}

#[tokio::test]
async fn core_persists_history_resumes_after_torn_tail_and_deletes_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_root = temp.path().join("data");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let store = Arc::new(JsonlSessionStore::new(&data_root));

    let provider = Arc::new(RecordingProvider::new());
    let core = Core::new(CoreConfig::new(provider.clone()).with_session_store(store.clone()));
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let session_id = session.id();
    let run = session.run("hi").await.expect("run first turn");
    let events: Vec<_> = run.collect().await;
    assert!(events.iter().any(|event| matches!(
        event,
        agent_core::AgentEvent::Model(ModelEvent::Done { message, .. })
            if message.content == "reply"
    )));
    session.close();

    let loaded = store
        .load_session(session_id)
        .await
        .expect("load after first turn")
        .expect("session exists");
    assert_eq!(
        loaded.messages,
        vec![Message::user("hi"), Message::assistant("reply")]
    );
    assert!(loaded
        .records
        .iter()
        .any(|record| matches!(record, SessionRecord::Usage { .. })));

    append_raw(
        &transcript_path(&store, session_id),
        b"{\"type\":\"usage\",\"turn_id\":99,\"usage\":{\"input_tokens\":9",
    );

    let resumed_provider = Arc::new(RecordingProvider::new());
    let resumed_core =
        Core::new(CoreConfig::new(resumed_provider.clone()).with_session_store(store.clone()));
    let resumed = resumed_core
        .resume_session(session_id)
        .await
        .expect("resume session");
    assert_eq!(resumed.id(), session_id);
    assert_eq!(resumed.workspace(), workspace.as_path());
    assert_eq!(resumed.access(), SessionAccess::ReadWrite);
    let run = resumed.run("again").await.expect("run second turn");
    assert_eq!(run.turn_id().get(), 2);
    let _: Vec<_> = run.collect().await;

    {
        let requests = resumed_provider.requests.lock().expect("requests lock");
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0],
            vec![
                Message::user("hi"),
                Message::assistant("reply"),
                Message::user("again"),
            ]
        );
    }

    let transcript =
        std::fs::read_to_string(transcript_path(&store, session_id)).expect("read transcript");
    assert!(!transcript.contains(r#"turn_id":99"#));
    let loaded = store
        .load_session(session_id)
        .await
        .expect("reload after second turn")
        .expect("session exists");
    assert_eq!(
        loaded.messages,
        vec![
            Message::user("hi"),
            Message::assistant("reply"),
            Message::user("again"),
            Message::assistant("reply"),
        ]
    );

    assert!(resumed_core
        .delete_session(session_id)
        .await
        .expect("delete session"));
    assert!(store
        .load_session(session_id)
        .await
        .expect("load deleted")
        .is_none());
    assert!(!resumed_core
        .delete_session(session_id)
        .await
        .expect("delete missing session"));
    resumed.close();
}

struct AutoApprove;

#[async_trait]
impl ApprovalHandler for AutoApprove {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

struct LargeEchoTool {
    content: String,
}

#[async_trait]
impl Tool for LargeEchoTool {
    fn permission(&self) -> ToolPermission {
        ToolPermission::Write
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "large_echo",
            "返回测试用大文本",
            json!({
                "type": "object",
                "properties": {"token": {"type": "string"}}
            }),
        )
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success(self.content.clone()))
    }
}

struct ToolCallingProvider {
    requests: Arc<Mutex<Vec<Vec<Message>>>>,
    call: ToolCall,
    final_text: String,
}

#[async_trait]
impl ModelProvider for ToolCallingProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let index = {
            let mut requests = self.requests.lock().expect("requests lock");
            let index = requests.len();
            requests.push(request.messages.clone());
            index
        };
        let events = if index == 0 {
            vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![self.call.clone()]),
                    usage: Some(Usage::new(1, 1)),
                },
            ]
        } else {
            vec![
                ModelEvent::Started,
                ModelEvent::TextDelta(self.final_text.clone()),
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(self.final_text.clone()),
                    usage: Some(Usage::new(2, 2)),
                },
            ]
        };
        Ok(Box::pin(stream::iter(events)))
    }
}

#[tokio::test]
async fn core_large_tool_output_goes_to_blob_and_secrets_are_redacted() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_root = temp.path().join("data");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let store = Arc::new(JsonlSessionStore::new(&data_root));
    let secret = "known-secret-123";
    let large_content = format!("{} {}", secret, "A".repeat(256));
    let provider = Arc::new(ToolCallingProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        call: ToolCall::new(
            "call_big",
            "large_echo",
            json!({"token": secret}).to_string(),
        ),
        final_text: "完成".to_string(),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_session_store(store.clone())
            .with_tool(Arc::new(LargeEchoTool {
                content: large_content.clone(),
            }))
            .with_redactor(Redactor::new())
            .with_secret(secret)
            .with_blob_threshold(32)
            .with_approval_handler(Arc::new(AutoApprove)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let session_id = session.id();
    let run = session
        .run("my secret is known-secret-123")
        .await
        .expect("run turn");
    let events: Vec<_> = run.collect().await;
    assert!(events.iter().any(|event| matches!(
        event,
        agent_core::AgentEvent::Model(ModelEvent::Done { message, .. })
            if message.content == "完成"
    )));

    let transcript =
        std::fs::read_to_string(transcript_path(&store, session_id)).expect("read transcript");
    assert!(!transcript.contains(secret));
    assert!(!transcript.contains(&large_content));
    assert!(transcript.contains("\"type\":\"message_blob\""));
    assert!(transcript.contains("[REDACTED]"));
    let blob_records = transcript
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|value| value["type"] == json!("message_blob"))
        .count();
    assert!(
        blob_records > 1,
        "整条消息外置应覆盖非 Tool 消息，而不只覆盖工具输出"
    );

    let loaded = store
        .load_session(session_id)
        .await
        .expect("load session")
        .expect("session exists");
    let tool_message = loaded
        .messages
        .iter()
        .find(|message| message.role == Role::Tool)
        .expect("tool message");
    assert!(!tool_message.content.contains(secret));
    assert!(tool_message.content.contains("[REDACTED]"));
    assert!(tool_message.content.len() > 32);

    let approval = loaded
        .records
        .iter()
        .find_map(|record| match record {
            SessionRecord::Approval {
                tool_name,
                arguments,
                decision,
                ..
            } if tool_name == "large_echo" => Some((arguments, decision)),
            _ => None,
        })
        .expect("approval record");
    assert_eq!(approval.0["token"], json!("[REDACTED]"));
    assert_eq!(*approval.1, ApprovalDecision::Approve);

    let blob_id = transcript
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value["type"] == json!("message_blob"))
        .and_then(|value| value["blob_id"].as_str().map(BlobRef::new))
        .expect("tool message blob reference");
    let blob_bytes = store.read_blob(&blob_id).await.expect("read blob");
    let blob_text = String::from_utf8_lossy(&blob_bytes);
    assert!(!blob_text.contains(secret));
    assert!(blob_text.contains("[REDACTED]"));

    for (_, content) in all_file_contents(&data_root) {
        assert!(!content.contains(secret));
    }
    session.close();
}

struct CountingStore {
    inner: JsonlSessionStore,
    appends: AtomicUsize,
}

#[async_trait]
impl SessionStore for CountingStore {
    async fn create_session(&self, meta: SessionMeta) -> Result<(), SessionStoreError> {
        self.inner.create_session(meta).await
    }

    async fn append(
        &self,
        session_id: SessionId,
        record: SessionRecord,
    ) -> Result<(), SessionStoreError> {
        self.appends.fetch_add(1, Ordering::Relaxed);
        self.inner.append(session_id, record).await
    }

    async fn load_session(
        &self,
        session_id: SessionId,
    ) -> Result<Option<LoadedSession>, SessionStoreError> {
        self.inner.load_session(session_id).await
    }

    async fn delete_session(&self, session_id: SessionId) -> Result<bool, SessionStoreError> {
        self.inner.delete_session(session_id).await
    }

    async fn write_blob(&self, bytes: &[u8]) -> Result<BlobRef, SessionStoreError> {
        self.inner.write_blob(bytes).await
    }

    async fn read_blob(&self, blob_id: &BlobRef) -> Result<Vec<u8>, SessionStoreError> {
        self.inner.read_blob(blob_id).await
    }
}

#[tokio::test]
async fn core_uses_replaceable_session_store() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let store = Arc::new(CountingStore {
        inner: JsonlSessionStore::new(temp.path().join("custom-data")),
        appends: AtomicUsize::new(0),
    });
    let provider = Arc::new(RecordingProvider::new());
    let core = Core::new(
        CoreConfig::new(provider)
            .with_tools(ToolRegistry::new())
            .with_session_store(store.clone()),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let run = session.run("hi").await.expect("run turn");
    let _: Vec<_> = run.collect().await;
    assert!(store.appends.load(Ordering::Relaxed) >= 3);

    let loaded = store
        .inner
        .load_session(session_id)
        .await
        .expect("load from injected store")
        .expect("session exists");
    assert_eq!(
        loaded.messages,
        vec![Message::user("hi"), Message::assistant("reply")]
    );
    session.close();
}

#[tokio::test]
async fn jsonl_store_serializes_concurrent_appends() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(JsonlSessionStore::new(temp.path()));
    let session_id = SessionId::from(11);
    store
        .create_session(meta(session_id, temp.path()))
        .await
        .expect("create session");

    let mut tasks = Vec::new();
    for index in 0..16 {
        let store = Arc::clone(&store);
        tasks.push(tokio::spawn(async move {
            store
                .append(
                    session_id,
                    text_record(1, Role::User, &format!("message-{index}")),
                )
                .await
        }));
    }
    for task in tasks {
        task.await.expect("append task").expect("concurrent append");
    }

    let loaded = store
        .load_session(session_id)
        .await
        .expect("load session")
        .expect("session exists");
    assert_eq!(loaded.records.len(), 16);
    assert_eq!(loaded.messages.len(), 16);
}

#[test]
fn redactor_redacts_literal_and_common_key_shape() {
    let redactor = Redactor::new().with_secret("my-secret");
    let redacted = redactor.redact_text("literal my-secret and common key sk-abcdefghijklmnop1234");
    assert!(!redacted.contains("my-secret"));
    assert!(!redacted.contains("sk-abcdefghijklmnop1234"));
    assert!(redacted.contains("[REDACTED]"));
}

#[tokio::test]
async fn jsonl_store_lists_sessions_newest_first() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("sessions-root");
    let store = JsonlSessionStore::new(&root);
    let older = meta(SessionId::from(1), &root);
    let newer = meta(SessionId::from(2), &root);
    store
        .create_session(older.clone())
        .await
        .expect("create older");
    store
        .create_session(newer.clone())
        .await
        .expect("create newer");
    assert_eq!(
        store.list_sessions().expect("list sessions"),
        vec![newer, older]
    );
}

#[tokio::test]
async fn stored_messages_preserve_image_inputs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = JsonlSessionStore::new(temp.path());
    let session_id = SessionId::from(9);
    store
        .create_session(meta(session_id, temp.path()))
        .await
        .expect("create session");
    let data_url = "data:image/png;base64,AQIDBA==".to_string();
    store
        .append(
            session_id,
            SessionRecord::Message {
                turn_id: TurnId::from(1),
                message: StoredMessage {
                    role: Role::User,
                    content: StoredContent::Text {
                        text: "look".to_string(),
                    },
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                    images: vec![ImageInput::new("image/png", data_url.clone())],
                    tool_references: Vec::new(),
                    metadata: None,
                reasoning_content: None,
                reasoning_signature: None,},
            },
        )
        .await
        .expect("append image message");
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load session")
        .expect("session exists");
    assert_eq!(loaded.messages.len(), 1);
    assert_eq!(loaded.messages[0].images.len(), 1);
    assert_eq!(loaded.messages[0].images[0].data_url, data_url);
    assert_eq!(loaded.messages[0].images[0].mime, "image/png");
}
