#![cfg(test)]

use super::*;
use std::collections::HashSet;
use std::io::Write;
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

#[test]
fn host_resident_tool_limit_adds_actionable_note() {
    let config = Config::default();
    assert!(config
        .resident_host_tools
        .iter()
        .any(|name| name == "svcd.services"));
    assert!(!config
        .resident_host_tools
        .iter()
        .any(|name| name.starts_with("deck_")));
    assert!(config.resident_host_tools.len() <= HOST_RESIDENT_TOOL_LIMIT);
    let standard = standard_preset();
    assert!(host_resident_note(&config, &standard).is_none());
    let many = Config {
        resident_host_tools: (0..=HOST_RESIDENT_TOOL_LIMIT)
            .map(|index| format!("tool_{index}"))
            .collect(),
        ..Config::default()
    };
    let note = host_resident_note(&many, &standard).expect("over-limit note");
    assert!(note.contains(&HOST_RESIDENT_TOOL_LIMIT.to_string()));
    assert!(note.contains("tools_search"));
    assert!(note.contains("工具组"));
}

#[test]
fn resident_host_tools_are_explicit_and_do_not_auto_add_extension_tools() {
    let config = Config::default();
    let standard = standard_preset();
    let names = resident_host_tool_names(&config, &standard);
    assert_eq!(names, vec!["svcd.services".to_string()]);
    assert!(!names.iter().any(|name| name.starts_with("deck_")));
    let coding = coding_preset();
    let coding_names = resident_host_tool_names(&config, &coding);
    assert!(coding_names.iter().any(|name| name == "deck_context"));
    assert!(coding_names.iter().any(|name| name == "deck_issue_create"));
    assert!(coding_names.iter().any(|name| name == "deck_probe"));
    assert!(coding_names.len() <= HOST_RESIDENT_TOOL_LIMIT);
}

#[test]
fn host_schema_normalization_degrades_invalid_shapes() {
    let empty = json!({"type": "object", "properties": {}});
    for invalid in [
        json!(null),
        json!("not-a-schema"),
        json!({"type": "string"}),
        json!({"type": "object", "properties": []}),
        json!({"type": "object", "properties": {"a": 1}}),
        json!({"type": "object", "properties": {"a": {"type": 123}}}),
        json!({"type": "object", "properties": {"a": {"required": "bad"}}}),
        json!({"type": "object", "required": [1]}),
        json!({"type": "object", "enum": "bad"}),
        json!({"type": "object", "additionalProperties": 1}),
        json!({"type": "object", "allOf": []}),
    ] {
        let (schema, degraded) = normalize_host_schema(&invalid);
        assert!(degraded, "{invalid}");
        assert_eq!(schema, empty, "{invalid}");
    }
    let (schema, degraded) = normalize_host_schema(&json!({
        "properties": {"a": {"type": "string"}},
        "required": ["a"],
        "additionalProperties": false
    }));
    assert!(!degraded);
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["properties"]["a"]["type"], "string");
    assert_eq!(schema["required"], json!(["a"]));
    assert_eq!(schema["additionalProperties"], false);
    let (schema, degraded) = normalize_host_schema(&json!({
        "type": "object",
        "properties": {
            "mode": {"type": "string", "enum": ["a", "b"]},
            "tags": {"type": "array", "items": {"type": "string"}}
        },
        "anyOf": [{"required": ["mode"]}, {"required": ["tags"]}]
    }));
    assert!(!degraded);
    assert_eq!(schema["properties"]["mode"]["enum"], json!(["a", "b"]));
    assert_eq!(schema["properties"]["tags"]["items"]["type"], "string");
    assert_eq!(schema["anyOf"][0]["required"], json!(["mode"]));
}

#[test]
fn host_native_duplicate_replacement_respects_web_tools_flag() {
    assert_eq!(
        native_host_tool_replacement("file.read", true),
        Some("read_file")
    );
    assert_eq!(
        native_host_tool_replacement("file.write", true),
        Some("write_file")
    );
    assert_eq!(
        native_host_tool_replacement("file.list", true),
        Some("glob")
    );
    assert_eq!(native_host_tool_replacement("file.other", true), None);
    assert_eq!(
        native_host_tool_replacement("web-search.search", true),
        Some("web_search")
    );
    assert_eq!(
        native_host_tool_replacement("web-fetch.fetch", true),
        Some("web_fetch")
    );
    assert_eq!(
        native_host_tool_replacement("web-search.search", false),
        None
    );
    assert_eq!(native_host_tool_replacement("web-fetch.fetch", false), None);
    assert_eq!(
        native_host_tool_replacement("webxui.list_pages", true),
        None
    );
}

