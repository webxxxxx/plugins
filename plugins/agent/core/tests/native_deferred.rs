use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, Core, CoreConfig, FinishReason, HostProvider, HostToolCatalog, ToolCatalog,
    ToolCatalogEntry, HostToolLoading, Message, ModelError, ModelEvent, ModelProvider, ModelRequest,
    ModelStream, SessionAccess, SessionOptions, SvcdPluginClient, ToolCall, ToolPermission, Usage,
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
        let step = self
            .steps
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Step::Text("SUMMARY".to_string()));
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

fn entry(name: &str) -> ToolCatalogEntry {
    ToolCatalogEntry::new(
        name,
        name.split_once('.').map(|(plugin, _)| plugin).unwrap_or(name),
        "host tool",
        json!({
            "type": "object",
            "properties": {"project": {"type": "string"}},
            "required": ["project"]
        }),
        ToolPermission::ReadOnly,
        vec![],
    )
}

fn client(calls: Arc<AtomicUsize>) -> Arc<SvcdPluginClient> {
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

fn is_summary_request(request: &ModelRequest) -> bool {
    request.messages.iter().any(|message| {
        message.role == agent_core::Role::User
            && message.content.starts_with("[[agent-core:summarize]]")
    })
}

fn leading_system_contents(request: &ModelRequest) -> Vec<&str> {
    request
        .messages
        .iter()
        .take_while(|message| message.role == agent_core::Role::System)
        .map(|message| message.content.as_str())
        .collect()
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
async fn native_deferred_tools_stay_stable_load_references_and_survive_compaction_and_resume() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let host_client = client(Arc::clone(&calls));
    let catalog = Arc::new(HostToolCatalog::new(
        vec![entry("webxui.list_pages"), entry("svcd.logs")],
        temp.path(),
    ));
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "search-1",
            "tools_search",
            json!({"query": "webxui"}).to_string(),
        )]),
        Step::Tool(vec![ToolCall::new(
            "direct-1",
            "webxui_list_pages",
            json!({"project": "p"}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let mut config = CoreConfig::new(provider.clone())
        .with_data_dir(temp.path().join("data"))
        .with_context_policy(
            agent_core::ContextPolicy::new(100_000).with_min_reclaim_tokens(0),
        )
        .with_host_tool_loading(HostToolLoading::Search);
    for tool in Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(
        catalog.clone(),
        Arc::clone(&host_client),
    ))]))
    .meta_tools()
    {
        config = config.with_tool(tool);
    }
    config = config.with_deferred_host_tools(catalog.clone().resident_tools(
        host_client,
        &["webxui.list_pages".to_string(), "svcd.logs".to_string()],
    ));
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    session.set_native_deferred_tools(true);
    let events: Vec<AgentEvent> = session
        .run("go")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    {
        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        let search_tool = requests[0]
            .tools
            .iter()
            .find(|tool| tool.name == "tools_search")
            .expect("meta tool");
        assert!(!search_tool.defer_loading);
        let deferred = requests[0]
            .tools
            .iter()
            .find(|tool| tool.name == "webxui_list_pages")
            .expect("deferred tool");
        assert!(deferred.defer_loading);
        assert_eq!(requests[1].tools, requests[0].tools);
        assert_eq!(requests[2].tools, requests[0].tools);
        let tool_result = requests[1]
            .messages
            .iter()
            .find(|message| {
                message.role == agent_core::Role::Tool
                    && message.tool_call_id.as_deref() == Some("search-1")
            })
            .expect("search result message");
        assert_eq!(tool_result.tool_references, vec!["webxui_list_pages"]);
        let call_content = tool_message_content(&requests[2], "direct-1");
        assert!(
            call_content.contains("ok:\"webxui.list_pages\""),
            "{call_content}"
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // 手动压缩后，已加载引用仍以隐藏 system tool_addition 保留在下一次请求里。
    let compact_events = session.compact_context().await.expect("compact");
    assert!(!compact_events.is_empty());
    {
        let requests = provider.requests.lock().unwrap();
        let summary_index = requests
            .iter()
            .position(is_summary_request)
            .expect("summary request");
        assert!(summary_index > 0);
        let summary = &requests[summary_index];
        let previous = &requests[summary_index - 1];
        let summary_leading = leading_system_contents(summary);
        let previous_leading = leading_system_contents(previous);
        assert_eq!(
            summary_leading, previous_leading,
            "摘要请求必须复用含 native deferred 说明的稳定前缀"
        );
        assert!(
            summary_leading
                .iter()
                    .any(|content| content.starts_with("内置与宿主工具使用原生延迟加载")),
            "摘要请求缺少 native deferred 说明：{summary_leading:?}"
        );
    }
    provider.push_text("after-compact");
    let events: Vec<AgentEvent> = session
        .run("continue")
        .await
        .expect("run after compact")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    let last = requests.last().expect("post-compact request");
    assert!(last.messages.iter().any(|message| {
        message
            .tool_references
            .iter()
            .any(|reference| reference == "webxui_list_pages")
    }));
    drop(requests);
    let session_id = session.id();
    drop(session);
    drop(core);

    // 会话恢复后历史引用仍在，继续请求可重新得到 tool_addition。
    let provider = Arc::new(StepProvider::new(vec![Step::Text("resumed".to_string())]));
    let mut config = CoreConfig::new(provider.clone())
        .with_data_dir(temp.path().join("data"))
        .with_host_tool_loading(HostToolLoading::Search);
    let catalog = Arc::new(HostToolCatalog::new(
        vec![entry("webxui.list_pages")],
        temp.path(),
    ));
    let host_client = client(Arc::new(AtomicUsize::new(0)));
    for tool in Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(
        catalog.clone(),
        Arc::clone(&host_client),
    ))]))
    .meta_tools()
    {
        config = config.with_tool(tool);
    }
    config = config.with_deferred_host_tools(catalog.resident_tools(
        host_client,
        &["webxui.list_pages".to_string()],
    ));
    let core = Core::new(config);
    let session = core
        .resume_session(session_id)
        .await
        .expect("resume session");
    session.set_native_deferred_tools(true);
    let _events: Vec<AgentEvent> = session
        .run("resumed")
        .await
        .expect("run resumed")
        .collect()
        .await;
    let requests = provider.requests.lock().unwrap();
    assert!(requests[0].messages.iter().any(|message| {
        message
            .tool_references
            .iter()
            .any(|reference| reference == "webxui_list_pages")
    }));
    assert!(requests[0]
        .tools
        .iter()
        .find(|tool| tool.name == "webxui_list_pages")
        .is_some_and(|tool| tool.defer_loading));
}

