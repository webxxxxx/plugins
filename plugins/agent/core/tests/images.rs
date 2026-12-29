use std::sync::{Arc, Mutex};

use agent_core::{
    sha256_hex, AgentEvent, Core, CoreConfig, FinishReason, ImageInput, JsonlSessionStore, Message,
    ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream, Role, SessionAccess,
    SessionId, SessionMeta, SessionOptions, SessionRecord, SessionStore, StoredContent,
    StoredMessage, TurnId, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};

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
async fn attachment_reference_is_persisted_and_materialized_for_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_root = temp.path().join("data");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let uploaded = data_root.join("attachments/session/pic.png");
    std::fs::create_dir_all(uploaded.parent().expect("parent")).expect("attachments");
    std::fs::write(&uploaded, [1_u8, 2, 3, 4]).expect("image");
    let reference = ImageInput::from_attachment(
        "image/png",
        "attachments/session/pic.png",
        4,
        sha256_hex(&[1_u8, 2, 3, 4]),
    );

    let provider = Arc::new(RecordingProvider::new());
    let store = Arc::new(JsonlSessionStore::new(data_root.join("sessions")));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_session_store(store.clone())
            .with_attachment_root(&data_root),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    let _: Vec<AgentEvent> = session
        .run_with_images("look", vec![reference])
        .await
        .expect("run")
        .collect()
        .await;
    session.close();

    {
        let requests = provider.requests.lock().expect("requests lock");
        let request = requests.last().expect("request");
        let image = request
            .iter()
            .find_map(|message| message.images.first())
            .expect("request image");
        assert_eq!(image.data_url, "data:image/png;base64,AQIDBA==");
    }
    let loaded = store
        .load_session(session_id)
        .await
        .expect("load")
        .expect("session");
    let user = loaded
        .messages
        .iter()
        .find(|message| message.role == Role::User)
        .expect("user message");
    let image = user.images.first().expect("stored image");
    assert!(image.data_url.is_empty());
    let attachment = image.attachment.as_ref().expect("stored reference");
    assert_eq!(attachment.path, "attachments/session/pic.png");
    assert_eq!(attachment.size, 4);
    assert_eq!(attachment.sha256, sha256_hex(&[1_u8, 2, 3, 4]));
    let transcript = std::fs::read_to_string(
        data_root
            .join("sessions")
            .join("sessions")
            .join(session_id.to_string())
            .join("transcript-000001.jsonl"),
    )
    .expect("transcript");
    assert!(transcript.contains("\"attachment\""), "{transcript}");
    assert!(!transcript.contains("data:image"), "{transcript}");
}

#[tokio::test]
async fn legacy_inline_image_is_replaced_on_resume_before_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_root = temp.path().join("data");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let store = Arc::new(JsonlSessionStore::new(data_root.join("sessions")));
    let session_id = SessionId::from(901);
    store
        .create_session(SessionMeta {
            id: session_id,
            workspace: workspace.clone(),
            access: SessionAccess::ReadOnly,
            root_session_id: None,
        })
        .await
        .expect("create session");
    store
        .append(
            session_id,
            SessionRecord::Message {
                turn_id: TurnId::from(1),
                message: StoredMessage {
                    role: Role::User,
                    content: StoredContent::Text {
                        text: "old image".to_string(),
                    },
                    reasoning_content: None,
                    reasoning_signature: None,
                    tool_calls: Vec::new(),
                    tool_call_id: None,
                    images: vec![ImageInput::new(
                        "image/png",
                        "data:image/png;base64,AQIDBA==",
                    )],
                    tool_references: Vec::new(),
                    metadata: None,
                },
            },
        )
        .await
        .expect("append legacy image");

    let provider = Arc::new(RecordingProvider::new());
    let core = Core::new(CoreConfig::new(provider.clone()).with_session_store(store));
    let session = core
        .resume_session(session_id)
        .await
        .expect("resume session");
    let _: Vec<AgentEvent> = session.run("new").await.expect("run").collect().await;
    session.close();

    let requests = provider.requests.lock().expect("requests lock");
    let request = requests.last().expect("request");
    let old = request
        .iter()
        .find(|message| message.role == Role::User && message.content.contains("old image"))
        .expect("old user message");
    assert!(old.images.is_empty());
    assert!(old.content.contains("历史图片不可用"), "{}", old.content);
    assert!(old.content.contains("重新附加"), "{}", old.content);
    assert!(
        !request
            .iter()
            .any(|message| message.content.contains("AQIDBA==")),
        "legacy image data must not reach the model request"
    );
}
