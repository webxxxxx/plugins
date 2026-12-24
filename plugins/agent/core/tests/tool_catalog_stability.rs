use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, Core, CoreConfig, FinishReason, HostProvider, HostToolCatalog, ToolCatalog,
    ToolCatalogEntry, Message, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream,
    SessionAccess, SessionOptions, SvcdPluginClient, ToolCall, ToolPermission, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

enum Step {
    Tool(Vec<ToolCall>),
    Text(String),
}

struct StepProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    steps: Mutex<VecDeque<Step>>,
}

impl StepProvider {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            steps: Mutex::new(steps.into()),
        }
    }
}

#[async_trait]
impl ModelProvider for StepProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().unwrap().push(request);
        let step = self.steps.lock().unwrap().pop_front().expect("provider step");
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

fn entry(name: &str, description: &str) -> ToolCatalogEntry {
    ToolCatalogEntry::new(
        name,
        name.split_once('.').map(|(plugin, _)| plugin).unwrap_or(name),
        description,
        json!({
            "type": "object",
            "properties": {"project": {"type": "string"}},
            "required": ["project"]
        }),
        ToolPermission::ReadOnly,
        vec![],
    )
}

async fn run_turn(session: &agent_core::Session, prompt: &str) -> Vec<AgentEvent> {
    session
        .run(prompt)
        .await
        .expect("run turn")
        .collect()
        .await
}

fn tool_names(request: &ModelRequest) -> Vec<String> {
    request.tools.iter().map(|tool| tool.name.clone()).collect()
}

fn tool_message_content(request: &ModelRequest, id: &str) -> String {
    request
        .messages
        .iter()
        .find(|message| {
            message.role == agent_core::Role::Tool
                && message.tool_call_id.as_deref() == Some(id)
        })
        .map(|message| message.content.clone())
        .unwrap_or_default()
}

#[tokio::test]
async fn host_tool_search_keeps_model_tool_catalog_stable() {
    let temp = tempfile::tempdir().expect("tempdir");
    let host_calls = Arc::new(AtomicUsize::new(0));
    let host_counter = Arc::clone(&host_calls);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, _arguments| {
            assert_eq!(service, "webxui");
            assert_eq!(capability, "list_pages");
            host_counter.fetch_add(1, Ordering::SeqCst);
            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": format!("ok:\"{service}.{capability}\"")
                }],
                "isError": false
            }))
        },
    ));
    let catalog = HostToolCatalog::new(
        vec![
            entry("webxui.list_pages", "List webxui pages"),
            entry("svcd.logs", "Read agent logs"),
        ],
        temp.path(),
    );
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "search-1",
            "tools_search",
            json!({"query": "webxui pages"}).to_string(),
        )]),
        Step::Tool(vec![ToolCall::new(
            "call-1",
            "tools_call",
            json!({
                "name": "webxui.list_pages",
                "arguments": {"project": "p"}
            })
            .to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let mut config = CoreConfig::new(provider.clone()).with_data_dir(temp.path().join("data"));
    for tool in Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(
        Arc::new(catalog),
        Arc::clone(&client),
    ))]))
    .meta_tools()
    {
        config = config.with_tool(tool);
    }
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events = run_turn(&session, "hello").await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));

    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let first = tool_names(&requests[0]);
    assert!(first.contains(&"tools_search".to_string()));
    assert!(first.contains(&"tools_call".to_string()));
    assert!(!first.contains(&"webxui_list_pages".to_string()));
    assert_eq!(tool_names(&requests[1]), first);
    assert_eq!(tool_names(&requests[2]), first);

    let search_content: Value =
        serde_json::from_str(&tool_message_content(&requests[1], "search-1"))
            .expect("search result json");
    assert_eq!(search_content["tools"][0]["name"], "webxui.list_pages");
    assert_eq!(
        search_content["tools"][0]["input_schema"]["required"],
        json!(["project"])
    );
    assert!(search_content["tools"][0].get("activation").is_none());
    assert!(search_content.get("activation").is_none());
    assert!(search_content.get("activated").is_none());
    let hint = search_content["hint"].as_str().expect("search hint");
    assert!(hint.contains("input_schema"));
    assert!(hint.contains("tools_call"));
    assert!(!hint.contains("已激活"));

    let call_content = tool_message_content(&requests[2], "call-1");
    assert!(
        call_content.contains("ok:\"webxui.list_pages\""),
        "tools_call must execute through host mcp.call: {call_content}"
    );
    assert_eq!(host_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn host_tool_search_keeps_schema_within_budget_and_can_still_call() {
    let temp = tempfile::tempdir().expect("tempdir");
    let host_calls = Arc::new(AtomicUsize::new(0));
    let host_counter = Arc::clone(&host_calls);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, _arguments| {
            host_counter.fetch_add(1, Ordering::SeqCst);
            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": format!("ok:\"{service}.{capability}\"")
                }],
                "isError": false
            }))
        },
    ));
    let mut schema = json!({"type": "object", "properties": {}, "required": []});
    for index in 0..120 {
        schema["properties"][format!("field_{index}")] = json!({
            "type": "string",
            "description": "x".repeat(120)
        });
    }
    let catalog = HostToolCatalog::new(
        vec![ToolCatalogEntry::new(
            "huge.tool",
            "huge",
            "带大 schema 的工具",
            schema,
            ToolPermission::ReadOnly,
            vec![],
        )],
        temp.path(),
    );
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "search-1",
            "tools_search",
            json!({"query": "huge"}).to_string(),
        )]),
        Step::Tool(vec![ToolCall::new(
            "call-1",
            "tools_call",
            json!({"name": "huge.tool", "arguments": {}}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let mut config = CoreConfig::new(provider.clone()).with_data_dir(temp.path().join("data"));
    for tool in Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(
        Arc::new(catalog),
        Arc::clone(&client),
    ))]))
    .meta_tools()
    {
        config = config.with_tool(tool);
    }
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events = run_turn(&session, "hello").await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let content = tool_message_content(&requests[1], "search-1");
    assert!(content.len() <= 16 * 1024, "search output bytes: {}", content.len());
    let search_content: Value = serde_json::from_str(&content).expect("search result json");
    assert!(search_content["tools"][0].get("input_schema").is_none());
    assert_eq!(search_content["tools"][0]["input_schema_omitted"], true);
    let hint = search_content["hint"].as_str().expect("search hint");
    assert!(hint.contains("tools_describe"));
    assert!(hint.contains("tools_call"));
    let call_content = tool_message_content(&requests[2], "call-1");
    assert!(call_content.contains("ok:\"huge.tool\""), "{call_content}");
    assert_eq!(host_calls.load(Ordering::SeqCst), 1);
}
