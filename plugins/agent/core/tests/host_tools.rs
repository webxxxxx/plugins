use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_core::{
    host_tool_allowed, host_tool_disabled_reason, readable_host_tool_name, suggest_tool_names,
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, CancelToken, Core, CoreConfig,
    FinishReason, HostProvider, HostToolAlternative, HostToolCatalog, ToolCatalog, ToolCatalogEntry,
    HostToolProjectRule, Message, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream,
    PluginTool, SessionAccess, SessionOptions, SvcdPluginClient, Tool, ToolCall, ToolContext,
    ToolError, ToolPermission, ToolRegistry, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

fn entry(
    name: &str,
    plugin: &str,
    description: &str,
    schema: Value,
    permission: ToolPermission,
    tags: &[&str],
) -> ToolCatalogEntry {
    ToolCatalogEntry::new(
        name,
        plugin,
        description,
        schema,
        permission,
        tags.iter().map(|tag| tag.to_string()).collect(),
    )
}

fn catalog(root: &std::path::Path, entries: Vec<ToolCatalogEntry>) -> Arc<HostToolCatalog> {
    Arc::new(HostToolCatalog::new(entries, root))
}

fn tool_context(workspace: &std::path::Path) -> ToolContext {
    ToolContext {
        workspace: workspace.to_path_buf(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: None,
        full_access: false,
        read_only: false,
        spill: None,
        spill_preview_head_chars: 4_096,
        spill_preview_tail_chars: 1_024,
        notes_path: None,
        notes_max_chars: 32_768,
    }
}

fn meta_tools(catalog: Arc<HostToolCatalog>, client: Arc<SvcdPluginClient>) -> Vec<Arc<dyn Tool>> {
    Arc::new(ToolCatalog::new(vec![Arc::new(HostProvider::new(
        catalog, client,
    ))]))
    .meta_tools()
}

fn find_tool<'a>(tools: &'a [Arc<dyn Tool>], name: &str) -> &'a Arc<dyn Tool> {
    tools
        .iter()
        .find(|tool| tool.spec().name == name)
        .unwrap_or_else(|| panic!("missing tool {name}"))
}

fn test_entries() -> Vec<ToolCatalogEntry> {
    vec![
        entry(
            "webxui.list_pages",
            "webxui",
            "列出 WebXUI 页面",
            json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string"},
                    "limit": {"type": "integer"}
                },
                "required": ["project"],
                "additionalProperties": false
            }),
            ToolPermission::ReadOnly,
            &["pages", "webxui"],
        ),
        entry(
            "webxui.publish_page",
            "webxui",
            "发布 WebXUI 页面",
            json!({
                "type": "object",
                "properties": {
                    "project": {"type": "string"},
                    "mode": {"enum": ["draft", "publish"]}
                },
                "required": ["project"]
            }),
            ToolPermission::Write,
            &["pages"],
        ),
        entry(
            "svcd.services",
            "svcd",
            "列出 svcd 服务",
            json!({"type": "object", "properties": {}}),
            ToolPermission::ReadOnly,
            &[],
        )
        .with_aliases(vec!["service-index".to_string()]),
        entry(
            "flow.run",
            "flow",
            "运行 flow",
            json!({"type": "object", "properties": {}}),
            ToolPermission::Write,
            &[],
        ),
    ]
}

async fn search(tools: &[Arc<dyn Tool>], context: &ToolContext, arguments: Value) -> Value {
    let output = find_tool(tools, "tools_search")
        .execute(context, arguments)
        .await
        .expect("search result");
    assert!(!output.is_error);
    serde_json::from_str(&output.content).expect("search json")
}

