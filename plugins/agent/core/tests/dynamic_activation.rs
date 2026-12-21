use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, Core, CoreConfig, FinishReason, HostToolCatalog, HostToolEntry, Message, ModelError,
    ModelEvent, ModelProvider, ModelRequest, ModelStream, SessionAccess, SessionOptions,
    SvcdPluginClient, ToolCall, ToolPermission, Usage,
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

    fn push_text(&self, text: &str) {
        self.steps
            .lock()
            .unwrap()
            .push_back(Step::Text(text.to_string()));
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

fn entry(name: &str, description: &str) -> HostToolEntry {
    HostToolEntry::new(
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

fn tool_names(request: &ModelRequest) -> Vec<&str> {
    request.tools.iter().map(|tool| tool.name.as_str()).collect()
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
async fn search_activates_tool_for_next_step_and_stays_session_local() {
    let temp = tempfile::tempdir().expect("tempdir");
    let host_calls = Arc::new(AtomicUsize::new(0));
    let host_counter = Arc::clone(&host_calls);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, arguments| {
            assert_eq!(service, "mcp");
            assert_eq!(capability, "call");
            host_counter.fetch_add(1, Ordering::SeqCst);
            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": format!("ok:{}", arguments["tool"])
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
            "host_tools_search",
            json!({"query": "webxui pages"}).to_string(),
        )]),
        Step::Tool(vec![ToolCall::new(
            "direct-1",
            "webxui_list_pages",
            json!({"project": "p"}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let mut config = CoreConfig::new(provider.clone())
        .with_host_tool_dynamic_activation(true)
        .with_data_dir(temp.path().join("data"));
    for tool in Arc::new(catalog).meta_tools(Arc::clone(&client)) {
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
    assert!(first.contains(&"host_tools_search"));
    assert!(!first.contains(&"webxui_list_pages"));
    let second = tool_names(&requests[1]);
    assert!(
        second.contains(&"webxui_list_pages"),
        "activated tool must be in the next model step: {second:?}"
    );
    let activated_spec = requests[1]
        .tools
        .iter()
        .find(|tool| tool.name == "webxui_list_pages")
        .expect("activated spec");
    assert!(activated_spec
        .parameters
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|properties| properties.contains_key("project")));
    let search_content: Value =
        serde_json::from_str(&tool_message_content(&requests[1], "search-1"))
            .expect("search result json");
    assert_eq!(search_content["tools"][0]["activated"], true);
    assert_eq!(
        search_content["activation"]["activated"],
        json!(["webxui_list_pages"])
    );
    assert!(search_content["hint"]
        .as_str()
        .unwrap()
        .contains("已激活"));
    let direct_content = tool_message_content(&requests[2], "direct-1");
    assert!(
        direct_content.contains("ok:\"webxui.list_pages\""),
        "direct tool call must execute through host mcp.call: {direct_content}"
    );
    assert_eq!(host_calls.load(Ordering::SeqCst), 1);
    drop(requests);

    // 第二个会话看不到第一个会话激活的工具。
    let other = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("other session");
    provider.push_text("other");
    let _events = run_turn(&other, "other").await;
    let other_request = provider.requests.lock().unwrap().last().cloned().unwrap();
    assert!(!tool_names(&other_request).contains(&"webxui_list_pages"));

    // 清理后同一会话的下一轮不再暴露动态工具。
    session.clear_activated_tools();
    provider.push_text("cleared");
    let _events = run_turn(&session, "cleared").await;
    let cleared_request = provider.requests.lock().unwrap().last().cloned().unwrap();
    assert!(!tool_names(&cleared_request).contains(&"webxui_list_pages"));
}

#[tokio::test]
async fn activation_is_bounded_to_eight_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let entries: Vec<HostToolEntry> = (0..10)
        .map(|index| entry(&format!("bulk.tool_{index}"), "bulk read tool"))
        .collect();
    let catalog = HostToolCatalog::new(entries, temp.path());
    let client = Arc::new(SvcdPluginClient::new());
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "search-all",
            "host_tools_search",
            json!({"query": "bulk", "limit": 10}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let mut config = CoreConfig::new(provider.clone())
        .with_host_tool_dynamic_activation(true)
        .with_data_dir(temp.path().join("data"));
    for tool in Arc::new(catalog).meta_tools(client) {
        config = config.with_tool(tool);
    }
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("session");
    let _events = run_turn(&session, "activate many").await;
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let search_content: Value =
        serde_json::from_str(&tool_message_content(&requests[1], "search-all"))
            .expect("search json");
    assert_eq!(search_content["activation"]["limit_reached"], true);
    let activated = search_content["activation"]["activated"]
        .as_array()
        .expect("activated array");
    assert_eq!(activated.len(), 8);
    let activated_tool_count = requests[1]
        .tools
        .iter()
        .filter(|tool| tool.name.starts_with("bulk_tool_"))
        .count();
    assert_eq!(activated_tool_count, 8);
    let tools = search_content["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 10);
    let activated_marks = tools
        .iter()
        .filter(|tool| tool["activated"] == true)
        .count();
    assert_eq!(activated_marks, 8);
}
