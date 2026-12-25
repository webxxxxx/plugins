use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    CancelToken, HostMcpTool, JobManager, SessionId, SvcdPluginClient, Tool, ToolContext,
    ToolError, ToolPermission, ToolRegistry,
};
use serde_json::{json, Value};

fn request_json(request: &str) -> Value {
    let body = request.split("\r\n\r\n").nth(1).expect("http body");
    serde_json::from_str(body).expect("json body")
}

fn test_context(workspace: std::path::PathBuf) -> ToolContext {
    ToolContext {
        workspace,
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: Some(SessionId::from(9)),
        full_access: false,
        read_only: false,
        spill: None,
        spill_preview_head_chars: 4_096,
        spill_preview_tail_chars: 1_024,
        notes_path: None,
        notes_max_chars: 32_768,
    }
}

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
        .specs_for_access(&workspace_a, false, &[])
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    assert_eq!(names_a, vec!["mcp__local__echo".to_string()]);
    assert!(registry
        .specs_for_access(&workspace_b, false, &[])
        .is_empty());
    let context = test_context(workspace_b);
    let error = registry
        .get("mcp__local__echo")
        .expect("tool exists")
        .execute(&context, json!({}))
        .await
        .expect_err("tool must not run outside allowed workspace");
    assert!(matches!(error, ToolError::Failed(message) if message.contains("未在当前项目启用")));
}

#[tokio::test]
async fn host_mcp_tool_uses_host_job_api_over_http() {
    let temp = tempfile::tempdir().expect("tempdir");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    let server = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for body in [
            r#"{"servers":[{"name":"demo","timeout_ms":25000}]}"#,
            r#"{"id":"host-job-1","state":"running","service":"mcp","capability":"call"}"#,
            r#"{"id":"host-job-1","state":"completed","service":"mcp","capability":"call","result":"mcp-ok"}"#,
        ] {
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
            requests.push(String::from_utf8_lossy(&buffer).to_string());
            let body = body.as_bytes();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .expect("write header");
            stream.write_all(body).expect("write body");
            stream.flush().expect("flush");
        }
        requests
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
    )
    .with_wait_window(Duration::from_millis(250))
    .with_execution_budget_ms(Some(25_000));
    let context = test_context(workspace);
    let output = tool
        .execute(&context, json!({"text": "hi"}))
        .await
        .expect("mcp call");
    assert_eq!(output.content, "mcp-ok");
    let requests = server.join().expect("server");
    assert_eq!(requests.len(), 3);
    assert!(requests[0].contains("\"name\":\"mcp.servers\""), "{}", requests[0]);
    assert!(requests[1].contains("\"name\":\"svcd.job_start\""), "{}", requests[1]);
    assert!(requests[1].contains("\"timeout_ms\":25000"), "{}", requests[1]);
    assert!(requests[1].contains("\"server\":\"demo\""), "{}", requests[1]);
    assert!(requests[1].contains("\"tool\":\"echo\""), "{}", requests[1]);
    assert!(requests[2].contains("\"name\":\"svcd.job_wait\""), "{}", requests[2]);
    let wait_body = request_json(&requests[2]);
    let wait_ms = wait_body["arguments"]["wait_ms"].as_u64().expect("wait_ms");
    assert!(wait_ms > 0 && wait_ms <= 250, "wait_ms={wait_ms}");
    let start_body = request_json(&requests[1]);
    assert_eq!(start_body["arguments"]["timeout_ms"], json!(25_000));
}