#[tokio::test]
async fn search_ranks_filters_and_bounds_results() {
    let temp = tempfile::tempdir().expect("tempdir");
    let catalog = catalog(temp.path(), test_entries());
    let tools = meta_tools(catalog, Arc::new(SvcdPluginClient::new()));
    let context = tool_context(temp.path());
    assert_eq!(
        find_tool(&tools, "tools_search").permission(),
        ToolPermission::ReadOnly
    );

    let result = search(&tools, &context, json!({"query": "svcd.services"})).await;
    assert_eq!(result["total_matched"], 1);
    assert_eq!(result["tools"][0]["name"], "svcd.services");
    assert_eq!(result["tools"][0]["read_only"], true);
    assert_eq!(result["tools"][0]["effect"], "read");
    assert_eq!(result["tools"][0]["has_schema"], true);
    assert!(result["tools"][0].get("input_schema").is_some());
    assert!(result["hint"].as_str().unwrap().contains("tools_call"));

    let result = search(&tools, &context, json!({"query": "pages"})).await;
    assert_eq!(result["total_matched"], 2);
    let names: Vec<&str> = result["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["webxui.list_pages", "webxui.publish_page"]);

    let result = search(
        &tools,
        &context,
        json!({"query": "pages", "plugin": "webxui", "read_only": true}),
    )
    .await;
    assert_eq!(result["total_matched"], 1);
    assert_eq!(result["tools"][0]["name"], "webxui.list_pages");

    let result = search(
        &tools,
        &context,
        json!({"query": "webxui", "limit": 1}),
    )
    .await;
    assert_eq!(result["total_matched"], 2);
    assert_eq!(result["returned"], 1);
    assert_eq!(result["truncated"], true);
    assert!(result["hint"].as_str().unwrap().contains("已截断"));

    let result = search(&tools, &context, json!({"query": "不存在的工具"})).await;
    assert_eq!(result["total_matched"], 0);
    assert_eq!(result["tools"], json!([]));
    assert!(result["hint"].as_str().unwrap().contains("没有匹配"));

    let result = search(&tools, &context, json!({"query": "list", "plugin": "SVCD"})).await;
    assert_eq!(result["total_matched"], 0);
    assert!(result["plugin"].as_str().unwrap() == "SVCD");
}

#[tokio::test]
async fn search_supports_empty_query_filters_pagination_and_candidates() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = meta_tools(
        catalog(temp.path(), test_entries()),
        Arc::new(SvcdPluginClient::new()),
    );
    let context = tool_context(temp.path());

    let all = search(&tools, &context, json!({})).await;
    assert_eq!(all["total_matched"], 4);
    assert_eq!(all["tools"][0]["source"], "host");
    assert!(all["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "svcd.services"));

    let first = search(&tools, &context, json!({"limit": 2})).await;
    assert_eq!(first["returned"], 2);
    assert_eq!(first["next_offset"], 2);
    assert_eq!(first["truncated"], true);
    let second = search(
        &tools,
        &context,
        json!({"offset": first["next_offset"], "limit": 2}),
    )
    .await;
    assert_eq!(second["offset"], 2);
    assert_eq!(second["returned"], 2);
    assert!(second.get("next_offset").is_none());
    assert_eq!(second["truncated"], false);

    let host = search(&tools, &context, json!({"source": "host"})).await;
    assert_eq!(host["total_matched"], 4);
    let mcp = search(&tools, &context, json!({"source": "mcp"})).await;
    assert_eq!(mcp["total_matched"], 0);
    let plugin = search(&tools, &context, json!({"plugin": "webxui"})).await;
    assert_eq!(plugin["total_matched"], 2);
    let server = search(&tools, &context, json!({"server": "rea"})).await;
    assert_eq!(server["total_matched"], 0);

    let exact = search(&tools, &context, json!({"query": "webxui.list_pages"})).await;
    assert_eq!(exact["tools"][0]["name"], "webxui.list_pages");
    let readable = search(&tools, &context, json!({"query": "webxui_list_pages"})).await;
    assert_eq!(readable["tools"][0]["name"], "webxui.list_pages");
    let alias = search(&tools, &context, json!({"query": "service-index"})).await;
    assert_eq!(alias["tools"][0]["name"], "svcd.services");

    let miss = search(&tools, &context, json!({"query": "webxui_lst"})).await;
    assert_eq!(miss["total_matched"], 0);
    assert!(miss["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .any(|candidate| candidate == "webxui_list_pages"));
    assert!(miss["hint"].as_str().unwrap().contains("candidates"));

    let empty = search(
        &tools,
        &context,
        json!({"source": "mcp", "query": "anything"}),
    )
    .await;
    assert_eq!(empty["total_matched"], 0);
    assert!(empty.get("candidates").is_none());
}

#[tokio::test]
async fn an_empty_tool_catalog_keeps_the_discovery_meta_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(CaptureProvider {
        requests: Arc::clone(&requests),
    });
    let mut config = CoreConfig::new(provider)
        .with_data_dir(temp.path().join("data"))
        .with_context_policy(agent_core::ContextPolicy::new(100_000));
    for tool in Arc::new(ToolCatalog::new(Vec::new())).meta_tools() {
        config = config.with_tool(tool);
    }
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _events: Vec<AgentEvent> = session.run("list tools").await.expect("run").collect().await;
    let requests = requests.lock().unwrap();
    let names: Vec<&str> = requests[0]
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    for expected in ["tools_search", "tools_describe", "tools_call"] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
}

#[tokio::test]
async fn search_validates_arguments_and_clamps_description() {
    let temp = tempfile::tempdir().expect("tempdir");
    let long_description = format!("第一行\n{}", "很长的描述".repeat(80));
    let catalog = catalog(
        temp.path(),
        vec![entry(
            "webxui.list_pages",
            "webxui",
            &long_description,
            json!({"type": "object"}),
            ToolPermission::ReadOnly,
            &[],
        )],
    );
    let tools = meta_tools(catalog, Arc::new(SvcdPluginClient::new()));
    let context = tool_context(temp.path());
    let result = search(&tools, &context, json!({"query": "pages"})).await;
    let description = result["tools"][0]["description"].as_str().unwrap();
    assert!(!description.contains('\n'));
    assert!(description.ends_with('…'));
    assert!(description.chars().count() <= 160);

    let empty = search(&tools, &context, json!({})).await;
    assert_eq!(empty["total_matched"], 1);
    let empty = search(&tools, &context, json!({"query": ""})).await;
    assert_eq!(empty["total_matched"], 1);
    for arguments in [
        json!({"query": "pages", "unknown": true}),
        json!({"query": "pages", "plugin": 1}),
        json!({"query": "pages", "read_only": "yes"}),
        json!({"query": "pages", "offset": -1}),
        json!({"query": "pages", "limit": 0}),
        json!({"query": "pages", "limit": 21}),
        json!({"query": "pages", "limit": "5"}),
    ] {
        let error = find_tool(&tools, "tools_search")
            .execute(&context, arguments)
            .await
            .expect_err("invalid search arguments");
        assert!(
            matches!(error, ToolError::InvalidArguments(_)),
            "unexpected error: {error:?}"
        );
    }
}

#[tokio::test]
async fn describe_returns_full_schema_and_hints_for_unknown_tool() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = meta_tools(
        catalog(temp.path(), test_entries()),
        Arc::new(SvcdPluginClient::new()),
    );
    let context = tool_context(temp.path());
    let describe = find_tool(&tools, "tools_describe");
    let output = describe
        .execute(&context, json!({"name": "webxui.list_pages"}))
        .await
        .expect("describe output");
    let payload: Value = serde_json::from_str(&output.content).expect("describe json");
    assert_eq!(payload["name"], "webxui.list_pages");
    assert_eq!(payload["read_only"], true);
    assert_eq!(payload["has_schema"], true);
    assert_eq!(payload["input_schema"]["required"], json!(["project"]));
    assert_eq!(payload["input_schema"]["additionalProperties"], false);
    assert!(payload["hint"].as_str().unwrap().contains("tools_call"));

    let error = describe
        .execute(&context, json!({"name": "svcd.stop"}))
        .await
        .expect_err("excluded tool is not in catalog");
    assert!(error.to_string().contains("tools_search"));
    for arguments in [json!({}), json!({"name": ""}), json!({"name": 1}), json!({"name": "x", "extra": 1})] {
        let error = describe
            .execute(&context, arguments)
            .await
            .expect_err("invalid describe arguments");
        assert!(matches!(error, ToolError::InvalidArguments(_)));
    }
}

#[tokio::test]
async fn call_validates_schema_permission_and_host_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let counter = Arc::new(AtomicUsize::new(0));
    let call_counter = Arc::clone(&counter);
    let recorded = Arc::clone(&calls);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, arguments| {
            call_counter.fetch_add(1, Ordering::SeqCst);
            recorded.lock().unwrap().push(json!({
                "service": service,
                "capability": capability,
                "arguments": arguments,
            }));
            Ok(json!({
                "content": [{"type": "text", "text": "{\"ok\":true,\"count\":2}"}],
                "isError": false
            }))
        },
    ));
    let tools = meta_tools(catalog(temp.path(), test_entries()), client);
    let context = tool_context(temp.path());
    let call = find_tool(&tools, "tools_call");
    assert_eq!(
        call.permission_for(&json!({"name": "webxui.list_pages"})),
        ToolPermission::ReadOnly
    );
    assert_eq!(
        call.permission_for(&json!({"name": "webxui.publish_page"})),
        ToolPermission::Write
    );
    assert_eq!(
        call.permission_for(&json!({"name": " webxui.publish_page "})),
        ToolPermission::Write,
        "whitespace around name must not downgrade a write target"
    );
    assert_eq!(
        call.permission_for(&json!({"name": " webxui.list_pages "})),
        ToolPermission::ReadOnly
    );
    assert_eq!(
        call.permission_for(&json!({"name": "svcd.stop"})),
        ToolPermission::Write,
        "unknown/excluded target defaults to conservative write permission"
    );
    assert_eq!(
        call.permission_for(&json!({})),
        ToolPermission::Write,
        "malformed target defaults to conservative write permission"
    );

    for (arguments, expected) in [
        (
            json!({"name": "webxui.list_pages", "arguments": {}}),
            "缺少必填参数 project",
        ),
        (
            json!({"name": "webxui.list_pages", "arguments": {"project": 2}}),
            "project",
        ),
        (
            json!({
                "name": "webxui.list_pages",
                "arguments": {"project": "p", "extra": true}
            }),
            "不支持参数 extra",
        ),
        (
            json!({"name": "webxui.publish_page", "arguments": {"project": "p", "mode": "bad"}}),
            "必须是",
        ),
        (
            json!({"name": "webxui.list_pages", "arguments": []}),
            "arguments 必须是 JSON 对象",
        ),
    ] {
        let error = call
            .execute(&context, arguments)
            .await
            .expect_err("invalid target arguments");
        assert!(matches!(error, ToolError::InvalidArguments(_)), "{error:?}");
        assert!(error.to_string().contains(expected), "{error}");
    }
    assert_eq!(counter.load(Ordering::SeqCst), 0, "invalid args never call host");

    let output = call
        .execute(
            &context,
            json!({
                "name": " webxui.list_pages ",
                "arguments": {"project": "p", "limit": 2}
            }),
        )
        .await
        .expect("call output");
    let output_json: Value = serde_json::from_str(&output.content).expect("call output json");
    assert_eq!(output_json, json!({"ok": true, "count": 2}));
    assert_eq!(counter.load(Ordering::SeqCst), 1);
    let requests = calls.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["service"], "webxui");
    assert_eq!(requests[0]["capability"], "list_pages");
    assert_eq!(
        requests[0]["arguments"],
        json!({"project": "p", "limit": 2})
    );

    let error = call
        .execute(&context, json!({"name": "mcp.call", "arguments": {}}))
        .await
        .expect_err("excluded target");
    assert!(error.to_string().contains("tools_search"));
    assert_eq!(counter.load(Ordering::SeqCst), 1);
}

