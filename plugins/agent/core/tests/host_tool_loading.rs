use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, ContextPolicy, Core, CoreConfig, FinishReason, HostProvider, HostToolCatalog,
    ToolCatalog, ToolCatalogEntry, HostToolLoading, Message, ModelError, ModelEvent, ModelProvider,
    ModelRequest, ModelStream, SessionAccess, SessionOptions, SvcdPluginClient, ToolCall,
    ToolPermission, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::json;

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
        self.steps.lock().unwrap().push_back(Step::Text(text.to_string()));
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

fn host_client(calls: Arc<AtomicUsize>) -> Arc<SvcdPluginClient> {
    Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, _arguments| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": format!("ok:\"{service}.{capability}\"")
                }],
                "isError": false
            }))
        },
    ))
}

fn catalog(temp: &tempfile::TempDir, entries: Vec<ToolCatalogEntry>) -> Arc<HostToolCatalog> {
    Arc::new(HostToolCatalog::new(entries, temp.path()))
}

fn meta_tools(catalog: Arc<HostToolCatalog>, client: Arc<SvcdPluginClient>) -> Vec<Arc<dyn agent_core::Tool>> {
    Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(
        catalog, client,
    ))]))
    .meta_tools()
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

async fn open_loading_session(
    temp: &tempfile::TempDir,
    catalog: Arc<HostToolCatalog>,
    client: Arc<SvcdPluginClient>,
    provider: Arc<StepProvider>,
    loading: HostToolLoading,
    context_window: u64,
) -> (Core, agent_core::Session) {
    let tool_catalog = Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(
        catalog.clone(),
        Arc::clone(&client),
    ))]));
    let mut config = CoreConfig::new(provider)
        .with_data_dir(temp.path().join("data"))
        .with_context_policy(ContextPolicy::new(context_window))
        .with_host_tool_loading(loading)
        .with_tool_catalog(Arc::clone(&tool_catalog));
    let deferred_names: Vec<String> = catalog
        .entries()
        .iter()
        .map(|entry| entry.name.clone())
        .collect();
    let deferred = catalog
        .clone()
        .resident_tools(Arc::clone(&client), &deferred_names);
    for tool in tool_catalog.meta_tools() {
        config = config.with_tool(tool);
    }
    config = config.with_deferred_host_tools(deferred);
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    (core, session)
}

