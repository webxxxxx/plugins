use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, CancelToken, Core, CoreConfig,
    FinishReason, Message, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream,
    PluginError, PluginTool, SessionAccess, SessionOptions, SvcdPluginClient, Tool, ToolCall,
    ToolContext, ToolError, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::json;

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn serve_calls(responses: Vec<(u16, String)>) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock svcd");
    let address = listener.local_addr().expect("mock svcd address");
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for (status, body) in responses {
            let (mut stream, _) = listener.accept().expect("accept mock svcd client");
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let read = stream.read(&mut buffer).expect("read mock request");
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                if let Some(head) = find_bytes(&request, b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..head]).to_ascii_lowercase();
                    let length = headers
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if request.len() >= head + 4 + length {
                        break;
                    }
                }
            }
            requests.push(String::from_utf8_lossy(&request).to_string());
            let reason = if status == 200 { "OK" } else { "Error" };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .expect("write mock response");
        }
        requests
    });
    (format!("http://{address}"), handle)
}

fn test_context() -> ToolContext {
    ToolContext {
        workspace: PathBuf::from("."),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: None,
        full_access: false,
        read_only: false,
        tool_activator: None,
        spill: None,
        spill_preview_head_chars: 4_096,
        spill_preview_tail_chars: 1_024,
        notes_path: None,
        notes_max_chars: 32_768,
    }
}

#[tokio::test]
async fn plugin_tool_calls_svcd_and_extracts_text() {
    let body = serde_json::to_string("search result text").expect("json string");
    let (base_url, handle) = serve_calls(vec![(200, body)]);
    let client = Arc::new(
        SvcdPluginClient::new()
            .with_base_url(base_url)
            .with_password("secret-password"),
    );
    let tool = PluginTool::web_search(client);
    assert_eq!(tool.spec().name, "web_search");
    assert_eq!(tool.address(), "web-search.search");
    let output = tool
        .execute(&test_context(), json!({"queries": ["rust"]}))
        .await
        .expect("plugin tool result");
    assert_eq!(output.content, "search result text");
    assert!(!output.is_error);
    let requests = handle.join().expect("mock server");
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    let lower = request.to_ascii_lowercase();
    assert!(request.starts_with("POST /api/v1/call HTTP/1.1"));
    assert!(lower.contains("authorization: bearer secret-password"));
    assert!(request.contains("\"name\":\"web-search.search\""));
    assert!(request.contains("\"queries\":[\"rust\"]"));
}

#[tokio::test]
async fn plugin_client_uses_injected_host_caller_without_http() {
    let client = SvcdPluginClient::new().with_host_caller(|service, capability, arguments| {
        assert_eq!(service, "mcp");
        assert_eq!(capability, "tools");
        assert_eq!(arguments, json!({"server": "local"}));
        Ok(json!({"tools": []}))
    });
    let value = client
        .call("mcp.tools", json!({"server": "local"}))
        .await
        .expect("host caller");
    assert_eq!(value, json!({"tools": []}));

    let failing = SvcdPluginClient::new()
        .with_host_caller(|_, _, _| Err(PluginError::Failed("denied".to_string())));
    let error = failing
        .call("mcp.tools", json!({"server": "local"}))
        .await
        .expect_err("caller error propagates");
    assert_eq!(error, PluginError::Failed("denied".to_string()));

    let envelope = SvcdPluginClient::new().with_host_caller(|_, _, _| {
        Ok(json!({
            "content": [{"type": "text", "text": "{\"tools\":[1]}"}],
            "isError": false
        }))
    });
    let value = envelope
        .call("mcp.tools", json!({"server": "local"}))
        .await
        .expect("content envelope unwraps to capability value");
    assert_eq!(value, json!({"tools": [1]}));

    let failed_envelope = SvcdPluginClient::new().with_host_caller(|_, _, _| {
        Ok(json!({
            "content": [{"type": "text", "text": "boom"}],
            "isError": true
        }))
    });
    let error = failed_envelope
        .call("mcp.tools", json!({"server": "local"}))
        .await
        .expect_err("isError envelope stays a failure");
    assert_eq!(error, PluginError::Failed("boom".to_string()));
}

#[tokio::test]
async fn plugin_tool_surfaces_capability_failure() {
    let (base_url, handle) = serve_calls(vec![(
        502,
        r#"{"error":{"code":"capability_failed","message":"boom"}}"#.to_string(),
    )]);
    let client = Arc::new(SvcdPluginClient::new().with_base_url(base_url));
    let tool = PluginTool::web_fetch(client);
    let error = tool
        .execute(&test_context(), json!({"url": "https://example.com"}))
        .await
        .expect_err("capability failure");
    match error {
        ToolError::Failed(message) => {
            assert!(message.contains("502"));
            assert!(message.contains("capability_failed"));
            assert!(message.contains("boom"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
    let requests = handle.join().expect("mock server");
    assert_eq!(requests.len(), 1);
    assert!(requests[0].contains("\"name\":\"web-fetch.fetch\""));
}

struct ModelProviderStub {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
}

#[async_trait]
impl ModelProvider for ModelProviderStub {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let index = {
            let mut requests = self.requests.lock().expect("model requests");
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
                        ToolCall::new("call_search", "web_search", r#"{"queries":["rust"]}"#),
                        ToolCall::new(
                            "call_fetch",
                            "web_fetch",
                            r#"{"url":"https://example.com"}"#,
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
                    usage: Some(Usage::new(2, 2)),
                },
            ]
        };
        Ok(Box::pin(stream::iter(events)))
    }
}

struct AutoApprove {
    requests: Arc<Mutex<Vec<ApprovalRequest>>>,
}

#[async_trait]
impl ApprovalHandler for AutoApprove {
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        self.requests.lock().expect("approvals").push(request);
        ApprovalDecision::Approve
    }
}

#[tokio::test]
async fn core_runs_spk_web_tools_as_read_only() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let responses = vec![
        (200, serde_json::to_string("search output").expect("json")),
        (200, serde_json::to_string("fetch output").expect("json")),
    ];
    let (base_url, handle) = serve_calls(responses);
    let model_requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ModelProviderStub {
        requests: Arc::clone(&model_requests),
    });
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_web_plugin_tools(Arc::new(SvcdPluginClient::new().with_base_url(base_url)))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("search and fetch")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(
        approvals.lock().expect("approvals").is_empty(),
        "web 工具只读，不应进入审批"
    );
    let requests = model_requests.lock().expect("model requests");
    assert_eq!(requests.len(), 2);
    let tool_messages: Vec<(String, String)> = requests[1]
        .messages
        .iter()
        .filter(|message| message.role == agent_core::Role::Tool)
        .filter_map(|message| Some((message.tool_call_id.clone()?, message.content.clone())))
        .collect();
    assert!(tool_messages
        .iter()
        .any(|(id, content)| id == "call_search" && content == "search output"));
    assert!(tool_messages
        .iter()
        .any(|(id, content)| id == "call_fetch" && content == "fetch output"));
    session.close();
    let requests = handle.join().expect("mock server");
    assert_eq!(requests.len(), 2);
    assert!(requests[0].contains("\"name\":\"web-search.search\""));
    assert!(requests[1].contains("\"name\":\"web-fetch.fetch\""));
}
