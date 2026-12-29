#![cfg(test)]

use super::provider_tests::write_openai_core_config;
use super::tests::{call_json, start_steer_model, start_text_model_capture, wait_idle};
use super::*;
use std::time::Duration;

fn core_config(base_url: &str) -> Value {
    json!({
        "providers": [
            {
                "id": "default",
                "api_key": "sk-test",
                "base_url": base_url,
                "models": [
                    {
                        "id": "base-model",
                        "default": true,
                        "context_window": 128000,
                        "reasoning_efforts": [
                            {"level": "low", "value": "low"},
                            {"level": "high", "value": "high"}
                        ]
                    },
                    {
                        "id": "chosen-model",
                        "context_window": 65536,
                        "reasoning_efforts": [
                            {"level": "low", "value": "low"},
                            {"level": "high", "value": "xhigh"}
                        ]
                    }
                ]
            },
            {
                "id": "alt",
                "api_key": "sk-alt",
                "base_url": base_url,
                "models": [{
                    "id": "alt-model",
                    "default": true,
                    "reasoning_efforts": [{"level": "high", "value": "alt-high"}]
                }]
            }
        ],
        "default_provider": "default"
    })
}

fn plugin_with_core_config(
    root: &std::path::Path,
    base_url: &str,
    auto_approve: bool,
) -> AgentPlugin {
    let data_dir = root.join("plugins").join("agent").join("data");
    write_openai_core_config(root, core_config(base_url));
    let config = Config {
        auto_approve,
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    AgentPlugin::new(config, &data_dir, None).expect("plugin")
}

#[test]
fn chat_applies_mode_and_model_options_before_turn_and_persists_until_cleared() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (base_url, receiver) = start_text_model_capture(3);
    let mut plugin = plugin_with_core_config(temp.path(), &base_url, false);
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"].as_str().expect("session").to_string();
    call_json(
        &mut plugin,
        "session_rename",
        &json!({"session_id": session_id, "title": "选项测试"}),
    );
    call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": session_id,
            "prompt": "first",
            "mode": "read_only",
            "provider": "alt",
            "model": "alt-model",
            "reasoning_effort": "high",
        }),
    );
    let state = wait_idle(&mut plugin);
    assert_eq!(state["agent_mode"], json!("read_only"));
    assert_eq!(state["model_selection"]["provider"], json!("alt"));
    assert_eq!(state["model_selection"]["model"], json!("alt-model"));
    assert_eq!(state["model_selection"]["reasoning_effort"], json!("high"));
    let first = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("first request");
    assert!(first.contains("\"model\":\"alt-model\""), "{first}");
    assert!(
        first.contains("\"reasoning_effort\":\"alt-high\""),
        "{first}"
    );

    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "second"}),
    );
    let state = wait_idle(&mut plugin);
    assert_eq!(state["agent_mode"], json!("read_only"));
    assert_eq!(state["model_selection"]["model"], json!("alt-model"));
    let second = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("second request");
    assert!(second.contains("\"model\":\"alt-model\""), "{second}");
    assert!(
        second.contains("\"reasoning_effort\":\"alt-high\""),
        "{second}"
    );

    call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": session_id,
            "prompt": "third",
            "mode": null,
            "provider": null,
            "model": null,
            "reasoning_effort": null,
        }),
    );
    let state = wait_idle(&mut plugin);
    assert_eq!(state["agent_mode"], json!("workspace_write"));
    assert_eq!(state["model_selection"]["provider"], json!("default"));
    assert_eq!(state["model_selection"]["model"], json!("base-model"));
    assert!(state["model_selection"]["reasoning_effort"].is_null());
    let third = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("third request");
    assert!(third.contains("\"model\":\"base-model\""), "{third}");
}