#[test]
fn mcp_list_and_diagnostics_read_provider_snapshot_without_blocking() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let temp = tempfile::tempdir().expect("tempdir");
    let data = temp.path().join("data");
    let project_dir = temp.path().join("proj-a");
    std::fs::create_dir_all(project_dir.join(".scratch")).expect("project dir");
    let project_path = std::fs::canonicalize(&project_dir).expect("project path");
    let recorded = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
    let calls = Arc::clone(&recorded);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let timed_out = Arc::new(AtomicBool::new(false));
    let timed_out_in_mock = Arc::clone(&timed_out);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, arguments, _| {
            calls
                .lock()
                .expect("calls lock")
                .push((format!("{service}.{capability}"), arguments.clone()));
            match (service, capability) {
                ("mcp", "servers") => Ok(json!({
                    "servers": [{"name": "demo", "transport": "http", "timeout_ms": 1000}],
                    "cache_ttl_s": 60
                })),
                ("mcp", "tools") => Err(PluginError::Failed(
                    "diagnostics must not call mcp.tools directly".to_string(),
                )),
                ("svcd", "job_start") => Ok(json!({"id": "prefetch-1", "state": "running"})),
                ("svcd", "job_wait") => {
                    let receiver = release_rx.lock().expect("release lock");
                    if receiver
                        .recv_timeout(Duration::from_millis(500))
                        .is_err()
                    {
                        timed_out_in_mock.store(true, Ordering::SeqCst);
                    }
                    let _ = done_tx.send(());
                    Ok(json!({
                        "id": "prefetch-1",
                        "state": "completed",
                        "result": {"tools": [
                            {"name": "read_echo", "description": "read echo", "inputSchema": {"type": "object"}},
                            {"name": "write_echo", "description": "write echo", "inputSchema": {"type": "object"}},
                            {"name": "blocked", "description": "blocked", "inputSchema": {"type": "object"}}
                        ]}
                    }))
                }
                _ => Ok(json!({})),
            }
        },
    ));
    let config = Config {
        host_tools: false,
        ..Config::default()
    };
    let mut plugin =
        AgentPlugin::new_with_host_client(config, &data, None, client, false).expect("plugin");
    let ToolOutcome::Text(_) = plugin.call(
        "project_open",
        &json!({"path": project_path.display().to_string()}),
    ) else {
        panic!("project_open should succeed");
    };
    let ToolOutcome::Text(_) = plugin.call(
        "mcp_save",
        &json!({
            "name": "demo",
            "command": "node",
            "projects": ["proj-a"],
            "allow_tools": ["read_*", "write_*"]
        }),
    ) else {
        panic!("mcp_save should succeed");
    };
    let servers_before_list = recorded
        .lock()
        .expect("calls lock")
        .iter()
        .filter(|(call, _)| call == "mcp.servers")
        .count();
    let ToolOutcome::Text(list) = plugin.call("mcp_list", &json!({})) else {
        panic!("mcp_list should return text");
    };
    let list: Value = serde_json::from_str(&list).expect("list json");
    assert_eq!(list["core_servers"][0]["name"], "demo");
    assert_eq!(
        recorded
            .lock()
            .expect("calls lock")
            .iter()
            .filter(|(call, _)| call == "mcp.servers")
            .count(),
        servers_before_list,
        "mcp_list must not re-query mcp.servers"
    );

    let ToolOutcome::Text(diagnostics) = plugin.call("mcp_diagnostics", &json!({})) else {
        panic!("mcp_diagnostics should return text");
    };
    let diagnostics: Value = serde_json::from_str(&diagnostics).expect("diagnostics json");
    assert_eq!(diagnostics["servers"][0]["name"], "demo");
    assert!(
        !timed_out.load(Ordering::SeqCst),
        "diagnostics waited for the in-flight prefetch job"
    );
    let calls = recorded.lock().expect("calls lock");
    assert!(!calls.iter().any(|(call, _)| call == "mcp.tools"));
    drop(calls);
    release_tx.send(()).expect("release prefetch job");
    done_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("prefetch job should finish once released");
}