#[tokio::test]
async fn host_mcp_tool_backgrounds_after_wait_window_and_runs_once() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = std::fs::canonicalize(temp.path()).expect("workspace");
    let calls = Arc::new(Mutex::new(Vec::<(String, Value, Option<u64>)>::new()));
    let recorded = Arc::clone(&calls);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, arguments, budget| {
            recorded
                .lock()
                .expect("calls lock")
                .push((capability.to_string(), arguments.clone(), budget));
            match (service, capability) {
                ("mcp", "servers") => Ok(json!({
                    "servers": [{"name": "demo", "timeout_ms": 25000}]
                })),
                ("svcd", "job_start") => Ok(json!({
                    "id": "job-host-1",
                    "state": "running",
                    "service": "mcp",
                    "capability": "call"
                })),
                ("svcd", "job_wait") => {
                    let wait_ms = arguments["wait_ms"].as_u64().unwrap_or(0);
                    if wait_ms < 1_000 {
                        Ok(json!({"id": "job-host-1", "state": "running"}))
                    } else {
                        Ok(json!({
                            "id": "job-host-1",
                            "state": "completed",
                            "result": "late-result"
                        }))
                    }
                }
                ("svcd", "job_cancel") => Ok(json!({"id": "job-host-1", "state": "cancelled"})),
                other => panic!("unexpected capability: {other:?}"),
            }
        },
    ));
    let manager = Arc::new(JobManager::default());
    let tool = HostMcpTool::new(
        Arc::clone(&client),
        "demo",
        "echo",
        "mcp__demo__echo",
        "MCP [demo] echo",
        json!({"type": "object"}),
        vec![workspace.clone()],
        ToolPermission::ReadOnly,
    )
    .with_wait_window(Duration::from_millis(50))
    .with_execution_budget_ms(Some(25_000))
    .with_job_manager(Arc::clone(&manager));
    let context = test_context(workspace);
    let output = tool
        .execute(&context, json!({"text": "hi"}))
        .await
        .expect("mcp call accepted");
    let payload: Value = serde_json::from_str(&output.content).expect("running payload");
    assert_eq!(payload["status"], "running");
    assert_eq!(payload["job_id"], "job-host-1");
    assert_eq!(payload["tool"], "mcp__demo__echo");
    {
        let recorded = calls.lock().expect("calls lock");
        assert_eq!(
            recorded
                .iter()
                .filter(|(capability, _, _)| capability == "job_start")
                .count(),
            1,
            "backgrounded call must start the host job exactly once"
        );
        let start = recorded
            .iter()
            .find(|(capability, _, _)| capability == "job_start")
            .expect("job_start");
        assert_eq!(start.1["timeout_ms"], json!(25_000));
        assert_eq!(start.1["service"], "mcp");
        assert_eq!(start.1["capability"], "call");
        assert_eq!(start.2, Some(25_000));
        let wait = recorded
            .iter()
            .find(|(capability, _, _)| capability == "job_wait")
            .expect("job_wait");
        let wait_ms = wait.1["wait_ms"].as_u64().expect("wait_ms");
        assert!(wait_ms > 0 && wait_ms <= 50, "wait_ms={wait_ms}");
        assert_eq!(wait.2, Some(wait_ms));
    }
    let settled = tokio::time::timeout(
        Duration::from_secs(3),
        manager.wait_for(Some(SessionId::from(9)), "job-host-1", 2_000),
    )
    .await
    .expect("wait timeout")
    .expect("job snapshot");
    assert_eq!(settled.status, "settled");
    assert_eq!(settled.kind, "call");
    assert_eq!(settled.tool.as_deref(), Some("mcp__demo__echo"));
    assert!(settled.remote);
    assert_eq!(settled.output.as_deref(), Some("late-result"));
    assert!(!settled.is_error);
}

