use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    AgentEvent, CancelToken, Core, CoreConfig, FinishReason, JobManager, McpProvider,
    McpServerBinding, McpServerInfo, Message, ModelError, ModelEvent, ModelProvider, ModelRequest,
    ModelStream, PluginError, SessionAccess, SessionId, SessionOptions, SvcdPluginClient, Tool,
    ToolCatalog, ToolContext, ToolError, ToolOutput, ToolPermission, ToolProvider, ToolSource,
    ToolSourceStatus, ToolSpec, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

#[derive(Default)]
struct HostState {
    calls: Mutex<Vec<(String, String, Value)>>,
    prefetch_starts: AtomicUsize,
    fail_next_prefetch: AtomicBool,
    hang_next_prefetch: AtomicBool,
}

fn host_client(state: Arc<HostState>) -> Arc<SvcdPluginClient> {
    Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, arguments| {
            state
                .calls
                .lock()
                .expect("calls lock")
                .push((service.to_string(), capability.to_string(), arguments.clone()));
            match (service, capability) {
                ("svcd", "job_start") => {
                    if arguments["capability"] == "tools" {
                        let number = state.prefetch_starts.fetch_add(1, Ordering::SeqCst) + 1;
                        let id = if state.fail_next_prefetch.swap(false, Ordering::SeqCst) {
                            format!("prefetch-fail-{number}")
                        } else if state.hang_next_prefetch.swap(false, Ordering::SeqCst) {
                            format!("prefetch-hang-{number}")
                        } else {
                            format!("prefetch-{number}")
                        };
                        Ok(json!({"id": id, "state": "running"}))
                    } else if arguments["capability"] == "call" {
                        Ok(json!({"id": "call-1", "state": "completed", "result": "ok"}))
                    } else {
                        Err(PluginError::Failed(format!(
                            "unexpected job capability: {arguments}"
                        )))
                    }
                }
                ("svcd", "job_cancel") => {
                    Ok(json!({"id": arguments["id"], "state": "cancelled"}))
                }
                ("svcd", "job_wait") => {
                    let id = arguments["id"].as_str().unwrap_or_default().to_string();
                    if id.starts_with("prefetch-fail-") {
                        return Ok(json!({
                            "id": id,
                            "state": "failed",
                            "failure": {"class": "timeout", "detail": "prefetch timed out"}
                        }));
                    }
                    if id.starts_with("prefetch-hang-") {
                        std::thread::sleep(Duration::from_millis(20));
                        return Ok(json!({"id": id, "state": "running"}));
                    }
                    let number = id
                        .strip_prefix("prefetch-")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(1);
                    let tools = if number >= 2 {
                        json!([
                            {"name": "echo", "description": "echo", "inputSchema": {"type": "object"}},
                            {"name": "read_echo", "description": "read echo", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": true}},
                            {"name": "write_echo", "description": "write echo", "inputSchema": {"type": "object"}},
                            {"name": "echo_two", "description": "echo two", "inputSchema": {"type": "object"}},
                            {"name": "blocked", "description": "blocked", "inputSchema": {"type": "object"}}
                        ])
                    } else {
                        json!([
                            {"name": "echo", "description": "echo", "inputSchema": {"type": "object"}},
                            {"name": "read_echo", "description": "read echo", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": true}},
                            {"name": "write_echo", "description": "write echo", "inputSchema": {"type": "object"}},
                            {"name": "blocked", "description": "blocked", "inputSchema": {"type": "object"}}
                        ])
                    };
                    Ok(json!({"id": id, "state": "completed", "result": {"tools": tools}}))
                }
                other => Err(PluginError::Failed(format!("unexpected call: {other:?}"))),
            }
        },
    ))
}

fn binding(workspace: &Path, top_level: bool, cache_ttl: Duration) -> McpServerBinding {
    let allowed = ["read_echo", "write_echo", "echo", "echo_two"];
    McpServerBinding {
        server: "demo".to_string(),
        workspaces: vec![workspace.to_path_buf()],
        top_level,
        timeout_ms: Some(1234),
        cache_ttl,
        allows_tool: Arc::new(move |name| allowed.contains(&name)),
    }
}