#[test]
fn project_select_triggers_assigned_mcp_prefetch() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data = temp.path().join("data");
    let project_dir = temp.path().join("proj-a");
    std::fs::create_dir_all(project_dir.join(".scratch")).expect("project dir");
    let project_path = std::fs::canonicalize(&project_dir).expect("project path");
    let recorded = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
    let calls = Arc::clone(&recorded);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, arguments, _| {
            calls
                .lock()
                .expect("calls lock")
                .push((format!("{service}.{capability}"), arguments.clone()));
            match (service, capability) {
                ("mcp", "servers") => Ok(json!({
                    "servers": [{"name": "demo", "timeout_ms": 1000}],
                    "cache_ttl_s": 60
                })),
                ("svcd", "job_start") => Ok(json!({
                    "id": "prefetch-1",
                    "state": "completed",
                    "result": {"tools": [{
                        "name": "echo",
                        "description": "echo",
                        "inputSchema": {"type": "object"}
                    }]}
                })),
                _ => Ok(json!({})),
            }
        },
    ));
    let config = Config {
        host_tools: false,
        ..Config::default()
    };
    let mut plugin =
        AgentPlugin::new_with_host_client(config, &data, None, client, false).expect("plugin");
    let ToolOutcome::Text(_) = plugin.call(
        "project_open",
        &json!({"path": project_path.display().to_string()}),
    ) else {
        panic!("project_open should succeed");
    };
    let ToolOutcome::Text(_) = plugin.call(
        "mcp_save",
        &json!({
            "name": "demo",
            "command": "node",
            "projects": ["proj-a"]
        }),
    ) else {
        panic!("mcp_save should succeed");
    };
    let ToolOutcome::Text(_) = plugin.call("project_select", &json!({"name": "proj-a"})) else {
        panic!("project_select should succeed");
    };
    for _ in 0..100 {
        if recorded
            .lock()
            .expect("calls lock")
            .iter()
            .any(|(call, arguments)| {
                call == "svcd.job_start" && arguments["purpose"] == "mcp-index-prefetch"
            })
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let calls = recorded.lock().expect("calls lock");
    let start = calls
        .iter()
        .find(|(call, arguments)| {
            call == "svcd.job_start" && arguments["purpose"] == "mcp-index-prefetch"
        })
        .expect("project open should trigger MCP prefetch");
    assert_eq!(start.1["service"], "mcp");
    assert_eq!(start.1["capability"], "tools");
    assert_eq!(start.1["arguments"]["server"], "demo");
}

#[test]
fn mcp_provider_uses_mcp_servers_metadata_and_top_level_binding() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(temp.path().join("proj-a")).expect("project dir");
    let project_path = std::fs::canonicalize(temp.path().join("proj-a")).expect("project");
    let mcp = McpState {
        servers: vec![McpServer {
            id: "mcp-1".to_string(),
            name: "demo".to_string(),
            description: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            projects: vec!["proj-a".to_string()],
            all_projects: false,
            enabled: true,
            allow_tools: vec!["echo".to_string()],
            deny_tools: Vec::new(),
            top_level: true,
        }],
    };
    let recorded = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
    let calls = Arc::clone(&recorded);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, arguments, _| {
            calls
                .lock()
                .expect("calls lock")
                .push((format!("{service}.{capability}"), arguments.clone()));
            match (service, capability) {
                ("mcp", "servers") => Ok(json!({
                    "servers": [{"name": "demo", "timeout_ms": 4321}],
                    "cache_ttl_s": 60
                })),
                ("svcd", "job_start") => Ok(json!({
                    "id": "prefetch-1",
                    "state": "completed",
                    "result": {"tools": [{
                        "name": "echo",
                        "description": "echo",
                        "inputSchema": {"type": "object"}
                    }]}
                })),
                other => panic!("unexpected capability: {other:?}"),
            }
        },
    ));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let projects = vec![Project {
        name: "proj-a".to_string(),
        path: project_path.clone(),
    }];
    let provider = build_mcp_provider(
        &runtime,
        &mcp,
        temp.path(),
        &projects,
        client,
        Arc::new(JobManager::default()),
        false,
        7_000,
    );
    provider.ensure_prefetch(&project_path);
    for _ in 0..100 {
        if !provider.entries().is_empty() {
            break;
        }
        runtime.block_on(async {
            tokio::time::sleep(Duration::from_millis(5)).await;
        });
    }
    let names: Vec<String> = provider
        .entries()
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, vec!["mcp__demo__echo"]);
    let top = provider.top_level_tools(&project_path, false);
    assert_eq!(top.len(), 1);
    let recorded = recorded.lock().expect("calls lock");
    assert!(recorded.iter().any(|(call, _)| call == &"mcp.servers"));
    let start = recorded
        .iter()
        .find(|(call, _)| call == &"svcd.job_start")
        .expect("prefetch job");
    assert_eq!(start.1["service"], "mcp");
    assert_eq!(start.1["capability"], "tools");
    assert_eq!(start.1["purpose"], "mcp-index-prefetch");
    assert_eq!(start.1["timeout_ms"], 4321);
}