#[test]
fn chat_mode_applies_to_current_turn_approval_policy() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (base_url, _receiver) = start_text_model_capture(2);
    let mut plugin = plugin_with_core_config(temp.path(), &base_url, false);
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"].as_str().expect("session").to_string();
    call_json(
        &mut plugin,
        "session_rename",
        &json!({"session_id": session_id, "title": "模式测试"}),
    );
    let parsed = parse_session_id(&session_id).expect("session id");
    let write_request = || ApprovalRequest {
        session_id: parsed,
        root_session_id: None,
        workspace: temp.path().join("workspace").join("default"),
        tool_call_id: "call-1".to_string(),
        tool_name: "write_file".to_string(),
        arguments: json!({}),
        requires_write: true,
        permission: ToolPermission::Write,
    };
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "read", "mode": "read_only"}),
    );
    assert!(matches!(
        plugin
            .runtime
            .block_on(plugin.bridge.decide(write_request())),
        ApprovalDecision::Deny
    ));
    let _ = wait_idle(&mut plugin);
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "write", "mode": "full_access"}),
    );
    assert!(matches!(
        plugin
            .runtime
            .block_on(plugin.bridge.decide(write_request())),
        ApprovalDecision::Approve
    ));
    let _ = wait_idle(&mut plugin);
}

#[test]
fn chat_options_validate_and_reject_running_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut plugin = plugin_with_core_config(temp.path(), "http://127.0.0.1:1/v1", false);
    call_json(&mut plugin, "state", &json!({}));
    for (arguments, needle) in [
        (json!({"prompt": "x", "mode": "admin"}), "mode 必须是"),
        (
            json!({"prompt": "x", "mode": 1}),
            "mode must be a string or null",
        ),
        (
            json!({"prompt": "x", "model": 7}),
            "model must be a string or null",
        ),
        (json!({"prompt": "x", "model": "  "}), "model 不能为空"),
        (
            json!({"prompt": "x", "provider": "missing"}),
            "provider 无效",
        ),
        (
            json!({
                "prompt": "x",
                "provider": "default",
                "model": "chosen-model",
                "reasoning_effort": "extreme"
            }),
            "不在模型支持的档位中",
        ),
        (
            json!({"prompt": "x", "reasoning_effort": " "}),
            "reasoning_effort 不能为空",
        ),
    ] {
        match plugin.call("chat", &arguments) {
            ToolOutcome::Error(error) => assert!(error.contains(needle), "{error}"),
            _ => panic!("invalid chat options must be rejected: {arguments}"),
        }
    }
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["messages"], json!([]));
    assert_eq!(state["agent_mode"], json!("workspace_write"));
    assert_eq!(state["model_selection"]["model"], json!("base-model"));

    let (base_url, entered, release) = start_steer_model();
    let running_temp = tempfile::tempdir().expect("running tempdir");
    let mut running = plugin_with_core_config(running_temp.path(), &base_url, true);
    let state = call_json(&mut running, "state", &json!({}));
    let session_id = state["session_id"].as_str().expect("session").to_string();
    call_json(
        &mut running,
        "chat",
        &json!({"session_id": session_id, "prompt": "hold"}),
    );
    entered
        .recv_timeout(Duration::from_secs(5))
        .expect("model request entered");
    for arguments in [
        json!({"session_id": session_id, "prompt": "change", "steer": true, "mode": "full_access"}),
        json!({"session_id": session_id, "prompt": "change", "steer": true, "model": "chosen-model"}),
    ] {
        match running.call("chat", &arguments) {
            ToolOutcome::Error(error) => {
                assert!(error.contains("正在运行"), "{error}");
                assert!(error.contains("修改模式或模型"), "{error}");
            }
            _ => panic!("running session must reject option changes"),
        }
    }
    let state = call_json(&mut running, "state", &json!({}));
    assert_eq!(state["agent_mode"], json!("workspace_write"));
    assert_eq!(state["model_selection"]["model"], json!("base-model"));
    release.send(()).expect("release model");
    let _ = wait_idle(&mut running);
}