fn context(workspace: &Path, read_only: bool) -> ToolContext {
    ToolContext {
        workspace: workspace.to_path_buf(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: Some(SessionId::from(1)),
        full_access: false,
        read_only,
        spill: None,
        spill_preview_head_chars: 4_096,
        spill_preview_tail_chars: 1_024,
        notes_path: None,
        notes_max_chars: 32_768,
    }
}

async fn wait_until(
    provider: &McpProvider,
    workspace: &Path,
    predicate: impl Fn(&McpProvider) -> bool,
) {
    for _ in 0..100 {
        if predicate(provider) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let statuses = provider.statuses(&context(workspace, false));
    panic!("provider did not settle; statuses={statuses:?}");
}

#[tokio::test]
async fn prefetch_builds_filtered_project_index_through_internal_job() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let other = tempfile::tempdir().expect("other tempdir");
    let state = Arc::new(HostState::default());
    let client = host_client(Arc::clone(&state));
    let provider = McpProvider::new(
        client,
        Arc::new(JobManager::default()),
        Duration::from_millis(7_000),
        true,
        vec![binding(&workspace, true, Duration::from_secs(300))],
        Some(tokio::runtime::Handle::current()),
    );
    assert!(provider.entries().is_empty());
    assert_eq!(
        provider.statuses(&context(&workspace, false))[0].state,
        "missing"
    );

    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        provider
            .statuses(&context(&workspace, false))
            .iter()
            .all(|status| status.state == "ready")
    })
    .await;

    let entries = provider.entries();
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "mcp__demo__echo",
            "mcp__demo__read_echo",
            "mcp__demo__write_echo"
        ]
    );
    assert!(entries
        .iter()
        .all(|entry| entry.remote_name.as_deref() != Some("blocked")));
    let read = entries
        .iter()
        .find(|entry| entry.name == "mcp__demo__read_echo")
        .expect("read entry");
    assert_eq!(read.permission, ToolPermission::ReadOnly);
    assert_eq!(read.remote_name.as_deref(), Some("read_echo"));

    let calls = state.calls.lock().expect("calls lock");
    let start = calls
        .iter()
        .find(|(service, capability, arguments)| {
            service == "svcd" && capability == "job_start" && arguments["capability"] == "tools"
        })
        .expect("prefetch job start");
    assert_eq!(start.2["service"], "mcp");
    assert_eq!(start.2["purpose"], "mcp-index-prefetch");
    assert_eq!(start.2["arguments"]["server"], "demo");
    assert_eq!(start.2["timeout_ms"], 1234);
    drop(calls);

    assert!(provider.top_level_tools(other.path(), false).is_empty());
    assert!(!provider.allows(&entries[0], &context(other.path(), false)));
    let all_top = provider.top_level_tools(&workspace, false);
    assert_eq!(all_top.len(), 3);
    let read_only_top = provider.top_level_tools(&workspace, true);
    let read_only_names: Vec<String> = read_only_top.iter().map(|tool| tool.spec().name).collect();
    assert_eq!(read_only_names, vec!["mcp__demo__read_echo"]);
}

#[tokio::test]
async fn snapshot_exposes_server_metadata_raw_tools_and_states() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let state = Arc::new(HostState::default());
    let client = host_client(Arc::clone(&state));
    let provider = McpProvider::new(
        client,
        Arc::new(JobManager::default()),
        Duration::from_millis(7_000),
        false,
        vec![binding(&workspace, false, Duration::from_secs(300))],
        Some(tokio::runtime::Handle::current()),
    )
    .with_servers(
        vec![
            McpServerInfo {
                name: "demo".to_string(),
                transport: Some(json!("http")),
                timeout_ms: Some(1234),
            },
            McpServerInfo {
                name: "unassigned".to_string(),
                transport: Some(json!("stdio")),
                timeout_ms: None,
            },
        ],
        None,
    );
    assert_eq!(provider.server_error(), None);
    let before = provider.snapshot();
    assert_eq!(before.len(), 2);
    assert_eq!(before[0].state, "missing");
    assert!(before[0].raw_tools.is_empty());
    assert_eq!(before[1].state, "unassigned");

    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        provider.entries().len() == 3
    })
    .await;
    let after = provider.snapshot();
    assert_eq!(after[0].name, "demo");
    assert_eq!(after[0].transport, Some(json!("http")));
    assert_eq!(after[0].timeout_ms, Some(1234));
    assert_eq!(after[0].state, "ready");
    assert_eq!(provider.entries().len(), 3);
    assert_eq!(after[0].raw_tools.len(), 4);
    assert!(after[0].raw_tools.iter().any(|tool| tool.name == "blocked"));
    assert_eq!(after[1].state, "unassigned");
    assert!(!state.calls.lock().expect("calls lock").iter().any(
        |(service, capability, arguments)| {
            service == "svcd"
                && capability == "job_start"
                && arguments["arguments"]["server"] == "unassigned"
        }
    ));
}