struct ToolStepProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait]
impl ModelProvider for ToolStepProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let index = {
            let mut requests = self.requests.lock().unwrap();
            let index = requests.len();
            requests.push(request);
            index
        };
        let events = if index == 0 {
            vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(vec![
                        ToolCall::new(
                            "call_read",
                            "tools_call",
                            json!({
                                "name": "webxui.list_pages",
                                "arguments": {"project": "p"}
                            })
                            .to_string(),
                        ),
                        ToolCall::new(
                            "call_write",
                            "tools_call",
                            json!({
                                "name": "webxui.publish_page",
                                "arguments": {"project": "p", "mode": "draft"}
                            })
                            .to_string(),
                        ),
                    ]),
                    usage: Some(Usage::new(1, 1)),
                },
            ]
        } else {
            vec![
                ModelEvent::Started,
                ModelEvent::TextDelta("done".to_string()),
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

struct RecordingApproval {
    requests: Arc<Mutex<Vec<ApprovalRequest>>>,
}

#[async_trait]
impl ApprovalHandler for RecordingApproval {
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        self.requests.lock().unwrap().push(request);
        ApprovalDecision::Approve
    }
}

#[tokio::test]
async fn core_exposes_catalog_tools_and_approves_write_targets() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let host_calls = Arc::new(AtomicUsize::new(0));
    let call_counter = Arc::clone(&host_calls);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, _arguments| {
            assert!(
                matches!(
                    (service, capability),
                    ("webxui", "list_pages") | ("webxui", "publish_page")
                ),
                "unexpected host call: {service}.{capability}"
            );
            call_counter.fetch_add(1, Ordering::SeqCst);
            Ok(json!({
                "content": [{"type": "text", "text": format!("ok:{service}.{capability}")}],
                "isError": false
            }))
        },
    ));
    let model_requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ToolStepProvider {
        requests: Arc::clone(&model_requests),
    });
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let mut config = CoreConfig::new(provider)
        .with_data_dir(temp.path().join("data"))
        .with_approval_handler(Arc::new(RecordingApproval {
            requests: Arc::clone(&approvals),
        }));
    for tool in meta_tools(catalog(&workspace, test_entries()), client) {
        config = config.with_tool(tool);
    }
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("use host catalog")
        .await
        .expect("run turn")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = model_requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let tool_names: Vec<&str> = requests[0]
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    for expected in ["tools_search", "tools_describe", "tools_call"] {
        assert!(tool_names.contains(&expected), "missing {expected}");
    }
    assert!(!tool_names.contains(&"webxui.list_pages"));
    assert!(!tool_names.contains(&"webxui.publish_page"));
    assert_eq!(
        tool_names
            .iter()
            .filter(|name| name.starts_with("tools_"))
            .count(),
        3,
        "individual host schemas are not injected into the model tool list"
    );
    let approvals = approvals.lock().unwrap();
    assert_eq!(approvals.len(), 1, "only the write target asks for approval");
    assert_eq!(approvals[0].tool_name, "tools_call");
    assert_eq!(approvals[0].permission, ToolPermission::Write);
    assert!(approvals[0].requires_write);
    assert_eq!(approvals[0].arguments["name"], "webxui.publish_page");
    assert_eq!(host_calls.load(Ordering::SeqCst), 2);
    session.close();
}

