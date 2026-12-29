#![cfg(test)]

use super::tests::{call_json, read_request, start_text_model_capture, wait_idle};
use super::*;
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

pub(super) fn write_openai_core_config(root: &std::path::Path, config: Value) {
    let dir = root.join("cores").join("openai");
    std::fs::create_dir_all(&dir).expect("openai core config dir");
    std::fs::write(
        dir.join("config"),
        serde_json::to_string_pretty(&config).expect("openai config json"),
    )
    .expect("write openai config");
}

#[test]
fn provider_catalog_reads_models_from_openai_core_config() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [
                {
                    "id": "default",
                    "name": "Main",
                    "api_key": "sk-flat",
                    "base_url": "https://api.example/v1",
                    "api_format": "chat_completions",
                    "models": [
                        {
                            "id": "deepseek-flash",
                            "name": "Flash 配置",
                            "context_window": 1048576,
                            "max_output_tokens": 393216,
                            "input_modalities": ["text", "image"],
                            "api_capabilities": {"anthropic_messages": {"tool_update": "addition-only"}}
                        },
                        {"id": "manual-model", "default": true, "context_window": 65536, "reasoning_efforts": [
                            {"level": "low", "value": "low"},
                            {"level": "high", "value": "high"}
                        ]}
                    ]
                },
                {
                    "id": "alt",
                    "base_url": "https://alt.example/v1",
                    "api_key": "sk-alt",
                    "models": [{"id": "alt-model", "default": true}]
                }
            ],
            "default_provider": "default"
        }),
    );
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &data_dir, None).expect("plugin");
    let model_provider = AgentModelProvider::new(Arc::clone(&plugin.providers));
    assert!(model_provider.prune_stale_reasoning());
    let catalog = call_json(&mut plugin, "provider_catalog", &json!({}));
    assert_eq!(catalog["default_provider"], "default");
    assert_eq!(catalog["default_model"], "manual-model");
    let providers = catalog["providers"].as_array().expect("providers");
    assert_eq!(providers.len(), 2);
    let default_provider = providers
        .iter()
        .find(|provider| provider["id"] == "default")
        .expect("default provider");
    assert_eq!(default_provider["name"], "Main");
    let models = default_provider["models"].as_array().expect("models");
    assert_eq!(models.len(), 2, "聊天框只列配置里的模型");
    assert_eq!(models[0]["id"], "deepseek-flash", "按模型数组顺序列出");
    assert_eq!(models[1]["id"], "manual-model");
    let alt = providers
        .iter()
        .find(|provider| provider["id"] == "alt")
        .expect("alt provider");
    let alt_models = alt["models"].as_array().expect("alt models");
    assert_eq!(alt_models.len(), 1);
    assert_eq!(alt_models[0]["id"], "alt-model");
    let flash = models
        .iter()
        .find(|model| model["id"] == "deepseek-flash")
        .expect("flash");
    assert_eq!(flash["source"], "config");
    assert_eq!(flash["name"], "Flash 配置");
    assert_eq!(flash["context_window"], 1_048_576);
    assert_eq!(flash["max_output_tokens"], 393_216);
    assert_eq!(
        plugin
            .providers
            .model_max_output_tokens(Some("default"), Some("deepseek-flash")),
        Some(393_216)
    );
    assert_eq!(flash["input_modalities"], json!(["text", "image"]));
    assert_eq!(
        flash["api_capabilities"]["anthropic_messages"]["tool_update"],
        "addition-only"
    );
    assert!(
        flash["effort_levels"].as_array().expect("levels").is_empty(),
        "未配置 reasoning_efforts 时没有推理等级：{flash}"
    );
    assert!(flash.get("default_effort").is_none());
    let manual = models
        .iter()
        .find(|model| model["id"] == "manual-model")
        .expect("manual model");
    assert_eq!(manual["source"], "config");
    assert_eq!(manual["effort_levels"], json!(["low", "high"]));
    assert!(
        manual.get("default_effort").is_none(),
        "未配置默认等级时不硬设默认：{manual}"
    );
    let text = catalog.to_string();
    assert!(!text.contains("sk-flat") && !text.contains("sk-alt"));
}

