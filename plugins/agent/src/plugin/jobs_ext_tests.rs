#![cfg(test)]

use agent_core::{
    CallJobResult, CancelToken, JobManager, SessionId, SvcdPluginClient, Tool, ToolContext,
};
use std::sync::{Arc, Mutex};

use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

#[test]
fn mcp_tools_use_server_timeout_from_mcp_servers() {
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
            allow_tools: Vec::new(),
            deny_tools: Vec::new(),
        }],
    };
    let recorded = Arc::new(Mutex::new(Vec::<(String, Value, Option<u64>)>::new()));
    let calls = Arc::clone(&recorded);
    let client = Arc::new(SvcdPluginClient::new().with_budgeted_host_caller(
        move |service, capability, arguments, budget| {
            calls.lock().expect("calls lock").push((
                format!("{service}.{capability}"),
                arguments.clone(),
                budget,
            ));
            match (service, capability) {
                ("mcp", "servers") => Ok(json!({
                    "servers": [{"name": "demo", "timeout_ms": 4321}]
                })),
                ("mcp", "tools") => Ok(json!({
                    "tools": [{
                        "name": "echo",
                        "description": "echo",
                        "inputSchema": {"type": "object"}
                    }]
                })),
                ("mcp", "call") => panic!("mcp.call should go through the host job API"),
                ("svcd", "job_start") => Ok(json!({"id": "host-1", "state": "running"})),
                ("svcd", "job_wait") => {
                    Ok(json!({"id": "host-1", "state": "completed", "result": "ok"}))
                }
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
    let jobs = Arc::new(JobManager::default());
    let mut tools = load_mcp_tools_with_client(
        &runtime,
        &mcp,
        temp.path(),
        &projects,
        client,
        false,
        Arc::clone(&jobs),
        7_000,
    );
    assert_eq!(tools.len(), 1);
    let tool = tools.remove(0);
    let context = ToolContext {
        workspace: project_path,
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: Some(SessionId::from(1)),
        full_access: false,
        read_only: false,
        spill: None,
        spill_preview_head_chars: 4_096,
        spill_preview_tail_chars: 1_024,
        notes_path: None,
        notes_max_chars: 32_768,
    };
    let output = runtime
        .block_on(tool.execute(&context, json!({})))
        .expect("mcp tool");
    assert_eq!(output.content, "ok");
    let recorded = recorded.lock().expect("calls lock");
    let start = recorded
        .iter()
        .find(|(capability, _, _)| capability == "svcd.job_start")
        .expect("job_start");
    assert_eq!(start.1["timeout_ms"], json!(4321));
    assert_eq!(start.2, Some(4321));
    let wait = recorded
        .iter()
        .find(|(capability, _, _)| capability == "svcd.job_wait")
        .expect("job_wait");
    let wait_ms = wait.1["wait_ms"].as_u64().expect("wait_ms");
    assert!(wait_ms > 0 && wait_ms <= 7_000, "wait_ms={wait_ms}");
}

#[test]
fn plugin_background_tasks_and_jobs_capabilities_include_call_jobs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        base_url: "http://127.0.0.1:1/v1".to_string(),
        model: "mock-model".to_string(),
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let state = call_json(&mut plugin, "state", &json!({}));
    let session = parse_session_id(state["session_id"].as_str().expect("session id"))
        .expect("parse session");
    let prepared = plugin
        .jobs
        .prepare_call(Some(session), temp.path().to_path_buf(), "subagent".to_string());
    plugin.jobs.promote_call(&prepared).expect("promote");
    plugin.jobs.finish_call(
        &prepared,
        CallJobResult {
            content: "call job result".to_string(),
            is_error: false,
            error_class: None,
        },
    );
    let call_id = prepared.id().to_string();
    let tasks = call_json(&mut plugin, "background_tasks", &json!({}));
    let row = tasks["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .find(|job| job["id"] == call_id)
        .expect("call job row");
    assert_eq!(row["kind"], "call");
    assert_eq!(row["tool"], "subagent");
    assert_eq!(row["command"], json!([]));
    let listed = call_json(&mut plugin, "jobs_list", &json!({}));
    assert!(listed["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .any(|job| job["id"] == call_id && job["tool"] == "subagent"));
    let output = call_json(&mut plugin, "jobs_output", &json!({"id": call_id}));
    assert_eq!(output["job"]["output"], "call job result");
    let removed = call_json(&mut plugin, "jobs_remove", &json!({"id": call_id}));
    assert_eq!(removed["removed"], true);

    let running = plugin
        .jobs
        .prepare_call(Some(session), temp.path().to_path_buf(), "exec".to_string());
    plugin.jobs.promote_call(&running).expect("promote running");
    let running_id = running.id().to_string();
    let killed = call_json(&mut plugin, "jobs_kill", &json!({"id": running_id}));
    assert_eq!(killed["job"]["status"], "stopping");
    plugin.jobs.finish_call(
        &running,
        CallJobResult {
            content: "cancelled".to_string(),
            is_error: true,
            error_class: Some("cancelled".to_string()),
        },
    );
    let after = call_json(&mut plugin, "background_tasks", &json!({}));
    let cancelled = after["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .find(|job| job["id"] == running_id)
        .expect("cancelled call job");
    assert_eq!(cancelled["status"], "settled");
    assert_eq!(cancelled["error_class"], "cancelled");
    let cleared = call_json(&mut plugin, "background_tasks_clear", &json!({}));
    assert_eq!(cleared["removed_jobs"], 1);
    let after_clear = call_json(&mut plugin, "background_tasks", &json!({}));
    assert!(after_clear["jobs"].as_array().expect("jobs").is_empty());
}