#[tokio::test]
async fn catalog_supports_readable_names_alternatives_and_degraded_schema() {
    let temp = tempfile::tempdir().expect("tempdir");
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(|service, capability, _| {
        Ok(json!({
            "content": [{
                "type": "text",
                "text": format!("called \"{service}.{capability}\"")
            }],
            "isError": false
        }))
    }));
    let catalog = Arc::new(
        HostToolCatalog::new(
            vec![
                entry(
                    "webxui.list_pages",
                    "webxui",
                    "列出页面",
                    json!({"type": "object", "properties": {}}),
                    ToolPermission::ReadOnly,
                    &["pages"],
                )
                .with_display_name("webxui_list_pages")
                .with_plugin_display("WebXUI 页面管理"),
                entry(
                    "bad.schema",
                    "bad",
                    "降级示例",
                    json!({"type": "object", "properties": {}}),
                    ToolPermission::Write,
                    &[],
                )
                .with_schema_degraded(true),
            ],
            temp.path(),
        )
        .with_alternatives(vec![HostToolAlternative::new(
            "web-search.search",
            "web_search",
        )]),
    );
    assert_eq!(
        readable_host_tool_name("webxui.list_pages"),
        "webxui_list_pages"
    );
    let tools = meta_tools(catalog, Arc::clone(&client));
    let context = tool_context(temp.path());

    let result = search(&tools, &context, json!({"query": "web_search"})).await;
    assert_eq!(result["total_matched"], 0);
    assert_eq!(result["alternatives"][0]["name"], "web-search.search");
    assert_eq!(result["alternatives"][0]["replaced_by"], "web_search");
    assert!(result["hint"].as_str().unwrap().contains("原生工具"));

    let result = search(&tools, &context, json!({"query": "webxui_list_pages"})).await;
    assert_eq!(result["total_matched"], 1);
    assert_eq!(result["tools"][0]["name"], "webxui.list_pages");
    assert_eq!(result["tools"][0]["display_name"], "webxui_list_pages");

    let result = search(&tools, &context, json!({"query": "webxui"})).await;
    assert_eq!(result["tools"][0]["name"], "webxui.list_pages");
    assert_eq!(result["tools"][0]["display_name"], "webxui_list_pages");
    assert_eq!(result["tools"][0]["plugin_display"], "WebXUI 页面管理");
    assert_eq!(result["tools"][0]["schema_degraded"], false);

    let result = search(&tools, &context, json!({"query": "schema"})).await;
    assert_eq!(result["tools"][0]["name"], "bad.schema");
    assert_eq!(result["tools"][0]["schema_degraded"], true);
    assert_eq!(result["tools"][0]["has_schema"], false);

    let describe = find_tool(&tools, "tools_describe");
    let output = describe
        .execute(&context, json!({"name": "webxui_list_pages"}))
        .await
        .expect("readable describe");
    let payload: Value = serde_json::from_str(&output.content).expect("describe json");
    assert_eq!(payload["name"], "webxui.list_pages");
    assert_eq!(payload["display_name"], "webxui_list_pages");
    assert_eq!(payload["schema_degraded"], false);
    assert!(payload["schema_note"].is_null());
    let output = describe
        .execute(&context, json!({"name": "bad_schema"}))
        .await
        .expect("degraded describe");
    let payload: Value = serde_json::from_str(&output.content).expect("describe json");
    assert_eq!(payload["schema_degraded"], true);
    assert_eq!(payload["has_schema"], false);
    assert!(payload["schema_note"].as_str().unwrap().contains("降级"));
    for name in ["web-search.search", "web_search_search"] {
        let error = describe
            .execute(&context, json!({"name": name}))
            .await
            .expect_err("superseded tool");
        assert!(error.to_string().contains("web_search"), "{error}");
        assert!(error.to_string().contains("取代"), "{error}");
    }

    let call = find_tool(&tools, "tools_call");
    assert_eq!(
        call.permission_for(&json!({"name": "webxui_list_pages"})),
        ToolPermission::ReadOnly
    );
    assert_eq!(
        call.permission_for(&json!({"name": "bad_schema"})),
        ToolPermission::Write
    );
    let output = call
        .execute(&context, json!({"name": "webxui_list_pages", "arguments": {}}))
        .await
        .expect("call by readable name");
    assert_eq!(output.content, "called \"webxui.list_pages\"");
    let error = call
        .execute(&context, json!({"name": "web-search.search"}))
        .await
        .expect_err("superseded call");
    assert!(error.to_string().contains("web_search"), "{error}");
}