#[test]
fn model_output_limit_reserves_quarter_window_and_caps_output() {
    let config = Config::default();
    let capped = context_policy_for_window(&config, 128_000, Some(393_216));
    assert_eq!(capped.output_reserve_tokens, 32_000);
    assert_eq!(capped.compaction_threshold, 74_667);
    let modest = context_policy_for_window(&config, 128_000, Some(16_000));
    assert_eq!(modest.output_reserve_tokens, 16_000);
    assert_eq!(modest.compaction_threshold, 90_667);
    let default = context_policy_from_config(&config);
    assert_eq!(default.compaction_threshold, 98_667);
}

#[test]
fn host_tool_loading_prompt_guidance_matches_mode() {
    let preset = standard_preset();
    let search = build_system_prompt(&Config::default(), &preset, &None, true);
    assert!(search.contains("tools_search"));
    assert!(search.contains("input_schema"));
    let upfront = build_system_prompt(
        &Config {
            host_tool_loading: HostToolLoading::Upfront,
            ..Config::default()
        },
        &preset,
        &None,
        true,
    );
    assert!(upfront.contains("前置加载"));
    let auto = build_system_prompt(
        &Config {
            host_tool_loading: HostToolLoading::Auto { percent: 10 },
            ..Config::default()
        },
        &preset,
        &None,
        true,
    );
    assert!(auto.contains("自动选择加载方式"));
}

#[test]
fn anthropic_provider_routing_and_native_capability_fallback() {
    use std::io::Write;

    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind anthropic server");
    let address = listener.local_addr().expect("address");
    let (sender, receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for stream in listener.incoming().take(1) {
            let mut stream = stream.expect("accept");
            let request = read_request(&mut stream);
            let _ = sender.send(request);
            let body = concat!(
                "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5}}}\n\n",
                "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
                "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
                "data: {\"type\":\"message_stop\"}\n\n"
            );
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).expect("write response");
            stream.flush().expect("flush");
        }
    });
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [{
                "id": "default",
                "api_key": "sk-test",
                "base_url": format!("http://{address}/anthropic"),
                "api_format": "anthropic_messages",
                "models": [
                    {"id": "deepseek-flash", "default": true},
                    {"id": "deepseek-v4-pro"},
                    {"id": "custom-native", "api_capabilities": {"anthropic_messages": {"deferred_tools": true}}},
                    {"id": "custom-off", "api_capabilities": {"anthropic_messages": false}}
                ]
            }],
            "default_provider": "default"
        }),
    );
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &data_dir, None).expect("plugin");
    assert!(plugin
        .providers
        .supports_native_deferred(Some("default"), Some("deepseek-flash")));
    assert!(!plugin
        .providers
        .supports_native_deferred(Some("default"), Some("deepseek-v4-pro")));
    assert!(plugin
        .providers
        .supports_native_deferred(Some("default"), Some("custom-native")));
    assert!(!plugin
        .providers
        .supports_native_deferred(Some("default"), Some("custom-off")));
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"].as_str().expect("session").to_string();
    call_json(
        &mut plugin,
        "session_set_options",
        &json!({
            "session_id": session_id,
            "provider": "default",
            "model": "deepseek-flash"
        }),
    );
    call_json(&mut plugin, "chat", &json!({"prompt": "hello anthropic"}));
    let _ = wait_idle(&mut plugin);
    let request = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("anthropic request");
    assert!(request.starts_with("POST /anthropic/v1/messages "), "{request}");
    assert!(request.contains("\"model\":\"deepseek-flash\""), "{request}");
    assert!(request.contains("\"system\""), "{request}");
    assert!(request.contains("\"messages\""), "{request}");
}