#[tokio::test]
async fn prefetch_refresh_respects_ttl_and_call_uses_mcp_core() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let state = Arc::new(HostState::default());
    let client = host_client(Arc::clone(&state));
    let provider = McpProvider::new(
        client,
        Arc::new(JobManager::default()),
        Duration::from_millis(7_000),
        false,
        vec![binding(&workspace, false, Duration::ZERO)],
        Some(tokio::runtime::Handle::current()),
    );
    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        provider.entries().len() == 3
    })
    .await;
    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        provider.entries().len() == 4
    })
    .await;

    let starts: Vec<(Value, Value)> = state
        .calls
        .lock()
        .expect("calls lock")
        .iter()
        .filter(|(service, capability, arguments)| {
            service == "svcd" && capability == "job_start" && arguments["capability"] == "tools"
        })
        .map(|(_, _, arguments)| {
            (
                arguments["arguments"]["refresh"].clone(),
                arguments["purpose"].clone(),
            )
        })
        .collect();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[0].0, false);
    assert_eq!(starts[1].0, true);
    assert_eq!(starts[1].1, "mcp-index-prefetch");

    let entry = provider
        .entries()
        .into_iter()
        .find(|entry| entry.name == "mcp__demo__echo")
        .expect("echo entry");
    let output = provider
        .call(&entry, json!({"x": 1}), &context(&workspace, false))
        .await
        .expect("mcp call");
    assert_eq!(output.content, "ok");
    let calls = state.calls.lock().expect("calls lock");
    let call = calls
        .iter()
        .find(|(service, capability, arguments)| {
            service == "svcd" && capability == "job_start" && arguments["capability"] == "call"
        })
        .expect("interactive mcp.call job");
    assert_eq!(call.2["service"], "mcp");
    assert_eq!(call.2["arguments"]["server"], "demo");
    assert_eq!(call.2["arguments"]["tool"], "echo");
    assert_eq!(call.2["arguments"]["arguments"], json!({"x": 1}));
    assert!(call.2.get("purpose").is_none());
}

#[tokio::test]
async fn prefetch_failure_is_visible_and_can_retry() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let state = Arc::new(HostState::default());
    state.fail_next_prefetch.store(true, Ordering::SeqCst);
    let client = host_client(Arc::clone(&state));
    let provider = McpProvider::new(
        client,
        Arc::new(JobManager::default()),
        Duration::from_millis(7_000),
        false,
        vec![binding(&workspace, true, Duration::ZERO)],
        Some(tokio::runtime::Handle::current()),
    );
    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        provider
            .statuses(&context(&workspace, false))
            .iter()
            .any(|status| status.state == "failed")
    })
    .await;
    let status = provider.statuses(&context(&workspace, false)).remove(0);
    assert_eq!(status.state, "failed");
    assert!(
        status
            .error
            .as_deref()
            .is_some_and(|error| error.contains("timeout")),
        "{status:?}"
    );
    assert!(provider.entries().is_empty());
    assert!(provider.top_level_tools(&workspace, false).is_empty());

    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        !provider.entries().is_empty()
    })
    .await;
    assert!(!provider.entries().is_empty());
    assert!(!provider.top_level_tools(&workspace, false).is_empty());
}

