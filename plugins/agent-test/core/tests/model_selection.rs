use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, ContextPolicy, Core, CoreConfig, FinishReason, Message, ModelError, ModelEvent,
    ModelProvider, ModelRequest, ModelSelection, ModelStream, SessionAccess, SessionOptions,
    SubagentSpec, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Map};

struct RecordingProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait]
impl ModelProvider for RecordingProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let events = vec![
            ModelEvent::Started,
            ModelEvent::TextDelta("ok".to_string()),
            ModelEvent::Usage(Usage::new(1, 1)),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("ok"),
                usage: Some(Usage::new(1, 1)),
            },
        ];
        Ok(Box::pin(stream::iter(events)))
    }
}

#[tokio::test]
async fn model_selection_routes_requests_and_subagent_inherits_it() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(RecordingProvider {
        requests: Arc::clone(&requests),
    });
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path().join("data")));
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let mut extra = Map::new();
    extra.insert("thinking".to_string(), json!({"type": "enabled"}));
    session.set_model_selection(ModelSelection {
        provider: Some("ds".to_string()),
        model: Some("chosen-model".to_string()),
        reasoning_effort: Some("high".to_string()),
        extra,
    });
    session.set_context_policy(ContextPolicy::new(4096));
    assert_eq!(session.context_policy().context_window, 4096);
    let events: Vec<AgentEvent> = session
        .run("parent")
        .await
        .expect("run parent")
        .collect()
        .await;
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::TurnFinished { .. })));
    {
        let requests = requests.lock().expect("requests lock");
        let request = requests.first().expect("parent request");
        assert_eq!(request.provider.as_deref(), Some("ds"));
        assert_eq!(request.model.as_deref(), Some("chosen-model"));
        assert_eq!(request.options.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(request.options.extra["thinking"]["type"], "enabled");
    }
    let child = session
        .spawn_subagent(SubagentSpec::read("child"))
        .await
        .expect("spawn subagent");
    let result = child.wait().await.expect("child result");
    assert_eq!(result.output, "ok");
    let requests = requests.lock().expect("requests lock");
    let child_request = requests.last().expect("child request");
    assert_eq!(child_request.provider.as_deref(), Some("ds"));
    assert_eq!(child_request.model.as_deref(), Some("chosen-model"));
    assert_eq!(
        child_request.options.reasoning_effort.as_deref(),
        Some("high")
    );
}