#[tokio::test]
async fn catalog_filters_by_groups_projects_allowlist_and_read_only() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_a = temp.path().join("proj-a");
    let project_b = temp.path().join("proj-b");
    std::fs::create_dir_all(&project_a).expect("proj a");
    std::fs::create_dir_all(&project_b).expect("proj b");
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |_, _, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(json!({
                "content": [{"type": "text", "text": "ok"}],
                "isError": false
            }))
        },
    ));
    let mut entries = test_entries();
    entries.push(entry(
        "svcd.flow_runs_list",
        "svcd",
        "列出 flow 运行",
        json!({"type": "object", "properties": {}}),
        ToolPermission::ReadOnly,
        &[],
    ));
    let base = Arc::new(HostToolCatalog::new(entries, temp.path()));
    let list_pages = base.find("webxui.list_pages").expect("read entry");
    let publish = base.find("webxui.publish_page").expect("write entry");
    let flow_list = base.find("svcd.flow_runs_list").expect("flow entry");
    assert_eq!(list_pages.group_names(), vec!["webxui", "host_read"]);
    assert_eq!(publish.group_names(), vec!["webxui"]);
    assert_eq!(
        flow_list.group_names(),
        vec!["svcd", "flow", "host_read"]
    );

    let read_only_groups = Arc::new(
        HostToolCatalog::new(test_entries(), temp.path()).with_filter(vec!["host_read".into()], None),
    );
    assert!(read_only_groups.entry_allowed(
        read_only_groups.find("webxui.list_pages").unwrap(),
        temp.path(),
        false
    ));
    assert!(!read_only_groups.entry_allowed(
        read_only_groups.find("webxui.publish_page").unwrap(),
        temp.path(),
        false
    ));
    assert!(read_only_groups.entry_allowed(
        read_only_groups.find("svcd.services").unwrap(),
        temp.path(),
        false
    ));

    let flow_groups = Arc::new(base.as_ref().clone().with_filter(vec!["flow".into()], None));
    assert!(flow_groups.entry_allowed(flow_list, temp.path(), false));
    assert!(!flow_groups.entry_allowed(list_pages, temp.path(), false));

    let allowlisted = Arc::new(base.as_ref().clone().with_filter(
        Vec::new(),
        Some(vec!["webxui_list_pages".into()]),
    ));
    assert!(allowlisted.entry_allowed(list_pages, temp.path(), false));
    assert!(!allowlisted.entry_allowed(publish, temp.path(), false));
    let empty_allowlist = Arc::new(
        base.as_ref()
            .clone()
            .with_filter(Vec::new(), Some(Vec::new())),
    );
    assert!(!empty_allowlist.entry_allowed(list_pages, temp.path(), false));

    let project_catalog = Arc::new(base.as_ref().clone().with_project_rules(vec![
        HostToolProjectRule::new(
            vec!["PROJ-A".into()],
            false,
            vec!["webxui".into()],
            Vec::new(),
        ),
    ]));
    assert!(project_catalog.entry_allowed(list_pages, &project_a, false));
    assert!(project_catalog.entry_allowed(publish, &project_a, false));
    assert!(!project_catalog.entry_allowed(
        project_catalog.find("svcd.services").unwrap(),
        &project_a,
        false
    ));
    assert!(!project_catalog.entry_allowed(list_pages, &project_b, false));
    assert!(!project_catalog.entry_allowed(list_pages, temp.path(), false));
    let all_projects_catalog = Arc::new(
        base.as_ref()
            .clone()
            .with_project_rules(vec![HostToolProjectRule::new(
                Vec::new(),
                true,
                Vec::new(),
                vec!["svcd".into()],
            )]),
    );
    assert!(all_projects_catalog.entry_allowed(
        all_projects_catalog.find("svcd.services").unwrap(),
        &project_b,
        false
    ));
    assert!(!all_projects_catalog.entry_allowed(list_pages, &project_b, false));

    let project_tools = meta_tools(project_catalog, Arc::clone(&client));
    let context_a = tool_context(&project_a);
    let result = search(&project_tools, &context_a, json!({"query": "pages"})).await;
    assert_eq!(result["total_matched"], 2);
    let context_b = tool_context(&project_b);
    let result = search(&project_tools, &context_b, json!({"query": "pages"})).await;
    assert_eq!(result["total_matched"], 0);

    let context_read_only = ToolContext {
        read_only: true,
        ..context_a.clone()
    };
    let result = search(&project_tools, &context_read_only, json!({"query": "pages"})).await;
    assert_eq!(result["total_matched"], 1);
    assert_eq!(result["tools"][0]["name"], "webxui.list_pages");
    let describe = find_tool(&project_tools, "tools_describe");
    let error = describe
        .execute(&context_read_only, json!({"name": "webxui.publish_page"}))
        .await
        .expect_err("read-only session cannot describe write tool");
    assert!(error.to_string().contains("只读会话"), "{error}");
    let call = find_tool(&project_tools, "tools_call");
    let error = call
        .execute(
            &context_read_only,
            json!({"name": "webxui.publish_page", "arguments": {"project": "p"}}),
        )
        .await
        .expect_err("read-only session cannot call write tool");
    assert!(error.to_string().contains("只读会话"), "{error}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let output = call
        .execute(
            &context_a,
            json!({"name": "webxui.publish_page", "arguments": {"project": "p"}}),
        )
        .await
        .expect("write call in assigned project");
    assert_eq!(output.content, "ok");
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let resident = base
        .resident_tools(
            Arc::clone(&client),
            &[
                "webxui_list_pages".to_string(),
                "webxui.publish_page".to_string(),
                "webxui_list_pages".to_string(),
            ],
        );
    assert_eq!(resident.len(), 2, "resident names are deduplicated");
    let resident_read = resident
        .iter()
        .find(|tool| tool.spec().name == "webxui_list_pages")
        .expect("resident read tool");
    let resident_write = resident
        .iter()
        .find(|tool| tool.spec().name == "webxui_publish_page")
        .expect("resident write tool");
    assert_eq!(resident_read.permission(), ToolPermission::ReadOnly);
    assert_eq!(resident_write.permission(), ToolPermission::Write);
    assert!(resident_read.applies_to(&project_a));
    let error = resident_write
        .execute(&context_read_only, json!({"project": "p"}))
        .await
        .expect_err("read-only resident write tool denied");
    assert!(error.to_string().contains("只读会话"), "{error}");
    let output = resident_read
        .execute(&context_a, json!({"project": "p"}))
        .await
        .expect("resident read call");
    assert_eq!(output.content, "ok");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

struct CaptureProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait]
impl ModelProvider for CaptureProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().unwrap().push(request);
        Ok(Box::pin(stream::iter(vec![
            ModelEvent::Started,
            ModelEvent::TextDelta("done".to_string()),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant("done"),
                usage: Some(Usage::new(1, 1)),
            },
        ])))
    }
}