#[tokio::test]
async fn mcp_tools_are_searchable_describable_and_callable_through_catalog() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let state = Arc::new(HostState::default());
    let client = host_client(Arc::clone(&state));
    let provider = Arc::new(McpProvider::new(
        client,
        Arc::new(JobManager::default()),
        Duration::from_millis(7_000),
        false,
        vec![binding(&workspace, false, Duration::from_secs(300))],
        Some(tokio::runtime::Handle::current()),
    ));
    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        provider.entries().len() == 3
    })
    .await;
    let catalog = Arc::new(ToolCatalog::new(vec![provider]));
    let tools = catalog.meta_tools();
    let context = context(&workspace, false);
    let search = tools
        .iter()
        .find(|tool| tool.spec().name == "tools_search")
        .expect("search tool");
    let output = search
        .execute(
            &context,
            json!({"query": "echo", "source": "mcp", "server": "demo"}),
        )
        .await
        .expect("search output");
    let payload: Value = serde_json::from_str(&output.content).expect("search json");
    assert_eq!(payload["total_matched"], 3);
    assert!(payload["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .any(|tool| tool["name"] == "mcp__demo__echo"
            && tool["source"] == "mcp"
            && tool["server"] == "demo"));
    assert!(payload["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .any(|source| source["name"] == "demo" && source["state"] == "ready"));

    let describe = tools
        .iter()
        .find(|tool| tool.spec().name == "tools_describe")
        .expect("describe tool");
    let described: Value = serde_json::from_str(
        &describe
            .execute(&context, json!({"name": "mcp__demo__echo"}))
            .await
            .expect("describe output")
            .content,
    )
    .expect("describe json");
    assert_eq!(described["name"], "mcp__demo__echo");
    assert_eq!(described["server"], "demo");
    assert!(described["input_schema"].is_object());

    let call = tools
        .iter()
        .find(|tool| tool.spec().name == "tools_call")
        .expect("call tool");
    let output = call
        .execute(
            &context,
            json!({"name": "mcp__demo__echo", "arguments": {"x": 1}}),
        )
        .await
        .expect("call output");
    assert_eq!(output.content, "ok");
}

#[tokio::test]
async fn prefetch_hang_times_out_and_cancels_host_job() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let state = Arc::new(HostState::default());
    state.hang_next_prefetch.store(true, Ordering::SeqCst);
    let client = host_client(Arc::clone(&state));
    let mut binding = binding(&workspace, false, Duration::from_secs(300));
    binding.timeout_ms = Some(10);
    let provider = McpProvider::new(
        client,
        Arc::new(JobManager::default()),
        Duration::from_millis(7_000),
        false,
        vec![binding],
        Some(tokio::runtime::Handle::current()),
    );
    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        provider
            .statuses(&context(&workspace, false))
            .iter()
            .any(|status| status.state == "failed")
    })
    .await;
    let status = provider.statuses(&context(&workspace, false)).remove(0);
    assert!(
        status
            .error
            .as_deref()
            .is_some_and(|error| error.contains("超时")),
        "{status:?}"
    );
    let calls = state.calls.lock().expect("calls lock");
    assert!(calls.iter().any(|(service, capability, arguments)| {
        service == "svcd"
            && capability == "job_cancel"
            && arguments["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("prefetch-hang-"))
    }));
}