#[test]
fn host_catalog_follows_pages_and_retries_when_bridge_version_changes() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
    let address = listener.local_addr().expect("mock address");
    let server = thread::spawn(move || {
        let bodies = [
            json!({
                "services": [{"summary": {"id": "a", "enabled": true}}, {"summary": {"id": "b", "enabled": true}}]
            }),
            json!({
                "version": 1,
                "tools": [{"name": "a.one", "description": "one", "inputSchema": {"type": "object"}}],
                "next": "cursor-1"
            }),
            // 第二页版本变化：调用方必须丢弃旧版第一页并从头重读。
            json!({
                "version": 2,
                "tools": [{"name": "a.stale", "description": "stale", "inputSchema": {"type": "object"}}]
            }),
            json!({
                "version": 2,
                "tools": [{"name": "b.two", "description": "two", "inputSchema": {"type": "object"}}],
                "next": "cursor-2"
            }),
            json!({
                "version": 2,
                "tools": [{"name": "b.three", "description": "three", "inputSchema": {"type": "object"}}]
            }),
        ];
        for (index, body) in bodies.into_iter().enumerate() {
            let (mut stream, _) = listener.accept().expect("accept");
            let request = super::tests::read_request(&mut stream);
            let expected = if index == 0 {
                "\"name\":\"svcd.services\""
            } else {
                "\"name\":\"svcd.capability_catalog\""
            };
            assert!(
                request.contains(expected),
                "{request}"
            );
            let body = body.to_string();
            let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            stream
                .write_all(response.as_bytes())
                .expect("write mock response");
            stream.flush().expect("flush");
        }
    });
    let temp = tempfile::tempdir().expect("tempdir");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let client = Arc::new(SvcdPluginClient::new().with_base_url(format!("http://{address}")));
    let catalog = load_host_tool_catalog_with_client(&runtime, temp.path(), true, false, client)
        .expect("host catalog");
    server.join().expect("mock host");
    let names: Vec<&str> = catalog
        .entries()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(
        names,
        vec!["b.two", "b.three"],
        "version change must discard the stale page and keep the complete new snapshot"
    );
}

#[test]
fn host_readable_names_are_unique_and_bounded() {
    assert_eq!(
        readable_host_tool_name("webxui.list_pages"),
        "webxui_list_pages"
    );
    assert_eq!(readable_host_tool_name("svcd.services"), "svcd_services");
    assert_eq!(readable_host_tool_name("bad name!"), "bad_name_");
    let mut used = HashSet::new();
    let names: Vec<String> = ["a.b_c", "a_b.c", "a_b_c"]
        .iter()
        .map(|canonical| unique_readable_host_tool_name(canonical, &mut used))
        .collect();
    assert_eq!(names, vec!["a_b_c", "a_b_c_2", "a_b_c_3"]);
    let long = format!("{}.{}", "a".repeat(40), "b".repeat(40));
    assert!(readable_host_tool_name(&long).chars().count() <= 64);
}