#[tokio::test]
async fn read_only_session_hides_write_tools_from_model_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(CaptureProvider {
        requests: Arc::clone(&requests),
    });
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path().join("data")));
    let read_only = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("read-only session");
    let _events: Vec<AgentEvent> = read_only
        .run("list tools")
        .await
        .expect("run")
        .collect()
        .await;
    let read_write = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("read-write session");
    let _events: Vec<AgentEvent> = read_write
        .run("list tools")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let read_only_tools: Vec<&str> = requests[0]
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    assert!(read_only_tools.contains(&"read_file"));
    assert!(read_only_tools.contains(&"grep"));
    assert!(!read_only_tools.contains(&"write_file"));
    assert!(!read_only_tools.contains(&"edit_file"));
    assert!(!read_only_tools.contains(&"exec"));
    let read_write_tools: Vec<&str> = requests[1]
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    assert!(read_write_tools.contains(&"write_file"));
    assert!(read_write_tools.contains(&"edit_file"));
    assert!(read_write_tools.contains(&"exec"));
}

#[test]
fn core_and_web_tool_groups_filter_registered_tools() {
    let mut registry = ToolRegistry::builtin();
    let client = Arc::new(SvcdPluginClient::new());
    registry.register(Arc::new(PluginTool::web_search(Arc::clone(&client))));
    registry.register(Arc::new(PluginTool::web_fetch(Arc::clone(&client))));
    let names = |groups: &[&str]| -> Vec<String> {
        registry
            .specs_for_access(
                std::path::Path::new("."),
                false,
                &groups.iter().map(|group| group.to_string()).collect::<Vec<_>>(),
            )
            .into_iter()
            .map(|spec| spec.name)
            .collect()
    };
    let core_names = names(&["core"]);
    assert!(core_names.contains(&"read_file".to_string()));
    assert!(core_names.contains(&"write_file".to_string()));
    assert!(core_names.contains(&"exec".to_string()));
    assert!(!core_names.contains(&"web_search".to_string()));
    let web_names = names(&["web"]);
    assert!(web_names.contains(&"web_search".to_string()));
    assert!(web_names.contains(&"web_fetch".to_string()));
    assert!(!web_names.contains(&"read_file".to_string()));
    let all_core_web = names(&["core", "web"]);
    assert!(all_core_web.contains(&"read_file".to_string()));
    assert!(all_core_web.contains(&"web_search".to_string()));
    let none = names(&["host_read"]);
    assert!(!none.contains(&"read_file".to_string()));
    assert!(!none.contains(&"web_search".to_string()));
    assert!(!names(&[]).is_empty());
}