#[test]
fn responses_provider_routing_and_native_capability_fallback() {
    use std::io::Write;

    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind responses server");
    let address = listener.local_addr().expect("address");
    let (sender, receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for stream in listener.incoming().take(1) {
            let mut stream = stream.expect("accept");
            let request = read_request(&mut stream);
            let _ = sender.send(request);
            let body = concat!(
                "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[]}}\n\n",
                "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"hello\"}\n\n",
                "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"hello\"}]}],\"usage\":{\"input_tokens\":5,\"output_tokens\":2,\"total_tokens\":7,\"input_tokens_details\":{\"cached_tokens\":1}}}}\n\n"
            );
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).expect("write response");
            stream.flush().expect("flush");
        }
    });
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [{
                "id": "default",
                "api_key": "sk-test",
                "base_url": format!("http://{address}"),
                "api_format": "responses",
                "models": [
                    {"id": "deepseek-flash", "default": true},
                    {"id": "deepseek-v4-pro"},
                    {"id": "custom-native", "api_capabilities": {"responses": {"tool_search": true}}},
                    {"id": "custom-off", "api_capabilities": {"responses": false}}
                ]
            }],
            "default_provider": "default"
        }),
    );
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &data_dir, None).expect("plugin");
    assert!(plugin
        .providers
        .supports_native_deferred(Some("default"), Some("deepseek-flash")));
    assert!(!plugin
        .providers
        .supports_native_deferred(Some("default"), Some("deepseek-v4-pro")));
    assert!(plugin
        .providers
        .supports_native_deferred(Some("default"), Some("custom-native")));
    assert!(!plugin
        .providers
        .supports_native_deferred(Some("default"), Some("custom-off")));
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"].as_str().expect("session").to_string();
    call_json(
        &mut plugin,
        "session_set_options",
        &json!({
            "session_id": session_id,
            "provider": "default",
            "model": "deepseek-flash"
        }),
    );
    call_json(&mut plugin, "chat", &json!({"prompt": "hello responses"}));
    let _ = wait_idle(&mut plugin);
    let request = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("responses request");
    assert!(request.starts_with("POST /responses "), "{request}");
    assert!(request.contains("\"model\":\"deepseek-flash\""), "{request}");
    assert!(request.contains("\"input\""), "{request}");
}

#[test]
fn model_metadata_comes_from_config_and_survives_restart() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [{
                "id": "default",
                "api_key": "sk-test",
                "base_url": "https://api.example/v1",
                "models": [{"id": "deepseek-flash", "default": true, "context_window": 200000}]
            }],
            "default_provider": "default"
        }),
    );
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config.clone(), &data_dir, None).expect("plugin");
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["context_window"], 200000);
    assert!(
        !data_dir.join("model-catalog.json").exists(),
        "模型元数据全部来自配置，不落盘 /models 缓存"
    );
    drop(plugin);

    let mut restored = AgentPlugin::new(config, &data_dir, None).expect("restored");
    let state = call_json(&mut restored, "state", &json!({}));
    assert_eq!(state["context_window"], 200000);
}

#[test]
fn model_and_effort_params_merge_into_chat_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    let (base_url, requests) = start_text_model_capture(2);
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [{
                "id": "default",
                "api_key": "sk-test",
                "base_url": base_url,
                "models": [{
                    "id": "qwen-plus",
                    "default": true,
                    "params": {"enable_thinking": true, "thinking_budget": 4096, "nested": {"mode": "custom"}},
                    "reasoning_efforts": [
                        {"level": "off", "value": "", "params": {"enable_thinking": false}},
                        {"level": "high", "value": "", "params": {"enable_thinking": true, "thinking_budget": 8192}}
                    ]
                }]
            }],
            "default_provider": "default"
        }),
    );
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &data_dir, None).expect("plugin");
    let _ = call_json(&mut plugin, "provider_catalog", &json!({}));
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    call_json(
        &mut plugin,
        "session_set_options",
        &json!({
            "session_id": session_id,
            "provider": "default",
            "model": "qwen-plus",
            "reasoning_effort": "high"
        }),
    );
    call_json(&mut plugin, "chat", &json!({"prompt": "hello params"}));
    let _ = wait_idle(&mut plugin);
    let mut chat_request = None;
    for _ in 0..2 {
        let request = requests
            .recv_timeout(Duration::from_secs(5))
            .expect("model request");
        if request.contains("POST /v1/chat/completions")
            && request.contains("hello params")
            && request.contains("\"thinking_budget\":8192")
        {
            chat_request = Some(request);
        }
    }
    let chat_request = chat_request.expect("chat request");
    assert!(
        chat_request.contains("\"enable_thinking\":true"),
        "档位 params 应覆盖模型默认参数：{chat_request}"
    );
    assert!(
        chat_request.contains("\"thinking_budget\":8192"),
        "自定义参数名与 JSON 数字应原样发送：{chat_request}"
    );
    assert!(
        chat_request.contains("\"nested\":{\"mode\":\"custom\"}"),
        "嵌套 JSON 参数应原样发送：{chat_request}"
    );
    assert!(
        !chat_request.contains("\"reasoning_effort\""),
        "该档位 value 为空时只发送 params，不发送协议推理字段：{chat_request}"
    );
}

