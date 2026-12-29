use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, Core, CoreConfig, FinishReason, Message, ModelError, ModelEvent, ModelProvider,
    ModelRequest, ModelStream, SessionAccess, SessionOptions, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};

struct ReasoningProvider {
    requests: Arc<Mutex<Vec<Vec<Message>>>>,
    calls: Mutex<usize>,
    prune: bool,
}

#[async_trait]
impl ModelProvider for ReasoningProvider {
    fn prune_stale_reasoning(&self) -> bool {
        self.prune
    }

    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests
            .lock()
            .expect("requests lock")
            .push(request.messages.clone());
        let mut calls = self.calls.lock().expect("calls lock");
        let index = *calls;
        *calls += 1;
        drop(calls);
        let mut message = Message::assistant(if index == 0 { "first" } else { "second" });
        message.reasoning = Some(format!("thought-{index}"));
        message.reasoning_signature = Some(format!("sig-{index}"));
        let usage = Usage::new(1, 1);
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::Usage(usage),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message,
                usage: Some(usage),
            },
        ])))
    }
}

async fn second_request_messages(prune: bool) -> Vec<Message> {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ReasoningProvider {
        requests: Arc::clone(&requests),
        calls: Mutex::new(0),
        prune,
    });
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path().join("data")));
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run("first user")
        .await
        .expect("first")
        .collect()
        .await;
    let _: Vec<AgentEvent> = session
        .run("second user")
        .await
        .expect("second")
        .collect()
        .await;
    session.close();
    let requests = requests.lock().expect("requests lock");
    requests
        .get(1)
        .cloned()
        .expect("second request messages")
}

fn first_assistant(messages: &[Message]) -> &Message {
    messages
        .iter()
        .find(|message| message.role == agent_core::Role::Assistant && message.content == "first")
        .expect("first assistant message")
}

#[tokio::test]
async fn declared_provider_prunes_reasoning_before_last_user() {
    let messages = second_request_messages(true).await;
    let assistant = first_assistant(&messages);
    assert_eq!(assistant.reasoning, None);
    assert_eq!(assistant.reasoning_signature, None);
}

#[tokio::test]
async fn default_provider_keeps_reasoning() {
    let messages = second_request_messages(false).await;
    let assistant = first_assistant(&messages);
    assert_eq!(assistant.reasoning.as_deref(), Some("thought-0"));
    assert_eq!(assistant.reasoning_signature.as_deref(), Some("sig-0"));
}