#[tokio::test]
async fn disabled_host_tools_are_rejected_at_call_layer() {
    for allowed_flow in [
        "svcd.flow_defs",
        "svcd.flow_run_definition",
        "svcd.flow_targets",
        "svcd.flow_def_put",
        "svcd.flow_run_submit",
        "svcd.flow_logs_clear",
        "svcd.flow_runs_start",
        "svcd.flow_def_arm",
        "svcd.flow_run_approve",
    ] {
        assert!(
            host_tool_allowed(allowed_flow),
            "{allowed_flow} must be allowed"
        );
        assert!(host_tool_disabled_reason(allowed_flow).is_none());
    }
    for denied in [
        "agent.status",
        "mcp.call",
        "mcp.tools",
        "mcp.servers",
        "webxui.start",
        "svcd.stop",
        "svcd.install",
    ] {
        assert!(!host_tool_allowed(denied), "{denied} must be disabled");
        assert!(host_tool_disabled_reason(denied).is_some());
    }
    assert!(host_tool_disabled_reason("svcd.stop")
        .unwrap()
        .contains("生命周期"));
    assert!(host_tool_disabled_reason("mcp.tools")
        .unwrap()
        .contains("MCP 管理"));

    let temp = tempfile::tempdir().expect("tempdir");
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |_, _, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(json!({"content": [{"type": "text", "text": "unexpected"}], "isError": false}))
        },
    ));
    let catalog = Arc::new(HostToolCatalog::new(
        vec![
            entry(
                "svcd.stop",
                "svcd",
                "stop",
                json!({"type": "object", "properties": {}}),
                ToolPermission::Write,
                &[],
            ),
            entry(
                "mcp.call",
                "mcp",
                "raw forwarding",
                json!({"type": "object", "properties": {}}),
                ToolPermission::Write,
                &[],
            ),
            entry(
                "mcp.tools",
                "mcp",
                "list tools via local bridge",
                json!({"type": "object", "properties": {}}),
                ToolPermission::ReadOnly,
                &[],
            ),
            entry(
                "svcd.services",
                "svcd",
                "services",
                json!({"type": "object", "properties": {}}),
                ToolPermission::ReadOnly,
                &[],
            ),
        ],
        temp.path(),
    ));
    let blocked_resident = catalog
        .clone()
        .resident_tools(Arc::clone(&client), &["svcd.stop".to_string()]);
    let tools = meta_tools(Arc::clone(&catalog), Arc::clone(&client));
    let context = tool_context(temp.path());
    let result = search(&tools, &context, json!({"query": "svcd"})).await;
    let names: Vec<&str> = result["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["svcd.services"]);
    let describe = find_tool(&tools, "tools_describe");
    let call = find_tool(&tools, "tools_call");
    for blocked in ["svcd.stop", "mcp.call", "mcp.tools"] {
        let error = describe
            .execute(&context, json!({"name": blocked}))
            .await
            .expect_err("blocked describe");
        assert!(error.to_string().contains("已禁用"), "{error}");
        assert!(error.to_string().contains("最接近的可用工具"), "{error}");
        let error = call
            .execute(&context, json!({"name": blocked, "arguments": {}}))
            .await
            .expect_err("blocked call");
        assert!(error.to_string().contains("已禁用"), "{error}");
    }
    for tool in &blocked_resident {
        let error = tool
            .execute(&context, json!({}))
            .await
            .expect_err("disabled resident tool");
        assert!(error.to_string().contains("已禁用"), "{error}");
    }
    let error = describe
        .execute(&context, json!({"name": "svcd.servcies"}))
        .await
        .expect_err("misspelled host tool");
    assert!(error.to_string().contains("最接近的可用工具"), "{error}");
    assert!(error.to_string().contains("svcd.services"), "{error}");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "disabled tools never call host");

    let suggestions = suggest_tool_names(
        "tools_serch",
        &[
            "tools_search".to_string(),
            "tools_describe".to_string(),
            "read_file".to_string(),
        ],
        2,
    );
    assert_eq!(suggestions[0], "tools_search");
    assert_eq!(suggestions.len(), 2);
}

