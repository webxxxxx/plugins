#![cfg(test)]

use super::session_addressing_tests::{call_json, make_plugin};
use super::*;
use svcd_plugin::ToolOutcome;

#[test]
fn session_new_preset_builds_background_profile_without_switching_active_preset() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut plugin, _calls) =
        make_plugin(temp.path(), "http://127.0.0.1:9/v1".to_string(), true);
    let active = call_json(&mut plugin, "session_new", &json!({}));
    let active_id = active["session_id"].as_str().expect("active id").to_string();
    let background = call_json(
        &mut plugin,
        "session_new",
        &json!({"active": false, "preset": "webxui"}),
    );
    assert_eq!(background["active"], json!(false));
    let background_id = background["session_id"]
        .as_str()
        .expect("background id")
        .to_string();
    assert_ne!(active_id, background_id);

    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["session_id"], json!(active_id));
    let listed = call_json(&mut plugin, "presets_list", &json!({}));
    assert_eq!(listed["active"], "standard");
    let id = parse_session_id(&background_id).expect("session id");
    assert_eq!(
        plugin.session_tool_profile(id).as_deref(),
        Some("webxui"),
        "background session must persist its tool profile"
    );

    // 会话不在内存时必须按 profile 重建 Core 再恢复，而不是退回标准预设。
    plugin.runtime.block_on(async {
        plugin.state.lock().await.background.remove(&id);
    });
    let switched = call_json(
        &mut plugin,
        "session_switch",
        &json!({"session_id": background_id}),
    );
    assert_eq!(switched["ok"], true, "{switched}");
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["session_id"], json!(background_id));
    let listed = call_json(&mut plugin, "presets_list", &json!({}));
    assert_eq!(
        listed["active"], "standard",
        "profile switch must not change active preset"
    );
    let forked = call_json(
        &mut plugin,
        "session_fork",
        &json!({"session_id": background_id}),
    );
    assert_eq!(forked["ok"], true, "{forked}");
    let fork_id = parse_session_id(forked["session_id"].as_str().expect("fork id"))
        .expect("fork id");
    assert_eq!(
        plugin.session_tool_profile(fork_id).as_deref(),
        Some("webxui"),
        "fork must inherit tool profile"
    );
    let listed = call_json(&mut plugin, "presets_list", &json!({}));
    assert_eq!(listed["active"], "standard");

    // 只有后台会话支持 preset；未知预设明确报错。
    let ToolOutcome::Error(message) =
        plugin.call("session_new", &json!({"preset": "webxui"}))
    else {
        panic!("active session must reject preset");
    };
    assert!(message.contains("active=false"), "{message}");
    let ToolOutcome::Error(message) = plugin.call(
        "session_new",
        &json!({"active": false, "preset": "missing-preset"}),
    ) else {
        panic!("unknown preset must fail");
    };
    assert!(message.contains("预设不存在"), "{message}");

    // profile 落盘并在重启后仍可见。
    let (mut restarted, _calls) =
        make_plugin(temp.path(), "http://127.0.0.1:9/v1".to_string(), true);
    assert_eq!(
        restarted.session_tool_profile(id).as_deref(),
        Some("webxui")
    );
    let listed = call_json(&mut restarted, "presets_list", &json!({}));
    assert_eq!(listed["active"], "standard");
}