#[tokio::test]
async fn builtin_tools_defer_and_load_through_the_unified_catalog() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("hello.txt"), "HELLO_BUILTIN").expect("write fixture");
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "search-read",
            "tools_search",
            json!({"query": "read_file"}).to_string(),
        )]),
        Step::Tool(vec![ToolCall::new(
            "direct-read",
            "read_file",
            json!({"path": "hello.txt"}).to_string(),
        )]),
        Step::Tool(vec![ToolCall::new(
            "proxy-read",
            "tools_call",
            json!({"name": "read_file", "arguments": {"path": "hello.txt"}}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let config = CoreConfig::new(provider.clone())
        .with_data_dir(temp.path().join("data"))
        .with_host_tool_loading(HostToolLoading::Search)
        .with_tool_catalog(Arc::new(ToolCatalog::new(Vec::new())));
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    session.set_native_deferred_tools(true);
    let events: Vec<AgentEvent> = session
        .run("read the fixture")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    let read_spec = requests[0]
        .tools
        .iter()
        .find(|tool| tool.name == "read_file")
        .expect("builtin tool spec");
    assert!(read_spec.defer_loading);
    let search_spec = requests[0]
        .tools
        .iter()
        .find(|tool| tool.name == "tools_search")
        .expect("resident search tool");
    assert!(!search_spec.defer_loading);
    let leading = leading_system_contents(&requests[0]);
    assert!(leading.iter().any(|content| content.starts_with("[内置工具目录]")));
    assert!(leading
        .iter()
        .any(|content| content.contains("- read_file:")));
    let search_result = requests[1]
        .messages
        .iter()
        .find(|message| {
            message.role == agent_core::Role::Tool
                && message.tool_call_id.as_deref() == Some("search-read")
        })
        .expect("search result");
    assert!(search_result
        .tool_references
        .iter()
        .any(|reference| reference == "read_file"));
    assert!(search_result.content.contains("\"source\":\"builtin\""));
    assert!(tool_message_content(&requests[2], "direct-read").contains("HELLO_BUILTIN"));
    assert!(tool_message_content(&requests[3], "proxy-read").contains("HELLO_BUILTIN"));
}

#[tokio::test]
async fn tool_reference_limit_falls_back_to_tools_call() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let host_client = client(Arc::clone(&calls));
    let entries: Vec<ToolCatalogEntry> = (0..10)
        .map(|index| entry(&format!("bulk.tool_{index}")))
        .collect();
    let catalog = Arc::new(HostToolCatalog::new(entries, temp.path()));
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "search-all",
            "tools_search",
            json!({"query": "bulk", "limit": 10}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let mut config = CoreConfig::new(provider.clone())
        .with_data_dir(temp.path().join("data"))
        .with_host_tool_loading(HostToolLoading::Search);
    for tool in Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(
        catalog.clone(),
        Arc::clone(&host_client),
    ))]))
    .meta_tools()
    {
        config = config.with_tool(tool);
    }
    let names: Vec<String> = catalog
        .entries()
        .iter()
        .map(|entry| entry.name.clone())
        .collect();
    config = config.with_deferred_host_tools(catalog.resident_tools(host_client, &names));
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    session.set_native_deferred_tools(true);
    let _events: Vec<AgentEvent> = session
        .run("search many")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = provider.requests.lock().unwrap();
    let result_message = requests[1]
        .messages
        .iter()
        .find(|message| {
            message.role == agent_core::Role::Tool
                && message.tool_call_id.as_deref() == Some("search-all")
        })
        .expect("search result");
    assert_eq!(result_message.tool_references.len(), 8);
    assert!(result_message.content.contains("tools_call"));
    let tool_result: serde_json::Value =
        serde_json::from_str(&result_message.content).expect("search json");
    assert!(tool_result["hint"].as_str().unwrap().contains("tools_call"));
}