struct ScriptedToolProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    calls: Vec<ToolCall>,
}

#[async_trait]
impl ModelProvider for ScriptedToolProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let index = {
            let mut requests = self.requests.lock().unwrap();
            let index = requests.len();
            requests.push(request);
            index
        };
        let events = if index == 0 {
            vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(self.calls.clone()),
                    usage: Some(Usage::new(1, 1)),
                },
            ]
        } else {
            vec![
                ModelEvent::Started,
                ModelEvent::TextDelta("done".to_string()),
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

#[tokio::test]
async fn session_unknown_and_disabled_tool_calls_return_actionable_errors() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ScriptedToolProvider {
        requests: Arc::clone(&requests),
        calls: vec![
            ToolCall::new("unknown", "host_tools_serch", "{}"),
            ToolCall::new("disabled", "svcd.stop", r#"{"id":"agent"}"#),
            ToolCall::new("mcp_disabled", "mcp.call", "{}"),
        ],
    });
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(|_, _, _| {
        Ok(json!({"content": [{"type": "text", "text": "ok"}], "isError": false}))
    }));
    let mut config = CoreConfig::new(provider).with_data_dir(temp.path().join("data"));
    for tool in meta_tools(
        catalog(temp.path(), test_entries()),
        Arc::clone(&client),
    ) {
        config = config.with_tool(tool);
    }
    config = config.with_tool(Arc::new(PluginTool::new(
        Arc::clone(&client),
        "svcd.stop",
        "svcd.stop",
        "dummy disabled tool",
        json!({"type": "object", "properties": {}}),
    )));
    let core = Core::new(config);
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("session");
    let events: Vec<AgentEvent> = session
        .run("bad tools")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let tool_messages: Vec<(String, String)> = requests[1]
        .messages
        .iter()
        .filter(|message| message.role == agent_core::Role::Tool)
        .filter_map(|message| {
            Some((message.tool_call_id.clone()?, message.content.clone()))
        })
        .collect();
    let unknown = tool_messages
        .iter()
        .find(|(id, _)| id == "unknown")
        .expect("unknown result");
    assert!(unknown.1.contains("未知工具"), "{}", unknown.1);
    assert!(
        unknown.1.contains("最接近的可用工具：tools_search"),
        "{}",
        unknown.1
    );
    let disabled = tool_messages
        .iter()
        .find(|(id, _)| id == "disabled")
        .expect("disabled result");
    assert!(disabled.1.contains("已禁用"), "{}", disabled.1);
    assert!(disabled.1.contains("生命周期"), "{}", disabled.1);
    let mcp = tool_messages
        .iter()
        .find(|(id, _)| id == "mcp_disabled")
        .expect("mcp.call disabled result");
    assert!(mcp.1.contains("已禁用"), "{}", mcp.1);
    assert!(mcp.1.contains("mcp.call"), "{}", mcp.1);
    let completed: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::ToolCallCompleted {
                kind, success, ..
            } => {
                assert!(!success, "failed tool call must not be reported as success");
                Some(kind.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(completed, vec!["unknown", "disabled", "disabled"]);
}

#[tokio::test]
async fn call_truncates_large_output_and_respects_workspace_scope() {
    let temp = tempfile::tempdir().expect("tempdir");
    let outside = tempfile::tempdir().expect("outside");
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(|_, _, _| {
        Ok(Value::String("x".repeat(70 * 1024)))
    }));
    let tools = meta_tools(catalog(temp.path(), test_entries()), client);
    let context = tool_context(temp.path());
    let call = find_tool(&tools, "tools_call");
    let output = call
        .execute(
            &context,
            json!({
                "name": "webxui.list_pages",
                "arguments": {"project": "p"}
            }),
        )
        .await
        .expect("truncated output");
    assert!(output.content.ends_with("[输出已截断]"));
    assert!(output.content.len() <= 64 * 1024);

    let project = temp.path().join("proj-a");
    std::fs::create_dir_all(&project).expect("project");
    assert!(call.applies_to(&project));
    let new_project = temp.path().join("proj-later");
    std::fs::create_dir_all(&new_project).expect("new project");
    assert!(call.applies_to(&new_project));
    assert!(!call.applies_to(outside.path()));
    let error = call
        .execute(
            &tool_context(outside.path()),
            json!({"name": "webxui.list_pages", "arguments": {"project": "p"}}),
        )
        .await
        .expect_err("outside workspace");
    assert!(error.to_string().contains("当前项目"));
}
