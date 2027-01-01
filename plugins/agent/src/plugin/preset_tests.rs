use super::*;

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

#[test]
fn preset_tool_options_list_builtin_and_group_candidates_without_host() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut plugin = AgentPlugin::new(
        Config {
            host_tools: false,
            web_tools: false,
            ..Config::default()
        },
        temp.path(),
        None,
    )
    .expect("plugin");
    let options = call_json(&mut plugin, "preset_tool_options", &json!({}));
    assert_eq!(options["ok"], true);
    assert_eq!(options["host_catalog_available"], false);
    assert_eq!(options["host_tool_limit"], HOST_RESIDENT_TOOL_LIMIT);
    assert!(options["host_tools"]
        .as_array()
        .expect("host tools")
        .is_empty());
    assert!(options["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .any(|warning| warning.as_str().unwrap_or("").contains("宿主工具")));
    let groups: Vec<&str> = options["tool_groups"]
        .as_array()
        .expect("tool groups")
        .iter()
        .filter_map(|group| group["id"].as_str())
        .collect();
    assert!(groups.contains(&"core"));
    assert!(groups.contains(&"web"));
    let builtin_names: Vec<&str> = options["builtin_tools"]
        .as_array()
        .expect("builtin tools")
        .iter()
        .filter_map(|tool| tool["id"].as_str())
        .collect();
    for name in [
        "read_file",
        "write_file",
        "grep",
        "exec",
        "session_note",
        "web_search",
        "web_fetch",
    ] {
        assert!(builtin_names.contains(&name), "missing builtin {name}");
    }
    assert_eq!(
        builtin_names.len(),
        agent_core::deferrable_builtin_tools().len()
    );
}

#[test]
fn preset_tool_options_group_and_describe_host_candidates() {
    let temp = tempfile::tempdir().expect("tempdir");
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, _arguments| {
            match (service, capability) {
                ("svcd", "services") => Ok(json!({
                    "services": [
                        {"summary": {"id": "demo", "displayName": "演示插件"}},
                        {"summary": {"id": "svcd", "displayName": "宿主管理"}}
                    ]
                })),
                ("svcd", "capability_catalog") => Ok(json!({
                    "version": 1,
                    "tools": [
                        {
                            "name": "demo.read",
                            "description": "Read demo data",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true},
                            "plugin": "demo",
                            "pluginName": "演示插件"
                        },
                        {
                            "name": "demo.write",
                            "description": "Write demo data",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": false},
                            "plugin": "demo",
                            "pluginName": "演示插件"
                        },
                        {
                            "name": "svcd.flow_run",
                            "description": "Run a flow",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true},
                            "plugin": "svcd",
                            "pluginName": "宿主管理"
                        }
                    ]
                })),
                ("mcp", "servers") => Ok(json!({"servers": []})),
                _ => Ok(json!({})),
            }
        },
    ));
    let mut plugin = AgentPlugin::new_with_host_client(
        Config {
            web_tools: false,
            ..Config::default()
        },
        temp.path(),
        None,
        client,
        true,
    )
    .expect("plugin");
    let options = call_json(&mut plugin, "preset_tool_options", &json!({}));
    assert_eq!(options["host_catalog_available"], true);
    assert!(options["warnings"]
        .as_array()
        .expect("warnings")
        .is_empty());
    let host_tools = options["host_tools"].as_array().expect("host tools");
    let read = host_tools
        .iter()
        .find(|tool| tool["id"] == "demo.read")
        .expect("demo.read");
    assert_eq!(read["label"], "demo_read");
    assert_eq!(read["group"], "demo");
    assert_eq!(read["group_label"], "演示插件");
    assert_eq!(read["read_only"], true);
    assert!(read["description"]
        .as_str()
        .unwrap_or("")
        .contains("Read demo data"));
    let write = host_tools
        .iter()
        .find(|tool| tool["id"] == "demo.write")
        .expect("demo.write");
    assert_eq!(write["read_only"], false);
    let groups: Vec<&str> = options["tool_groups"]
        .as_array()
        .expect("tool groups")
        .iter()
        .filter_map(|group| group["id"].as_str())
        .collect();
    for group in ["core", "web", "demo", "svcd", "host_read", "flow"] {
        assert!(groups.contains(&group), "missing group {group}");
    }
    let group = options["tool_groups"]
        .as_array()
        .expect("tool groups")
        .iter()
        .find(|group| group["id"] == "demo")
        .expect("demo group");
    assert_eq!(group["description"], "演示插件");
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
    let webxui = listed["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|preset| preset["id"] == "webxui")
        .expect("builtin webxui preset");
    assert_eq!(webxui["name"], "WebXUI 开发");
    assert_eq!(
        webxui["description"],
        "WebXUI 工作台会话专用预设：顶层注册 5 个 Deck 工具与 11 个 WebXUI 热路径工具，其余能力走 tools_search"
    );
    assert_eq!(webxui["builtin"], true);
    assert_eq!(webxui["active"], false);
    assert_eq!(webxui["tool_groups"], json!([]));
    let tools = webxui["resident_host_tools"]
        .as_array()
        .expect("webxui resident tools");
    assert_eq!(tools.len(), HOST_RESIDENT_TOOL_LIMIT, "{tools:?}");
    assert!(tools.len() <= HOST_RESIDENT_TOOL_LIMIT);
    let mut unique: Vec<&str> = tools.iter().filter_map(Value::as_str).collect();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), HOST_RESIDENT_TOOL_LIMIT, "webxui tools must be unique");
    for name in [
        "deck_context",
        "deck_issue_list",
        "deck_issue_get",
        "deck_issue_create",
        "deck_issue_patch",
        "webxui.svelte_build",
        "webxui.svelte_file_read",
        "webxui.svelte_file_write",
        "webxui.svelte_file_delete",
        "webxui.svelte_files_list",
        "webxui.svelte_page_rename",
        "webxui.svelte_page_screenshot",
        "webxui.wb_project_get",
        "webxui.wb_prototype_pages_list",
        "webxui.wb_requirements_get",
        "webxui.wb_tickets_list",
    ] {
        assert!(unique.contains(&name), "missing webxui resident tool {name}");
    }
    assert!(!unique.contains(&"svcd.services"));
    assert!(!unique.contains(&"deck_probe"));
    assert!(!unique.contains(&"webxui.wb_delivery_start"));
    assert!(!unique.contains(&"webxui.publish_workspace"));
    let builtins = webxui["resident_builtin_tools"]
        .as_array()
        .expect("webxui resident builtin tools");
    assert_eq!(builtins.len(), 10, "{builtins:?}");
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
    assert_eq!(webxui["customized"], false);
    assert_eq!(listed["active"], "standard");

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
fn customized_webxui_preset_is_used_by_background_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
    call_json(
        &mut plugin,
        "preset_save",
        &json!({
            "id": "webxui",
            "name": "我的 WebXUI",
            "description": "自定义 WebXUI 会话工具",
            "auto_approve": true,
            "resident_host_tools": ["deck_context", "webxui.wb_project_get"]
        }),
    );
    let listed = call_json(&mut plugin, "presets_list", &json!({}));
    let webxui = listed["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|preset| preset["id"] == "webxui")
        .expect("webxui preset");
    assert_eq!(webxui["name"], "我的 WebXUI");
    assert_eq!(webxui["customized"], true);
    assert_eq!(
        webxui["resident_host_tools"],
        json!(["deck_context", "webxui.wb_project_get"])
    );
    assert_eq!(listed["active"], "standard");
    let created = call_json(
        &mut plugin,
        "session_new",
        &json!({"active": false, "preset": "webxui"}),
    );
    let session_id = parse_session_id(created["session_id"].as_str().expect("session id"))
        .expect("session id");
    assert_eq!(
        plugin.session_tool_profile(session_id).as_deref(),
        Some("webxui")
    );
    let status = call_json(&mut plugin, "status", &json!({}));
    assert_eq!(status["active_preset"], "standard");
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