#[tokio::test]
async fn mcp_read_only_hint_trust_defaults_write_and_rejects_non_bool_hint() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let tools = json!([
        {"name": "read_echo", "description": "read echo", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": true}},
        {"name": "non_bool", "description": "non bool", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": "true"}},
        {"name": "plain", "description": "plain", "inputSchema": {"type": "object"}}
    ]);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, _| match (service, capability) {
            ("svcd", "job_start") => Ok(json!({
                "id": "prefetch-1",
                "state": "completed",
                "result": {"tools": tools.clone()}
            })),
            other => Err(PluginError::Failed(format!("unexpected call: {other:?}"))),
        },
    ));
    for trust in [false, true] {
        let provider = McpProvider::new(
            Arc::clone(&client),
            Arc::new(JobManager::default()),
            Duration::from_millis(7_000),
            trust,
            vec![McpServerBinding {
                server: "demo".to_string(),
                workspaces: vec![workspace.clone()],
                top_level: false,
                timeout_ms: Some(1_000),
                cache_ttl: Duration::from_secs(300),
                allows_tool: Arc::new(|name| ["read_echo", "non_bool", "plain"].contains(&name)),
            }],
            Some(tokio::runtime::Handle::current()),
        );
        provider.ensure_prefetch(&workspace);
        wait_until(&provider, &workspace, |provider| {
            provider.entries().len() == 3
        })
        .await;
        let entries = provider.entries();
        let permission = |name: &str| {
            entries
                .iter()
                .find(|entry| entry.remote_name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("missing {name}"))
                .permission
        };
        assert_eq!(permission("non_bool"), ToolPermission::Write);
        assert_eq!(permission("plain"), ToolPermission::Write);
        if trust {
            assert_eq!(permission("read_echo"), ToolPermission::ReadOnly);
        } else {
            assert_eq!(permission("read_echo"), ToolPermission::Write);
        }
    }
}

#[tokio::test]
async fn top_level_binding_is_shared_across_its_project_list() {
    let first = tempfile::tempdir().expect("first tempdir");
    let second = tempfile::tempdir().expect("second tempdir");
    let state = Arc::new(HostState::default());
    let client = host_client(Arc::clone(&state));
    let provider = McpProvider::new(
        client,
        Arc::new(JobManager::default()),
        Duration::from_millis(7_000),
        false,
        vec![McpServerBinding {
            server: "demo".to_string(),
            workspaces: vec![first.path().to_path_buf(), second.path().to_path_buf()],
            top_level: true,
            timeout_ms: Some(1_000),
            cache_ttl: Duration::from_secs(300),
            allows_tool: Arc::new(|name| {
                ["read_echo", "write_echo", "echo", "echo_two"].contains(&name)
            }),
        }],
        Some(tokio::runtime::Handle::current()),
    );
    provider.ensure_prefetch(first.path());
    wait_until(&provider, first.path(), |provider| {
        provider.entries().len() == 3
    })
    .await;
    assert_eq!(provider.top_level_tools(first.path(), false).len(), 3);
    assert_eq!(provider.top_level_tools(second.path(), false).len(), 3);
}

struct DynamicTopLevelProvider {
    available: Arc<AtomicBool>,
    prefetch_calls: Arc<AtomicUsize>,
}

#[async_trait]
impl ToolProvider for DynamicTopLevelProvider {
    fn source(&self) -> ToolSource {
        ToolSource::Mcp
    }

    fn entries(&self) -> Vec<agent_core::ToolCatalogEntry> {
        Vec::new()
    }

    fn top_level_tools(&self, _workspace: &Path, _read_only: bool) -> Vec<Arc<dyn Tool>> {
        if self.available.load(Ordering::SeqCst) {
            vec![Arc::new(DynamicTopLevelTool)]
        } else {
            Vec::new()
        }
    }

    fn statuses(&self, _context: &ToolContext) -> Vec<ToolSourceStatus> {
        Vec::new()
    }

    fn ensure_prefetch(&self, _workspace: &Path) {
        self.prefetch_calls.fetch_add(1, Ordering::SeqCst);
    }

    fn allows(&self, _entry: &agent_core::ToolCatalogEntry, _context: &ToolContext) -> bool {
        false
    }

    fn check_entry(
        &self,
        _entry: &agent_core::ToolCatalogEntry,
        _context: &ToolContext,
    ) -> Result<(), ToolError> {
        Err(ToolError::Failed("dynamic top-level only".to_string()))
    }

    async fn call(
        &self,
        _entry: &agent_core::ToolCatalogEntry,
        _arguments: Value,
        _context: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        Err(ToolError::Failed("dynamic top-level only".to_string()))
    }
}

struct DynamicTopLevelTool;

