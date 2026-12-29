use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

#[test]
fn coding_preset_is_builtin_and_exposes_deck_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let listed = call_json(&mut plugin, "presets_list", &json!({}));
    let coding = listed["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|preset| preset["id"] == "coding")
        .expect("builtin coding preset");
    assert_eq!(coding["name"], "编程模式");
    assert_eq!(coding["builtin"], true);
    assert_eq!(coding["active"], false);
    assert_eq!(coding["tool_groups"], json!([]));
    let tools = coding["resident_host_tools"]
        .as_array()
        .expect("coding resident tools");
    assert!(tools.iter().any(|name| name == "svcd.services"));
    assert!(tools.iter().any(|name| name == "deck_context"));
    assert!(tools.iter().any(|name| name == "deck_issue_create"));
    assert!(tools.iter().any(|name| name == "deck_issue_report"));
    assert!(tools.iter().any(|name| name == "deck_map_plan_create"));
    assert!(tools.iter().any(|name| name == "deck_probe"));
    assert!(tools.len() <= HOST_RESIDENT_TOOL_LIMIT);
    let builtins = coding["resident_builtin_tools"]
        .as_array()
        .expect("coding resident builtin tools");
    for name in [
        "read_file",
        "write_file",
        "edit_file",
        "grep",
        "glob",
        "exec",
        "batch",
        "session_note",
        "subagent",
        "jobs",
    ] {
        assert!(builtins.iter().any(|item| item == name), "missing {name}");
    }
    assert_eq!(coding["customized"], false);

    call_json(
        &mut plugin,
        "preset_save",
        &json!({
            "id": "coding",
            "name": "编程模式改",
            "description": "自定义编程模式",
            "resident_builtin_tools": ["read_file", "grep"]
        }),
    );
    let ToolOutcome::Error(message) =
        plugin.call("preset_delete", &json!({"id": "coding"}))
    else {
        panic!("builtin coding preset must not be deletable");
    };
    assert!(message.contains("内置预设"), "{message}");

    call_json(&mut plugin, "preset_activate", &json!({"id": "coding"}));
    let status = call_json(&mut plugin, "status", &json!({}));
    assert_eq!(status["active_preset"], "coding");
    let listed = call_json(&mut plugin, "presets_list", &json!({}));
    assert_eq!(listed["active"], "coding");
    let coding = listed["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|preset| preset["id"] == "coding")
        .expect("coding preset");
    assert_eq!(coding["name"], "编程模式改");
    assert_eq!(coding["customized"], true);
    assert_eq!(coding["resident_builtin_tools"], json!(["read_file", "grep"]));
    call_json(&mut plugin, "preset_reset", &json!({"id": "coding"}));
    let listed = call_json(&mut plugin, "presets_list", &json!({}));
    let coding = listed["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|preset| preset["id"] == "coding")
        .expect("coding preset after reset");
    assert_eq!(coding["name"], "编程模式");
    assert_eq!(coding["customized"], false);
    assert_eq!(status["active_preset"], "coding");
    assert_eq!(
        listed["presets"]
            .as_array()
            .expect("presets")
            .iter()
            .filter(|preset| preset["active"] == true)
            .count(),
        1
    );
}

#[test]
fn custom_preset_can_override_resident_host_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    let saved = call_json(
        &mut plugin,
        "preset_save",
        &json!({
            "name": "Deck Only",
            "resident_host_tools": ["deck_context", "deck_probe"],
            "tool_groups": ["host_read"],
            "host_tools": ["svcd.services"]
        }),
    );
    let id = saved["preset"]["id"].as_str().expect("id").to_string();
    assert_eq!(
        saved["preset"]["resident_host_tools"],
        json!(["deck_context", "deck_probe"])
    );
    let listed = call_json(&mut plugin, "presets_list", &json!({}));
    let row = listed["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|preset| preset["id"] == id)
        .expect("custom preset");
    assert_eq!(
        row["resident_host_tools"],
        json!(["deck_context", "deck_probe"])
    );
    call_json(&mut plugin, "preset_activate", &json!({"id": id}));
    let status = call_json(&mut plugin, "status", &json!({}));
    assert_eq!(status["active_preset"], id);

    let too_many: Vec<String> = (0..=HOST_RESIDENT_TOOL_LIMIT)
        .map(|index| format!("deck_tool_{index}"))
        .collect();
    let ToolOutcome::Error(message) = plugin.call(
        "preset_save",
        &json!({"name": "Too Many", "resident_host_tools": too_many}),
    ) else {
        panic!("over-limit resident_host_tools must fail");
    };
    assert!(message.contains("resident_host_tools"), "{message}");
    let ToolOutcome::Error(message) = plugin.call(
        "preset_save",
        &json!({"name": "Bad Type", "resident_host_tools": "deck_context"}),
    ) else {
        panic!("non-array resident_host_tools must fail");
    };
    assert!(message.contains("resident_host_tools"), "{message}");
}

#[test]
fn builtin_preset_override_persists_and_rejects_unknown_builtin_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
    call_json(
        &mut plugin,
        "preset_save",
        &json!({
            "id": "standard",
            "name": "Standard 覆盖",
            "resident_builtin_tools": ["read_file", "grep"]
        }),
    );
    let ToolOutcome::Error(message) = plugin.call(
        "preset_save",
        &json!({"id": "standard", "name": "Bad", "resident_builtin_tools": ["no_such_tool"]}),
    ) else {
        panic!("unknown builtin tool must be rejected");
    };
    assert!(message.contains("未知内置工具"), "{message}");
    drop(plugin);

    let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
    let listed = call_json(&mut restored, "presets_list", &json!({}));
    let standard = listed["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|preset| preset["id"] == "standard")
        .expect("standard preset");
    assert_eq!(standard["name"], "Standard 覆盖");
    assert_eq!(standard["customized"], true);
    assert_eq!(
        standard["resident_builtin_tools"],
        json!(["read_file", "grep"])
    );
    call_json(&mut restored, "preset_reset", &json!({"id": "standard"}));
    let listed = call_json(&mut restored, "presets_list", &json!({}));
    let standard = listed["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|preset| preset["id"] == "standard")
        .expect("standard preset after reset");
    assert_eq!(standard["name"], "Standard");
    assert_eq!(standard["customized"], false);
}
