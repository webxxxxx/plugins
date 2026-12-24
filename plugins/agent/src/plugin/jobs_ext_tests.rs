#![cfg(test)]

use agent_core::CallJobResult;

use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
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