#[async_trait]
impl Tool for DynamicTopLevelTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "dynamic_tool",
            "dynamic top-level test tool",
            json!({"type": "object", "properties": {}}),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::ReadOnly
    }

    async fn execute(
        &self,
        _context: &ToolContext,
        _arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::success("dynamic"))
    }
}

struct CaptureProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait]
impl ModelProvider for CaptureProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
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
async fn refresh_servers_updates_timeout_without_rebuilding_provider() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().to_path_buf();
    let state = Arc::new(HostState::default());
    let client = host_client(Arc::clone(&state));
    let provider = McpProvider::new(
        client,
        Arc::new(JobManager::default()),
        Duration::from_millis(7_000),
        false,
        vec![binding(&workspace, true, Duration::ZERO)],
        Some(tokio::runtime::Handle::current()),
    )
    .with_servers(
        vec![McpServerInfo {
            name: "demo".to_string(),
            transport: Some(json!("http")),
            timeout_ms: Some(1234),
        }],
        None,
    );
    provider.ensure_prefetch(&workspace);
    wait_until(&provider, &workspace, |provider| {
        provider.entries().iter().any(|entry| entry.name == "mcp__demo__echo")
    })
    .await;

    let cached_tool = provider
        .top_level_tools(&workspace, false)
        .into_iter()
        .find(|tool| tool.spec().name == "mcp__demo__echo")
        .expect("cached top-level echo tool");
    provider.refresh_servers(
        vec![McpServerInfo {
            name: "demo".to_string(),
            transport: Some(json!("http")),
            timeout_ms: Some(300_000),
        }],
        None,
    );
    assert_eq!(provider.snapshot()[0].timeout_ms, Some(300_000));
    let _ = cached_tool
        .execute(&context(&workspace, false), json!({}))
        .await
        .expect("mcp call through cached tool");
    let calls = state.calls.lock().expect("calls lock");
    let call = calls
        .iter()
        .rev()
        .find(|(service, capability, arguments)| {
            service == "svcd" && capability == "job_start" && arguments["capability"] == "call"
        })
        .expect("interactive mcp.call job");
    assert_eq!(call.2["timeout_ms"], 300_000);
}

#[tokio::test]
async fn top_level_tools_are_fixed_at_first_request_and_new_session_re_resolves() {
    let temp = tempfile::tempdir().expect("tempdir");
    let available = Arc::new(AtomicBool::new(false));
    let prefetch_calls = Arc::new(AtomicUsize::new(0));
    let provider = Arc::new(DynamicTopLevelProvider {
        available: Arc::clone(&available),
        prefetch_calls: Arc::clone(&prefetch_calls),
    });
    let requests = Arc::new(Mutex::new(Vec::new()));
    let model = Arc::new(CaptureProvider {
        requests: Arc::clone(&requests),
    });
    let config = CoreConfig::new(model)
        .with_data_dir(temp.path().join("data"))
        .with_tool_catalog(Arc::new(ToolCatalog::new(vec![provider])));
    let names = |request: &ModelRequest| -> Vec<String> {
        request.tools.iter().map(|tool| tool.name.clone()).collect()
    };
    let core = Core::new(config);
    let first = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("first session");
    first.set_native_deferred_tools(true);
    let _events: Vec<AgentEvent> = first.run("first").await.expect("first run").collect().await;
    available.store(true, Ordering::SeqCst);
    let _events: Vec<AgentEvent> = first
        .run("second")
        .await
        .expect("second run")
        .collect()
        .await;
    let second = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("second session");
    second.set_native_deferred_tools(true);
    let _events: Vec<AgentEvent> = second
        .run("third")
        .await
        .expect("third run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 3);
    assert_eq!(prefetch_calls.load(Ordering::SeqCst), 2);
    assert!(!names(&requests[0]).contains(&"dynamic_tool".to_string()));
    assert!(!names(&requests[1]).contains(&"dynamic_tool".to_string()));
    assert!(names(&requests[2]).contains(&"dynamic_tool".to_string()));
    let dynamic = requests[2]
        .tools
        .iter()
        .find(|tool| tool.name == "dynamic_tool")
        .expect("dynamic top-level tool");
    assert!(!dynamic.defer_loading);
}
