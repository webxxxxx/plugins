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

    let ToolOutcome::Error(message) =
        plugin.call("preset_save", &json!({"id": "coding", "name": "No"}))
    else {
        panic!("builtin coding preset must not be editable");
    };
    assert!(message.contains("内置预设"), "{message}");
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