#[test]
fn session_model_selection_routes_requests_and_persists() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    let (base_url, requests) = start_text_model_capture(2);
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [{
                "id": "default",
                "api_key": "sk-test",
                "base_url": base_url,
                "models": [
                    {"id": "base-model", "default": true, "context_window": 128000, "reasoning_efforts": [
                        {"level": "low", "value": "low"},
                        {"level": "high", "value": "high"}
                    ]},
                    {"id": "chosen-model", "context_window": 65536, "reasoning_efforts": [
                        {"level": "low", "value": "low"},
                        {"level": "high", "value": "xhigh"}
                    ]}
                ]
            }],
            "default_provider": "default"
        }),
    );
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config.clone(), &data_dir, None).expect("plugin");
    let _ = call_json(&mut plugin, "provider_catalog", &json!({}));
    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let saved = call_json(
        &mut plugin,
        "session_set_options",
        &json!({
            "session_id": session_id,
            "provider": "default",
            "model": "chosen-model",
            "reasoning_effort": "high",
            "extra": {"thinking": {"type": "disabled"}}
        }),
    );
    assert_eq!(saved["model"], "chosen-model");
    assert_eq!(saved["reasoning_effort"], "high");
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["model_selection"]["provider"], "default");
    assert_eq!(state["model_selection"]["model"], "chosen-model");
    assert_eq!(state["model_selection"]["reasoning_effort"], "high");
    assert_eq!(
        state["model_selection"]["extra"]["thinking"]["type"],
        "disabled"
    );
    assert_eq!(saved["context_window"], 65536);
    assert_eq!(saved["context_window"], state["context_window"]);
    assert_eq!(saved["context_tokens"], state["context_tokens"]);
    assert_eq!(saved["compaction_threshold"], state["compaction_threshold"]);
    assert!(
        saved["compaction_threshold"]
            .as_u64()
            .is_some_and(|threshold| threshold > 0),
        "切换模型响应必须返回新的压缩阈值：{saved}"
    );
    assert_eq!(state["context_window"], 65536);
    assert_eq!(state["context_policy"]["context_window"], 65536);
    assert_eq!(
        state["context_policy"]["compaction_threshold"],
        state["compaction_threshold"]
    );
    let status = call_json(&mut plugin, "status", &json!({}));
    assert_eq!(status["context_window"], 65536);
    assert_eq!(status["compaction_threshold"], state["compaction_threshold"]);
    call_json(&mut plugin, "chat", &json!({"prompt": "hello"}));
    let _ = wait_idle(&mut plugin);
    let mut chat_request = None;
    for _ in 0..2 {
        let request = requests
            .recv_timeout(Duration::from_secs(5))
            .expect("model request");
        if request.contains("POST /v1/chat/completions")
            && request.contains("hello")
            && request.contains("\"thinking\":{\"type\":\"disabled\"}")
        {
            chat_request = Some(request);
        }
    }
    let chat_request = chat_request.expect("chat request");
    assert!(
        chat_request.contains("\"model\":\"chosen-model\""),
        "{chat_request}"
    );
    assert!(
        chat_request.contains("\"reasoning_effort\":\"xhigh\""),
        "会话档位 high 应映射成 API 参数值 xhigh：{chat_request}"
    );
    assert!(
        chat_request.contains("\"thinking\":{\"type\":\"disabled\"}"),
        "{chat_request}"
    );
    drop(plugin);

    let mut restored = AgentPlugin::new(config, &data_dir, None).expect("restored");
    let status = call_json(&mut restored, "status", &json!({}));
    assert_eq!(status["model"], "chosen-model");
    assert_eq!(status["model_selection"]["reasoning_effort"], "high");
    assert_eq!(
        status["model_selection"]["extra"]["thinking"]["type"],
        "disabled"
    );
    let state = call_json(&mut restored, "state", &json!({}));
    assert_eq!(state["session_id"], session_id);
    assert_eq!(state["context_window"], 65536);
}

