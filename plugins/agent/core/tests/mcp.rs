use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;

use agent_core::{
    ToolPermission,
    CancelToken, HostMcpTool, SvcdPluginClient, Tool, ToolContext, ToolError, ToolRegistry,
};
use serde_json::json;

#[tokio::test]
async fn host_mcp_tool_is_only_visible_and_callable_in_allowed_workspaces() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_a = temp.path().join("project-a");
    let workspace_b = temp.path().join("project-b");
    std::fs::create_dir_all(&workspace_a).expect("workspace a");
    std::fs::create_dir_all(&workspace_b).expect("workspace b");
    let allowed = vec![std::fs::canonicalize(&workspace_a).expect("canonical a")];
    let tool = HostMcpTool::new(
        Arc::new(SvcdPluginClient::new()),
        "local",
        "echo",
        "mcp__local__echo",
        "MCP [local] echo",
        json!({"type": "object", "properties": {"text": {"type": "string"}}}),
        allowed,
        ToolPermission::ReadOnly,
    );
    assert!(tool.applies_to(&workspace_a));
    assert!(!tool.applies_to(&workspace_b));
    let mut registry = ToolRegistry::new();
    registry.register(Arc::new(tool));
    let names_a: Vec<String> = registry
        .specs_for(&workspace_a)
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    assert_eq!(names_a, vec!["mcp__local__echo".to_string()]);
    assert!(registry.specs_for(&workspace_b).is_empty());
    let context = ToolContext {
        workspace: workspace_b.clone(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: None,
        full_access: false,
    };
    let error = registry
        .get("mcp__local__echo")
        .expect("tool exists")
        .execute(&context, json!({}))
        .await
        .expect_err("tool must not run outside allowed workspace");
    assert!(matches!(error, ToolError::Failed(message) if message.contains("未在当前项目启用")));
}

#[test]
fn host_mcp_tool_workspace_root_covers_projects_created_later() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("workspace");
    let project_a = root.join("project-a");
    std::fs::create_dir_all(&project_a).expect("project a");
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    let tool = HostMcpTool::new(
        Arc::new(SvcdPluginClient::new()),
        "local",
        "webxui.list_pages",
        "mcp__local__webxui_list_pages",
        "MCP [local] list pages",
        json!({"type": "object"}),
        Vec::new(),
        ToolPermission::ReadOnly,
    )
    .with_workspace_root(&root);
    assert!(tool.applies_to(&root));
    assert!(tool.applies_to(&project_a));
    let project_b = root.join("project-b");
    std::fs::create_dir_all(&project_b).expect("project b created later");
    assert!(
        tool.applies_to(&project_b),
        "a project created after the tool snapshot stays covered"
    );
    assert!(!tool.applies_to(&outside));
    assert!(!tool.applies_to(&project_a.join("nested")));
}

#[tokio::test]
async fn host_mcp_tool_calls_mcp_call_over_http() {
    let temp = tempfile::tempdir().expect("tempdir");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut buffer = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let read = stream.read(&mut chunk).expect("read");
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&buffer);
            if let Some(position) = text.find("\r\n\r\n") {
                let length = text[..position]
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if buffer.len() >= position + 4 + length {
                    break;
                }
            }
        }
        let request = String::from_utf8_lossy(&buffer).to_string();
        let body = serde_json::to_string("mcp-ok").expect("json");
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream
            .write_all(response.as_bytes())
            .expect("write response");
        request
    });
    let workspace = std::fs::canonicalize(temp.path()).expect("workspace");
    let client = Arc::new(SvcdPluginClient::new().with_base_url(format!("http://{address}")));
    let tool = HostMcpTool::new(
        client,
        "demo",
        "echo",
        "mcp__demo__echo",
        "MCP [demo] echo",
        json!({"type": "object"}),
        vec![workspace.clone()],
        ToolPermission::ReadOnly,
    );
    let context = ToolContext {
        workspace,
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: None,
        full_access: false,
    };
    let output = tool
        .execute(&context, json!({"text": "hi"}))
        .await
        .expect("mcp call");
    assert_eq!(output.content, "mcp-ok");
    let request = server.join().expect("server");
    assert!(request.contains("mcp.call"), "{request}");
    assert!(request.contains("\"server\":\"demo\""), "{request}");
    assert!(request.contains("\"tool\":\"echo\""), "{request}");
}