#[tokio::test]
async fn upfront_mode_exposes_deferred_tools_and_direct_call_works() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let client = host_client(Arc::clone(&calls));
    let catalog = catalog(
        &temp,
        vec![
            entry("webxui.list_pages", "List webxui pages"),
            entry("svcd.logs", "Read agent logs"),
        ],
    );
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "direct-1",
            "webxui_list_pages",
            json!({"project": "p"}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let (_core, session) = open_loading_session(
        &temp,
        catalog,
        client,
        Arc::clone(&provider),
        HostToolLoading::Upfront,
        100_000,
    )
    .await;
    let events = run_turn(&session, "list pages").await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let first = tool_names(&requests[0]);
    assert!(first.contains(&"webxui_list_pages".to_string()));
    assert!(first.contains(&"svcd_logs".to_string()));
    assert_eq!(tool_names(&requests[1]), first);
    let content = tool_message_content(&requests[1], "direct-1");
    assert!(content.contains("ok:\"webxui.list_pages\""), "{content}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn search_mode_keeps_top_level_tools_stable_and_uses_meta_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let client = host_client(Arc::clone(&calls));
    let catalog = catalog(&temp, vec![entry("webxui.list_pages", "List webxui pages")]);
    let provider = Arc::new(StepProvider::new(vec![Step::Text("one".to_string())]));
    let (core, session) = open_loading_session(
        &temp,
        catalog,
        client,
        Arc::clone(&provider),
        HostToolLoading::Search,
        100_000,
    )
    .await;
    let _ = run_turn(&session, "first").await;
    provider.push_text("two");
    let _ = run_turn(&session, "second").await;
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let first = tool_names(&requests[0]);
    assert!(first.contains(&"tools_search".to_string()));
    assert!(first.contains(&"tools_describe".to_string()));
    assert!(first.contains(&"tools_call".to_string()));
    assert!(!first.contains(&"webxui_list_pages".to_string()));
    assert_eq!(tool_names(&requests[1]), first);
    drop(requests);
    drop(session);
    drop(core);
}

#[tokio::test]
async fn search_mode_direct_canonical_host_tool_name_resolves_through_tools_call() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let client = host_client(Arc::clone(&calls));
    let catalog = catalog(&temp, vec![entry("webxui.list_pages", "List webxui pages")]);
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "canonical-direct",
            "webxui.list_pages",
            json!({"project": "p"}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let (_core, session) = open_loading_session(
        &temp,
        catalog,
        client,
        Arc::clone(&provider),
        HostToolLoading::Search,
        100_000,
    )
    .await;
    let events = run_turn(&session, "list pages").await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    let content = tool_message_content(&requests[1], "canonical-direct");
    assert!(content.contains("ok:\"webxui.list_pages\""), "{content}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn search_mode_batch_canonical_host_tool_name_resolves_through_tools_call() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let client = host_client(Arc::clone(&calls));
    let catalog = catalog(&temp, vec![entry("webxui.list_pages", "List webxui pages")]);
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "canonical-batch",
            "batch",
            json!({"calls": [
                {"name": "webxui.list_pages", "arguments": {"project": "p"}}
            ]})
            .to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let (_core, session) = open_loading_session(
        &temp,
        catalog,
        client,
        Arc::clone(&provider),
        HostToolLoading::Search,
        100_000,
    )
    .await;
    let events = run_turn(&session, "batch list pages").await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    let content = tool_message_content(&requests[1], "canonical-batch");
    let value: serde_json::Value = serde_json::from_str(&content).expect("batch json");
    assert_eq!(value["calls"][0]["name"], json!("webxui.list_pages"));
    assert_eq!(value["calls"][0]["ok"], json!(true), "{value}");
    assert!(
        value["calls"][0]["content"]
            .as_str()
            .is_some_and(|text| text.contains("ok:\"webxui.list_pages\"")),
        "{value}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn auto_threshold_is_sticky_within_a_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let catalog = catalog(&temp, vec![entry("webxui.list_pages", "List webxui pages")]);

    // 大窗口：可延迟工具远低于 10%，首次解析为 upfront。
    let provider = Arc::new(StepProvider::new(vec![Step::Text("one".to_string())]));
    let (core, session) = open_loading_session(
        &temp,
        Arc::clone(&catalog),
        host_client(Arc::clone(&calls)),
        Arc::clone(&provider),
        HostToolLoading::Auto { percent: 10 },
        1_000_000,
    )
    .await;
    let _ = run_turn(&session, "first").await;
    let first = tool_names(&provider.requests.lock().unwrap()[0]);
    assert!(first.contains(&"webxui_list_pages".to_string()));

    // 会话内把上下文窗口缩小到阈值以下，加载结果必须保持首次解析的 upfront。
    session.set_context_policy(ContextPolicy::new(10));
    provider.push_text("two");
    let _ = run_turn(&session, "second").await;
    let requests = provider.requests.lock().unwrap();
    assert!(tool_names(&requests[1]).contains(&"webxui_list_pages".to_string()));
    assert_eq!(tool_names(&requests[1]), first);
    drop(requests);
    drop(session);
    drop(core);

    // 小窗口的新会话：达到阈值，使用搜索元工具。
    let provider = Arc::new(StepProvider::new(vec![Step::Text("small".to_string())]));
    let (_core, session) = open_loading_session(
        &temp,
        catalog,
        host_client(calls),
        Arc::clone(&provider),
        HostToolLoading::Auto { percent: 10 },
        10,
    )
    .await;
    let _ = run_turn(&session, "small").await;
    let names = tool_names(&provider.requests.lock().unwrap()[0]);
    assert!(!names.contains(&"webxui_list_pages".to_string()));
    assert!(names.contains(&"tools_search".to_string()));
}

#[tokio::test]
async fn resident_tools_remain_directly_callable_in_search_mode() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let client = host_client(Arc::clone(&calls));
    let catalog = catalog(&temp, vec![entry("webxui.list_pages", "List webxui pages")]);
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "resident-1",
            "webxui_list_pages",
            json!({"project": "p"}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let mut config = CoreConfig::new(provider.clone())
        .with_data_dir(temp.path().join("data"))
        .with_host_tool_loading(HostToolLoading::Search);
    for tool in catalog
        .clone()
        .resident_tools(Arc::clone(&client), &["webxui.list_pages".to_string()])
    {
        config = config.with_tool(tool);
    }
    for tool in meta_tools(catalog.clone(), Arc::clone(&client)) {
        config = config.with_tool(tool);
    }
    config = config.with_deferred_host_tools(catalog.clone().resident_tools(
        client,
        &["webxui.list_pages".to_string()],
    ));
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events = run_turn(&session, "resident").await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    let first = tool_names(&requests[0]);
    assert!(first.contains(&"webxui_list_pages".to_string()));
    assert!(first.contains(&"tools_search".to_string()));
    let content = tool_message_content(&requests[1], "resident-1");
    assert!(content.contains("ok:\"webxui.list_pages\""), "{content}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn top_level_tools_stay_stable_across_compaction_in_meta_mode() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let client = host_client(Arc::clone(&calls));
    let catalog = catalog(&temp, vec![entry("webxui.list_pages", "List pages")]);
    let provider = Arc::new(StepProvider::new(vec![Step::Text("one".to_string())]));
    let mut config = CoreConfig::new(provider.clone())
        .with_data_dir(temp.path().join("data"))
        .with_context_policy(ContextPolicy::new(100_000).with_min_reclaim_tokens(0))
        .with_host_tool_loading(HostToolLoading::Search);
    for tool in meta_tools(catalog.clone(), client) {
        config = config.with_tool(tool);
    }
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _ = run_turn(&session, "first").await;
    let _ = session.compact_context().await.expect("compact");
    provider.push_text("after");
    let _ = run_turn(&session, "second").await;
    let requests = provider.requests.lock().unwrap();
    let first = tool_names(&requests[0]);
    assert!(first.contains(&"tools_search".to_string()));
    assert!(requests.iter().all(|request| tool_names(request) == first));
    assert!(requests.len() >= 2);
}