#[tokio::test]
async fn host_mcp_tool_preserves_failure_class() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = std::fs::canonicalize(temp.path()).expect("workspace");
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(|service, capability, _| {
        match (service, capability) {
            ("mcp", "servers") => Ok(json!({"servers": [{"name": "demo", "timeout_ms": 30000}]})),
            ("svcd", "job_start") => Ok(json!({"id": "job-host-2", "state": "running"})),
            ("svcd", "job_wait") => Ok(json!({
                "id": "job-host-2",
                "state": "failed",
                "failure": {"class": "timeout", "retry": "never", "detail": "upstream timed out"}
            })),
            other => panic!("unexpected capability: {other:?}"),
        }
    }));
    let tool = HostMcpTool::new(
        client,
        "demo",
        "slow",
        "mcp__demo__slow",
        "MCP [demo] slow",
        json!({"type": "object"}),
        vec![workspace.clone()],
        ToolPermission::ReadOnly,
    )
    .with_wait_window(Duration::from_millis(50));
    let error = tool
        .execute(&test_context(workspace), json!({}))
        .await
        .expect_err("failed host job");
    match error {
        ToolError::Failed(message) => {
            assert!(message.contains("timeout"), "{message}");
            assert!(message.contains("upstream timed out"), "{message}");
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn host_mcp_tool_omits_budget_when_server_has_no_timeout() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = std::fs::canonicalize(temp.path()).expect("workspace");
    let calls = Arc::new(Mutex::new(Vec::<(String, Value, Option<u64>)>::new()));
    let recorded = Arc::clone(&calls);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, arguments, budget| {
            recorded
                .lock()
                .expect("calls lock")
                .push((capability.to_string(), arguments.clone(), budget));
            match (service, capability) {
                ("mcp", "servers") => Ok(json!({"servers": [{"name": "demo"}]})),
                ("svcd", "job_start") => Ok(json!({"id": "job-host-3", "state": "running"})),
                ("svcd", "job_wait") => Ok(json!({"id": "job-host-3", "state": "completed", "result": "ok"})),
                other => panic!("unexpected capability: {other:?}"),
            }
        },
    ));
    let tool = HostMcpTool::new(
        client,
        "demo",
        "echo",
        "mcp__demo__echo",
        "MCP [demo] echo",
        json!({"type": "object"}),
        vec![workspace.clone()],
        ToolPermission::ReadOnly,
    )
    .with_wait_window(Duration::from_millis(50));
    let output = tool
        .execute(&test_context(workspace), json!({}))
        .await
        .expect("mcp call");
    assert_eq!(output.content, "ok");
    let recorded = calls.lock().expect("calls lock");
    let start = recorded
        .iter()
        .find(|(capability, _, _)| capability == "job_start")
        .expect("job_start");
    assert!(start.1.get("timeout_ms").is_none());
    assert_eq!(start.2, None);
}

#[tokio::test]
async fn host_mcp_tool_bridge_failure_is_mapped() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = std::fs::canonicalize(temp.path()).expect("workspace");
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        |service, capability, _, _| match (service, capability) {
            ("mcp", "servers") => Ok(json!({"servers": [{"name": "demo", "timeout_ms": 30000}]})),
            ("svcd", "job_start") => Err(agent_core::PluginError::FailedWithClass {
                class: "busy".to_string(),
                message: "queue full".to_string(),
            }),
            other => panic!("unexpected capability: {other:?}"),
        },
    ));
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
    let error = tool
        .execute(&test_context(workspace), json!({}))
        .await
        .expect_err("bridge failure");
    match error {
        ToolError::Failed(message) => assert!(message.contains("busy"), "{message}"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn host_mcp_tool_cancel_requests_host_job_cancel() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = std::fs::canonicalize(temp.path()).expect("workspace");
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, _, _| match (service, capability) {
            ("mcp", "servers") => Ok(json!({"servers": [{"name": "demo", "timeout_ms": 30000}]})),
            ("svcd", "job_start") => Ok(json!({"id": "job-host-4", "state": "running"})),
            ("svcd", "job_wait") => {
                std::thread::sleep(Duration::from_millis(300));
                Ok(json!({"id": "job-host-4", "state": "running"}))
            }
            ("svcd", "job_cancel") => {
                flag.store(true, Ordering::SeqCst);
                Ok(json!({"id": "job-host-4", "state": "cancelled"}))
            }
            other => panic!("unexpected capability: {other:?}"),
        },
    ));
    let tool = HostMcpTool::new(
        client,
        "demo",
        "slow",
        "mcp__demo__slow",
        "MCP [demo] slow",
        json!({"type": "object"}),
        vec![workspace.clone()],
        ToolPermission::ReadOnly,
    )
    .with_wait_window(Duration::from_millis(1_000));
    let context = test_context(workspace);
    let cancel = context.cancel.clone();
    let task = tokio::spawn(async move { tool.execute(&context, json!({})).await });
    tokio::time::sleep(Duration::from_millis(60)).await;
    cancel.cancel();
    let error = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("join timeout")
        .expect("task panic")
        .expect_err("cancelled call");
    assert!(matches!(error, ToolError::Cancelled));
    for _ in 0..40 {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(cancelled.load(Ordering::SeqCst), "host job_cancel was not requested");
}