#[test]
fn reasoning_effort_maps_tiers_to_wire_values_and_validates_session_choice() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [{
                "id": "default",
                "api_key": "sk-test",
                "base_url": "http://127.0.0.1:1/v1",
                "models": [
                    {"id": "model-a", "default": true, "reasoning_efforts": [
                        {"level": "off", "value": ""},
                        {"level": "low", "value": "L"},
                        {"level": "high", "value": "xhigh"}
                    ]},
                    {"id": "model-b", "reasoning_efforts": [
                        {"level": "high", "value": "H"}
                    ]}
                ]
            }],
            "default_provider": "default"
        }),
    );
    let config = Config {
        host_tools: false,
        web_tools: false,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &data_dir, None).expect("plugin");
    let providers = &plugin.providers;
    assert_eq!(
        providers.reasoning_wire_value(Some("default"), Some("model-a"), None),
        None,
        "未选择档位时不发送推理参数"
    );
    assert_eq!(
        providers
            .reasoning_wire_value(Some("default"), Some("model-a"), Some("high"))
            .as_deref(),
        Some("xhigh"),
        "模型档位 high 映射成 API 参数值 xhigh"
    );
    assert_eq!(
        providers
            .reasoning_wire_value(Some("default"), Some("model-a"), Some("low"))
            .as_deref(),
        Some("L")
    );
    assert_eq!(
        providers.reasoning_wire_value(Some("default"), Some("model-a"), Some("off")),
        None,
        "off 留空表示不发送推理参数"
    );
    assert_eq!(
        providers
            .reasoning_wire_value(Some("default"), Some("model-b"), Some("high"))
            .as_deref(),
        Some("H"),
        "model-b 的 high 档位映射成 H"
    );

    let state = call_json(&mut plugin, "state", &json!({}));
    let session_id = state["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let error = plugin
        .session_set_options(&json!({
            "session_id": session_id,
            "model": "model-a",
            "reasoning_effort": "medium"
        }))
        .expect_err("unsupported effort");
    assert!(error.contains("medium"), "{error}");
    assert!(error.contains("low"), "{error}");
    let saved = plugin
        .session_set_options(&json!({
            "session_id": session_id,
            "model": "model-a",
            "reasoning_effort": "low"
        }))
        .expect("supported effort");
    assert!(saved.contains("\"reasoning_effort\":\"low\""), "{saved}");
}

#[test]
fn context_profile_config_and_session_override_drive_policy() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [{
                "id": "default",
                "api_key": "sk-test",
                "base_url": "https://api.example/v1",
                "api_format": "chat_completions",
                "models": [{
                    "id": "default-model",
                    "default": true,
                    "context_window": 128000,
                    "max_output_tokens": 8192
                }]
            }]
        }),
    );
    let config = Config {
        host_tools: false,
        web_tools: false,
        context_profile: ContextProfile::Frugal,
        ..Config::default()
    };
    let mut plugin = AgentPlugin::new(config, &data_dir, None).expect("plugin");
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["context_policy"]["profile"], "frugal");
    assert_eq!(state["context_policy"]["compaction_threshold"], 96_000);
    assert_eq!(state["context_policy"]["keep_recent_tokens"], 11_980);
    assert_eq!(
        state["context_policy"]["keep_user_message_tokens_resolved"],
        3_744
    );
    assert_eq!(state["context_policy"]["workspace_rules_tokens"], 2_000);
    assert_eq!(state["context_policy"]["skill_catalog_tokens"], 599);
    assert_eq!(state["context_policy"]["active_state_tokens"], 1_198);
    let session_id = state["session_id"].as_str().expect("session id").to_string();

    let updated = plugin
        .session_set_options(&json!({
            "session_id": session_id,
            "context_profile": "quality"
        }))
        .expect("set quality");
    let updated: Value = serde_json::from_str(&updated).expect("response json");
    assert_eq!(updated["context_profile"], "quality");
    let state = call_json(&mut plugin, "state", &json!({"session_id": session_id}));
    assert_eq!(state["context_policy"]["profile"], "quality");
    assert_eq!(state["context_policy"]["compaction_threshold"], 98_475);
    assert_eq!(state["context_policy"]["keep_recent_tokens"], 29_952);
    assert_eq!(
        state["context_policy"]["keep_user_message_tokens_resolved"],
        14_976
    );
    assert_eq!(state["context_policy"]["workspace_rules_tokens"], 8_000);
    assert_eq!(state["context_policy"]["skill_catalog_tokens"], 2_396);
    assert_eq!(state["context_policy"]["active_state_tokens"], 4_792);

    let restored = plugin
        .session_set_options(&json!({
            "session_id": session_id,
            "context_profile": null
        }))
        .expect("clear override");
    let restored: Value = serde_json::from_str(&restored).expect("response json");
    assert_eq!(restored["context_profile"], "frugal");
    let state = call_json(&mut plugin, "state", &json!({"session_id": session_id}));
    assert_eq!(state["context_policy"]["profile"], "frugal");
}