#[tokio::test]
async fn builtin_tools_use_catalog_search_and_tools_call_without_native_deferred() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("hello.txt"), "HELLO_CATALOG").expect("write fixture");
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "search-read",
            "tools_search",
            json!({"query": "read_file"}).to_string(),
        )]),
        Step::Tool(vec![ToolCall::new(
            "proxy-read",
            "tools_call",
            json!({"name": "read_file", "arguments": {"path": "hello.txt"}}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let config = CoreConfig::new(provider.clone())
        .with_data_dir(temp.path().join("data"))
        .with_host_tool_loading(HostToolLoading::Search)
        .with_tool_catalog(Arc::new(ToolCatalog::new(Vec::new())));
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("read fixture")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(!requests[0].tools.iter().any(|tool| tool.name == "read_file"));
    assert!(requests[0].tools.iter().any(|tool| tool.name == "tools_search"));
    assert!(requests[0].tools.iter().any(|tool| tool.name == "tools_call"));
    let leading = leading_system_contents(&requests[0]);
    assert!(leading
        .iter()
        .any(|content| content.starts_with("[内置工具目录]")));
    let search_result = requests[1]
        .messages
        .iter()
        .find(|message| {
            message.role == agent_core::Role::Tool
                && message.tool_call_id.as_deref() == Some("search-read")
        })
        .expect("search result");
    assert!(search_result.content.contains("\"source\":\"builtin\""));
    assert!(tool_message_content(&requests[2], "proxy-read").contains("HELLO_CATALOG"));
}

#[tokio::test]
async fn resident_builtin_tools_stay_in_top_level_when_others_are_deferred() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("hello.txt"), "HELLO_RESIDENT").expect("write fixture");
    let provider = Arc::new(StepProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "read-resident",
            "read_file",
            json!({"path": "hello.txt"}).to_string(),
        )]),
        Step::Text("done".to_string()),
    ]));
    let config = CoreConfig::new(provider.clone())
        .with_data_dir(temp.path().join("data"))
        .with_host_tool_loading(HostToolLoading::Search)
        .with_tool_catalog(Arc::new(ToolCatalog::new(Vec::new())))
        .with_resident_builtin_tools(vec!["read_file".to_string(), "grep".to_string()]);
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("read fixture")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = provider.requests.lock().unwrap();
    let read = requests[0]
        .tools
        .iter()
        .find(|tool| tool.name == "read_file")
        .expect("resident read_file");
    assert!(!read.defer_loading);
    let grep = requests[0]
        .tools
        .iter()
        .find(|tool| tool.name == "grep")
        .expect("resident grep");
    assert!(!grep.defer_loading);
    assert!(!requests[0].tools.iter().any(|tool| tool.name == "exec"));
    assert!(tool_message_content(&requests[1], "read-resident").contains("HELLO_RESIDENT"));
}