#[tokio::test]
async fn host_mcp_tool_uses_live_server_timeout_over_build_cache() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = std::fs::canonicalize(temp.path()).expect("workspace");
    let start_budget = Arc::new(Mutex::new(None::<u64>));
    let recorded = Arc::clone(&start_budget);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, arguments, budget| match (service, capability) {
            ("mcp", "servers") => Ok(json!({
                "servers": [{"name": "demo", "timeout_ms": 300000}]
            })),
            ("svcd", "job_start") => {
                *recorded.lock().expect("budget lock") =
                    arguments["timeout_ms"].as_u64();
                assert_eq!(budget, Some(300000));
                Ok(json!({"id": "job-host-6", "state": "completed", "result": "ok"}))
            }
            other => panic!("unexpected capability: {other:?}"),
        },
    ));
    let tool = HostMcpTool::new(
        client,
        "demo",
        "echo",
        "mcp__demo__echo",
        "MCP [demo] echo",
        json!({"type": "object"}),
        vec![workspace.clone()],
        ToolPermission::ReadOnly,
    )
    .with_wait_window(Duration::from_millis(50))
    .with_execution_budget_ms(Some(30_000));
    let output = tool
        .execute(&test_context(workspace), json!({}))
        .await
        .expect("mcp call");
    assert_eq!(output.content, "ok");
    assert_eq!(
        *start_budget.lock().expect("budget lock"),
        Some(300_000)
    );
}

#[tokio::test]
async fn host_mcp_tool_background_job_kill_cancels_host_job() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = std::fs::canonicalize(temp.path()).expect("workspace");
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, arguments, _| match (service, capability) {
            ("mcp", "servers") => Ok(json!({"servers": [{"name": "demo", "timeout_ms": 30000}]})),
            ("svcd", "job_start") => Ok(json!({"id": "job-host-5", "state": "running"})),
            ("svcd", "job_wait") => {
                let wait_ms = arguments["wait_ms"].as_u64().unwrap_or(0);
                if wait_ms == 50 {
                    return Ok(json!({"id": "job-host-5", "state": "running"}));
                }
                std::thread::sleep(Duration::from_millis(40));
                if flag.load(Ordering::SeqCst) {
                    Ok(json!({
                        "id": "job-host-5",
                        "state": "cancelled",
                        "failure": {"class": "cancelled", "retry": "never", "detail": "cancelled"}
                    }))
                } else {
                    Ok(json!({"id": "job-host-5", "state": "running"}))
                }
            }
            ("svcd", "job_cancel") => {
                flag.store(true, Ordering::SeqCst);
                Ok(json!({"id": "job-host-5", "state": "cancelled"}))
            }
            other => panic!("unexpected capability: {other:?}"),
        },
    ));
    let manager = Arc::new(JobManager::default());
    let tool = HostMcpTool::new(
        client,
        "demo",
        "slow",
        "mcp__demo__slow",
        "MCP [demo] slow",
        json!({"type": "object"}),
        vec![workspace.clone()],
        ToolPermission::ReadOnly,
    )
    .with_wait_window(Duration::from_millis(50))
    .with_job_manager(Arc::clone(&manager));
    let output = tool
        .execute(&test_context(workspace), json!({}))
        .await
        .expect("running");
    assert!(output.content.contains("job-host-5"));
    let killed = manager
        .kill_for(Some(SessionId::from(9)), "job-host-5")
        .expect("kill")
        .expect("job");
    assert!(matches!(killed.status.as_str(), "stopping" | "settled"));
    let settled = manager
        .wait_for(Some(SessionId::from(9)), "job-host-5", 2_000)
        .await
        .expect("job");
    assert_eq!(settled.status, "settled");
    assert!(settled.is_error);
    assert_eq!(settled.error_class.as_deref(), Some("cancelled"));
}
