#![cfg(test)]

use super::tests::{call_json, read_request, start_text_model_capture, wait_idle};
use super::*;
use std::io::Write;
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

fn write_openai_core_config(root: &std::path::Path, config: Value) {
    let dir = root.join("cores").join("openai");
    std::fs::create_dir_all(&dir).expect("openai core config dir");
    std::fs::write(
        dir.join("config"),
        serde_json::to_string_pretty(&config).expect("openai config json"),
    )
    .expect("write openai config");
}

#[test]
fn provider_catalog_reads_openai_core_config_and_merges_manual_models() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind models server");
    let address = listener.local_addr().expect("address");
    thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let mut stream = stream.expect("accept");
            let _ = read_request(&mut stream);
            let body = json!({
                "object": "list",
                "data": [{
                    "id": "deepseek-flash",
                    "name": "DeepSeek Flash",
                    "context_window": 1048576,
                    "max_output_tokens": 393216,
                    "input_modalities": ["text", "image"],
                    "effort": {"supported_levels": ["low", "high", "max"], "default_level": "high"},
                    "api_capabilities": {"anthropic_messages": {"tool_update": "addition-only"}}
                }]
            })
            .to_string();
            let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            stream
                .write_all(response.as_bytes())
                .expect("write response");
            stream.flush().expect("flush");
        }
    });
    let base_url = format!("http://{address}/v1");
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [
                {
                    "id": "default",
                    "name": "Main",
                    "api_key": "sk-flat",
                    "base_url": base_url,
                    "api_format": "chat_completions",
                    "models": [
                        {"id": "deepseek-flash", "name": "Flash 手动"},
                        {"id": "manual-model", "default": true, "context_window": 65536, "reasoning_efforts": [
                            {"level": "low", "value": "low"},
                            {"level": "high", "value": "high"}
                        ]}
                    ]
                },
                {
                    "id": "alt",
                    "base_url": base_url,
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
    assert_eq!(models.len(), 2, "聊天框只列配置里的模型，不把 /models 的其它条目塞进来");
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
    assert_eq!(flash["name"], "Flash 手动");
    assert_eq!(flash["source"], "merged");
    assert!(
        flash["effort_levels"].as_array().expect("levels").is_empty(),
        "未配置 reasoning_efforts 时不使用 /models 返回的推理等级：{flash}"
    );
    assert!(flash.get("default_effort").is_none());
    let manual = models
        .iter()
        .find(|model| model["id"] == "manual-model")
        .expect("manual model");
    assert_eq!(manual["source"], "manual");
    assert_eq!(manual["effort_levels"], json!(["low", "high"]));
    assert!(
        manual.get("default_effort").is_none(),
        "未配置默认等级时不硬设默认：{manual}"
    );
    let text = catalog.to_string();
    assert!(!text.contains("sk-flat") && !text.contains("sk-alt"));
}

#[test]
fn host_tool_loading_prompt_guidance_matches_mode() {
    let preset = standard_preset();
    let search = build_system_prompt(&Config::default(), &preset, &None, true);
    assert!(search.contains("host_tools_search"));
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
fn model_catalog_metadata_persists_across_restart() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind models server");
    let address = listener.local_addr().expect("address");
    thread::spawn(move || {
        for stream in listener.incoming().take(1) {
            let mut stream = stream.expect("accept");
            let _ = read_request(&mut stream);
            let body = json!({
                "object": "list",
                "data": [{
                    "id": "deepseek-flash",
                    "name": "DeepSeek Flash",
                    "context_window": 1048576,
                    "effort": {"supported_levels": ["low", "high", "max"], "default_level": "high"}
                }]
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .expect("write response");
            stream.flush().expect("flush");
        }
    });
    write_openai_core_config(
        temp.path(),
        json!({
            "providers": [{
                "id": "default",
                "api_key": "sk-test",
                "base_url": format!("http://{address}/v1"),
                "models": [{"id": "deepseek-flash", "default": true}]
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
    assert_eq!(state["context_window"], 1048576);
    assert!(data_dir.join("model-catalog.json").is_file());
    drop(plugin);

    // 重启后未重新调用 provider_catalog，仍能从落盘缓存读取 /models 元数据。
    let mut restored = AgentPlugin::new(config, &data_dir, None).expect("restored");
    let state = call_json(&mut restored, "state", &json!({}));
    assert_eq!(state["context_window"], 1048576);
}

#[test]
fn model_and_effort_params_merge_into_chat_request() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("plugins").join("agent").join("data");
    let (base_url, requests) = start_text_model_capture(3);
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
    for _ in 0..3 {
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
    let (base_url, requests) = start_text_model_capture(3);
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
    // 加载模型目录（GET /models 由 mock 以 SSE 响应，解析失败时回退手动模型信息）。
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
    assert_eq!(state["context_window"], 65536);
    call_json(&mut plugin, "chat", &json!({"prompt": "hello"}));
    let _ = wait_idle(&mut plugin);
    let mut chat_request = None;
    for _ in 0..3 {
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
        "未选择档位且 /models 没有默认等级时不发送推理参数"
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
