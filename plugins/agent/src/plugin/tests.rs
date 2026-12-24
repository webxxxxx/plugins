    use super::*;
    use agent_core::{StoredContent, StoredMessage};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::Duration;

    pub(super) fn read_request(stream: &mut TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("read timeout");
        let mut data = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let count = stream.read(&mut buffer).expect("read request");
            if count == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..count]);
            if let Some(position) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..position]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if data.len() >= position + 4 + length {
                    return String::from_utf8_lossy(&data).into_owned();
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    fn sse_chunks(chunks: &[Value]) -> String {
        let mut text = String::new();
        for chunk in chunks {
            text.push_str(&format!("data: {}\n\n", chunk));
        }
        text.push_str("data: [DONE]\n\n");
        text
    }

    fn text_sse(text: &str) -> String {
        sse_chunks(&[
            json!({"choices": [{"index": 0, "delta": {"content": text}}]}),
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}),
            json!({"choices": [], "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}}),
        ])
    }

    fn start_steer_model() -> (String, std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            for (index, stream) in listener.incoming().take(2).enumerate() {
                let mut stream = stream.expect("accept");
                let _ = read_request(&mut stream);
                if index == 0 {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv();
                }
                let body = text_sse(if index == 0 { "first" } else { "after-steer" });
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        (format!("http://{address}/v1"), entered_rx, release_tx)
    }

    fn start_outside_write_model(target: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let target = target.to_string();
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let body = if request.contains("\"role\":\"tool\"") {
                    text_sse("done")
                } else {
                    let args = json!({
                        "path": target,
                        "content": "hello outside"
                    })
                    .to_string();
                    sse_chunks(&[
                        json!({"choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [{
                            "index": 0,
                            "id": "call_write_outside",
                            "type": "function",
                            "function": {"name": "write_file", "arguments": args}
                        }]}}]}),
                        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
                        json!({"choices": [], "usage": {"prompt_tokens": 4, "completion_tokens": 5, "total_tokens": 9}}),
                    ])
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        format!("http://{address}/v1")
    }

    fn start_interaction_model(
        question: String,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for (index, stream) in listener.incoming().take(4).enumerate() {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let _ = sender.send(request);
                let body = text_sse(if index == 0 { &question } else { "done" });
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        (format!("http://{address}/v1"), receiver)
    }

    fn start_text_model() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let mut stream = stream.expect("accept");
                let _ = read_request(&mut stream);
                let body = text_sse("done");
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        format!("http://{address}/v1")
    }

    pub(super) fn start_text_model_capture(
        count: usize,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming().take(count) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let _ = sender.send(request);
                let body = text_sse("done");
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        (format!("http://{address}/v1"), receiver)
    }

    fn start_image_model() -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let _ = sender.send(request);
                let body = text_sse("done");
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        (format!("http://{address}/v1"), receiver)
    }

    fn start_mock_model() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let body = if request.contains("\"role\":\"tool\"") {
                    text_sse("done")
                } else {
                    sse_chunks(&[
                        json!({"choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [{
                            "index": 0,
                            "id": "call_write_1",
                            "type": "function",
                            "function": {"name": "write_file", "arguments": "{\"path\":\"hello.txt\",\"content\":\"hello\\n\"}"}
                        }]}}]}),
                        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]}),
                        json!({"choices": [], "usage": {"prompt_tokens": 4, "completion_tokens": 5, "total_tokens": 9}}),
                    ])
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        format!("http://{address}/v1")
    }

    pub(super) fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
        let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
            panic!("{name} should return text");
        };
        serde_json::from_str(&text).expect("json result")
    }

    pub(super) fn wait_idle(plugin: &mut AgentPlugin) -> Value {
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(50));
            let state = call_json(plugin, "state", &json!({}));
            if state["running"] == false
                && state["messages"]
                    .as_array()
                    .is_some_and(|messages| messages.len() >= 2)
            {
                return state;
            }
        }
        panic!("timed out waiting for plugin turn");
    }

    #[test]
    fn extensions_capability_lists_types_and_rejects_unknown_toggle() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let listed = call_json(&mut plugin, "extensions_list", &json!({}));
        assert_eq!(listed["ok"], true);
        let type_ids: Vec<&str> = listed["types"]
            .as_array()
            .expect("types")
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert!(type_ids.contains(&"content"));
        assert!(type_ids.contains(&"panel"));
        assert!(type_ids.contains(&"interactive"));
        let extension_ids: Vec<&str> = listed["extensions"]
            .as_array()
            .expect("extensions")
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert!(extension_ids.contains(&"agent/produced-files"));
        assert!(extension_ids.contains(&"agent/mermaid"));
        assert!(extension_ids.contains(&"agent/question"));
        let question = listed["extensions"]
            .as_array()
            .expect("extensions")
            .iter()
            .find(|item| item["id"] == "agent/question")
            .expect("question");
        assert_eq!(question["type"], "interactive");
        assert_eq!(question["status"], "active");
        let mermaid = listed["extensions"]
            .as_array()
            .expect("extensions")
            .iter()
            .find(|item| item["id"] == "agent/mermaid")
            .expect("mermaid");
        assert_eq!(mermaid["status"], "active");
        assert!(matches!(
            plugin.call(
                "extensions_set_enabled",
                &json!({"id": "missing/extension", "enabled": true})
            ),
            ToolOutcome::Error(_)
        ));
        assert!(matches!(
            plugin.call("extensions_list", &json!({"extra": true})),
            ToolOutcome::Error(_)
        ));
    }

    #[test]
    fn packaged_grilling_skill_mentions_question_fence() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("package/payload/skills/matt-pocock-skills/productivity/grilling/SKILL.md");
        let text = std::fs::read_to_string(&path).expect("packaged grilling skill");
        assert!(text.contains("`question` JSON 围栏"), "{text}");
        assert!(text.contains("没有 `question` 语法时继续使用上面的文本格式"));
    }

    #[test]
    fn enabling_extension_updates_active_session_prompt() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            temp.path().join("extensions.json"),
            r#"{"version":1,"enabled":{"agent/question":false}}"#,
        )
        .expect("enabled file");
        let (base_url, requests) = start_text_model_capture(2);
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            auto_approve: true,
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        call_json(&mut plugin, "chat", &json!({"prompt": "第一轮"}));
        wait_idle(&mut plugin);
        let first = requests.recv().expect("first request");
        assert!(!first.contains("用 question 围栏"), "{first}");

        call_json(
            &mut plugin,
            "extensions_set_enabled",
            &json!({"id": "agent/question", "enabled": true}),
        );
        call_json(&mut plugin, "chat", &json!({"prompt": "第二轮"}));
        wait_idle(&mut plugin);
        let second = requests.recv().expect("second request");
        assert!(second.contains("用 question 围栏"), "{second}");
    }

    #[test]
    fn preferences_toggle_keeps_suggest_tool_registered() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, requests) = start_text_model_capture(1);
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            auto_approve: true,
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let saved = call_json(
            &mut plugin,
            "preferences_set",
            &json!({"suggestionsEnabled": false}),
        );
        assert_eq!(saved["suggestionsEnabled"], false);
        let loaded = call_json(&mut plugin, "preferences_get", &json!({}));
        assert_eq!(loaded["suggestionsEnabled"], false);
        call_json(&mut plugin, "chat", &json!({"prompt": "测试"}));
        wait_idle(&mut plugin);
        let request = requests.recv().expect("model request");
        assert!(
            request.contains("suggest_next_steps"),
            "关闭建议胶囊不应移除工具：{request}"
        );
    }

    #[test]
    fn interaction_chat_validates_persists_and_handles_fork_rewind() {
        const QUESTION: &str = "```question\n{\"id\":\"deploy-mode\",\"title\":\"选择部署方式\",\"options\":[{\"id\":\"docker\",\"label\":\"Docker 部署\"},{\"id\":\"native\",\"label\":\"原生二进制\"}]}\n```\n\n```question\n{\"id\":\"features\",\"title\":\"需要哪些功能\",\"multiple\":true,\"options\":[{\"id\":\"logs\",\"label\":\"日志\"},{\"id\":\"metrics\",\"label\":\"指标\"},{\"id\":\"alerts\",\"label\":\"告警\"}]}\n```";
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, requests) = start_interaction_model(QUESTION.to_string());
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        call_json(&mut plugin, "chat", &json!({"prompt": "请提问"}));
        let state = wait_idle(&mut plugin);
        let messages = state["messages"].as_array().expect("messages");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1]["role"], "assistant");
        assert!(messages[1]["content"]
            .as_str()
            .unwrap_or("")
            .contains("\"deploy-mode\""));
        let _ = requests.recv().expect("question request");

        let response = json!([{
            "kind": "question",
            "interactionId": "deploy-mode",
            "sourceMessageIndex": 1,
            "selected": ["docker"]
        }]);
        for (bad, expected) in [
            (
                json!([{"kind":"question","interactionId":"deploy-mode","sourceMessageIndex":1,"selected":["nope"]}]),
                "选项不存在",
            ),
            (
                json!([{"kind":"question","interactionId":"deploy-mode","sourceMessageIndex":1,"selected":["docker","native"]}]),
                "单选题",
            ),
            (
                json!([{"kind":"question","interactionId":"missing","sourceMessageIndex":1,"selected":["docker"]}]),
                "不包含提问",
            ),
            (
                json!([{"kind":"ghost","interactionId":"deploy-mode","sourceMessageIndex":1,"selected":["docker"]}]),
                "未知交互类型",
            ),
            (
                json!([{"kind":"question","interactionId":"deploy-mode","sourceMessageIndex":99,"selected":["docker"]}]),
                "来源消息不存在",
            ),
            (
                json!([{"kind":"question","interactionId":"deploy-mode","sourceMessageIndex":1,"selected":["docker"],"dom":"<input>"}]),
                "结构无效",
            ),
        ] {
            let error = match plugin.call("chat", &json!({"prompt":"","interaction_responses":bad})) {
                ToolOutcome::Error(message) => message,
                _ => panic!("expected error, got unexpected outcome"),
            };
            assert!(error.contains(expected), "{expected} not in {error}");
        }

        let chat = call_json(
            &mut plugin,
            "chat",
            &json!({"prompt":"", "interaction_responses": response}),
        );
        assert_eq!(chat["accepted"], true);
        let state = wait_idle(&mut plugin);
        let messages = state["messages"].as_array().expect("messages");
        assert_eq!(messages.len(), 4);
        let answer = &messages[2];
        assert_eq!(answer["role"], "user");
        assert_eq!(answer["interaction_responses"], response);
        let content = answer["content"].as_str().expect("content");
        assert!(content.contains("[交互选择]"), "{content}");
        assert!(content.contains("\"selected\":[\"docker\"]"), "{content}");
        assert!(!content.contains("Docker 部署"), "{content}");
        assert!(!content.contains("选择部署方式"), "{content}");
        let request = requests.recv().expect("selection request");
        assert!(request.contains("[交互选择]"), "{request}");
        assert!(request.contains("docker"), "{request}");
        assert!(!request.contains("interaction_responses"), "{request}");

        let duplicate = match plugin.call(
            "chat",
            &json!({"prompt":"", "interaction_responses": response}),
        ) {
            ToolOutcome::Error(message) => message,
            _ => panic!("expected expired error, got unexpected outcome"),
        };
        assert!(duplicate.contains("已提交或已过期"), "{duplicate}");

        let fork = call_json(
            &mut plugin,
            "session_fork",
            &json!({"session_id": state["session_id"]}),
        );
        let fork_id = fork["session_id"].as_str().expect("fork id").to_string();
        let fork_state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(fork_state["session_id"], fork_id);
        assert_eq!(fork_state["messages"][2]["interaction_responses"], response);
        let expired_in_fork = match plugin.call(
            "chat",
            &json!({"prompt":"", "interaction_responses": response}),
        ) {
            ToolOutcome::Error(message) => message,
            _ => panic!("expected expired in fork, got unexpected outcome"),
        };
        assert!(expired_in_fork.contains("已提交或已过期"), "{expired_in_fork}");

        call_json(
            &mut plugin,
            "session_rewind",
            &json!({"session_id": fork_id, "turn": 2}),
        );
        let rewound = call_json(&mut plugin, "state", &json!({}));
        let rewound_messages = rewound["messages"].as_array().expect("rewound messages");
        assert_eq!(rewound_messages.len(), 2);
        assert!(rewound_messages[1]["content"]
            .as_str()
            .unwrap_or("")
            .contains("\"deploy-mode\""));
        let retried = call_json(
            &mut plugin,
            "chat",
            &json!({"prompt":"", "interaction_responses": response}),
        );
        assert_eq!(retried["accepted"], true);
        let after_rewind = wait_idle(&mut plugin);
        let after_messages = after_rewind["messages"].as_array().expect("messages");
        assert_eq!(after_messages.len(), 4);
        assert_eq!(after_messages[2]["interaction_responses"], response);
        let _ = requests.recv().expect("rewind selection request");
    }

    #[test]
    fn trim_keeps_interaction_responses_in_retained_messages() {
        let mut user = Message::user("");
        user.metadata = Some(InteractionKindRegistry::metadata_value(&[crate::interactions::InteractionResponse {
            kind: "question".into(),
            interaction_id: "deploy-mode".into(),
            source_message_index: 0,
            selected: vec!["docker".into()],
        }]));
        let messages = Value::Array(vec![
            crate::events::message_json(&user),
            crate::events::message_json(&Message::user("x".repeat(30_000))),
        ]);
        let (trimmed, offset, _) = trim_messages_for_frame(messages);
        assert_eq!(offset, 0);
        let items = trimmed.as_array().expect("trimmed");
        assert!(items
            .iter()
            .any(|message| message["interaction_responses"][0]["selected"][0] == "docker"));
    }

    #[test]
    fn plugin_chat_runs_agent_core_tool_and_returns_transcript() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_mock_model(),
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let initial = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(initial["messages"], json!([]));

        let chat = call_json(&mut plugin, "chat", &json!({"prompt": "WRITE_FILE_TEST"}));
        assert_eq!(chat["accepted"], true);
        let state = wait_idle(&mut plugin);
        let messages = state["messages"].as_array().expect("messages");
        assert!(messages.iter().any(|message| message["role"] == "tool"
            && message["content"]
                .as_str()
                .unwrap_or("")
                .contains("hello.txt")));
        assert!(messages
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));
        assert_eq!(
            std::fs::read_to_string(
                temp.path()
                    .join("workspace")
                    .join("default")
                    .join("hello.txt")
            )
            .expect("workspace file"),
            "hello\n"
        );
        assert_eq!(state["usage"], usage_json(&Usage::new(7, 7)));
        let audit = call_json(
            &mut plugin,
            "session_audit",
            &json!({"session_id": state["session_id"]}),
        );
        assert!(audit["entries"]
            .as_array()
            .expect("audit")
            .iter()
            .any(|entry| entry["tool_name"] == "write_file" && entry["permission"] == "write"));
        let page = call_json(
            &mut plugin,
            "session_view",
            &json!({"session_id": state["session_id"], "offset": 0, "limit": 1}),
        );
        assert_eq!(page["messages"].as_array().expect("page").len(), 1);
        assert!(page["message_total"].as_u64().unwrap_or(0) >= 2);
        assert_eq!(page["has_more"], true);
        let export = call_json(
            &mut plugin,
            "session_export",
            &json!({"session_id": state["session_id"], "format": "markdown"}),
        );
        assert!(export["content"]
            .as_str()
            .expect("markdown")
            .starts_with("# "));
        assert!(export["filename"]
            .as_str()
            .expect("filename")
            .ends_with(".md"));
        let session_id = state["session_id"].as_str().expect("session id");
        assert!(temp
            .path()
            .join("session-index")
            .join(format!("{session_id}.json"))
            .is_file());
        let attachment_dir = temp
            .path()
            .join("workspace")
            .join("default")
            .join("attachments")
            .join("session-x");
        std::fs::create_dir_all(&attachment_dir).expect("attachment dir");
        std::fs::write(attachment_dir.join("upload.png"), b"png").expect("attachment file");
        let files = call_json(&mut plugin, "file_suggest", &json!({"query": ""}));
        let suggested = files["files"].as_array().expect("files");
        assert!(suggested
            .iter()
            .any(|file| file.as_str() == Some("hello.txt")));
        assert!(suggested
            .iter()
            .all(|file| !file.as_str().unwrap_or("").contains("attachments")));
        assert!(suggested
            .iter()
            .all(|file| !file.as_str().unwrap_or("").starts_with("default/")));
        call_json(
            &mut plugin,
            "session_rewind",
            &json!({"session_id": state["session_id"], "turn": 1}),
        );
        let rewound = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(rewound["messages"], json!([]));
        assert!(state["last_user_at"].as_u64().is_some());
        assert_eq!(
            state["user_message_times"]
                .as_array()
                .expect("user times")
                .len(),
            1
        );
    }

    #[test]
    fn plugin_chat_sends_image_attachment_as_image_url_content() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, receiver) = start_image_model();
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        let blob_path = temp.path().join("pixel.png.blob");
        std::fs::write(&blob_path, [1_u8, 2, 3, 4]).expect("blob file");
        let upload = call_json(
            &mut plugin,
            "attachment_upload",
            &json!({
                "session_id": session_id,
                "name": "pixel.png",
                "mime": "image/png",
                "blob": {
                    "$blob": "sha256:pixel",
                    "path": blob_path.to_string_lossy(),
                    "size": 4
                }
            }),
        );
        assert_eq!(upload["attachment"]["kind"], "image");
        let attachment_path = upload["attachment"]["path"]
            .as_str()
            .expect("attachment path")
            .to_string();
        assert!(temp.path().join(&attachment_path).is_file());
        assert!(!temp
            .path()
            .join("workspace")
            .join("default")
            .join(&attachment_path)
            .exists());
        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "look", "attachments": [upload["attachment"]]}),
        );
        let state = wait_idle(&mut plugin);
        let request = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("model request");
        assert!(request.contains("\"type\":\"image_url\""), "{request}");
        assert!(
            request.contains("data:image/png;base64,AQIDBA=="),
            "{request}"
        );
        assert_eq!(state["messages"][0]["image_count"], 1);
        std::fs::remove_file(temp.path().join(&attachment_path)).expect("remove attachment");
        let preview = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": session_id, "path": attachment_path}),
        );
        assert_eq!(preview["ok"], true);
        assert_eq!(preview["kind"], "image");
        assert_eq!(preview["data_url"], "data:image/png;base64,AQIDBA==");
    }

    #[test]
    fn session_new_reuses_existing_empty_session_in_project() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let first_id = state["session_id"].as_str().expect("first id").to_string();
        let reused_active = call_json(&mut plugin, "session_new", &json!({}));
        assert_eq!(reused_active["session_id"], first_id);
        assert_eq!(reused_active["reused"], true);
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        assert_eq!(list["sessions"].as_array().expect("sessions").len(), 1);

        call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
        let project = call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        let project_id = project["session_id"].as_str().expect("project id").to_string();
        assert_eq!(project["reused"], false);
        assert_ne!(project_id, first_id);
        call_json(
            &mut plugin,
            "session_switch",
            &json!({"session_id": first_id}),
        );
        let reused_project = call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        assert_eq!(reused_project["session_id"], project_id);
        assert_eq!(reused_project["reused"], true);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], project_id);
        assert_eq!(state["project"], "proj-b");
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        assert_eq!(list["sessions"].as_array().expect("sessions").len(), 2);
    }

    #[test]
    fn state_and_status_expose_running_turn_start() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let _ = call_json(&mut plugin, "state", &json!({}));
        plugin.runtime.block_on(async {
            let mut state = plugin.state.lock().await;
            let active = state.active.as_mut().expect("active");
            active.running = true;
            active.turn_started_at_ms = Some(1_234_567_890);
        });
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["running"], true);
        assert_eq!(state["turn_started_at_ms"], 1_234_567_890_u64);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["running"], true);
        assert_eq!(status["turn_started_at_ms"], 1_234_567_890_u64);
    }

    #[test]
    fn status_reports_persisted_active_session_before_resume() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let first_id = {
            let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
            let state = call_json(&mut plugin, "state", &json!({}));
            state["session_id"].as_str().expect("session id").to_string()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("restored");
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["session_id"], first_id);
        assert_eq!(status["running"], false);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], first_id);
        assert_eq!(state["running"], false);
    }

    #[test]
    fn session_new_accepts_explicit_title_and_rejects_invalid_title() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let created = call_json(
            &mut plugin,
            "session_new",
            &json!({"title": "为 pdf-edit 添加 PDF 在线编辑页面"}),
        );
        assert_eq!(created["ok"], true);
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        let current = &list["sessions"][0];
        assert_eq!(current["title"], "为 pdf-edit 添加 PDF 在线编辑页面");
        let error = match plugin.call("session_new", &json!({"title": "  "})) {
            ToolOutcome::Error(message) => message,
            _ => panic!("empty title should be rejected"),
        };
        assert!(error.contains("title"), "{error}");
        let error = match plugin.call("session_new", &json!({"title": "x".repeat(161)})) {
            ToolOutcome::Error(message) => message,
            _ => panic!("long title should be rejected"),
        };
        assert!(error.contains("title"), "{error}");
    }

    fn start_title_aware_model() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        thread::spawn(move || {
            for stream in listener.incoming().take(4) {
                let mut stream = stream.expect("accept");
                let request = read_request(&mut stream);
                let body = if request.contains("会话标题生成器") {
                    text_sse("为 pdf-edit 添加 PDF 编辑页面")
                } else {
                    text_sse("done")
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        format!("http://{address}/v1")
    }

    #[test]
    fn first_prompt_generates_title_after_run_starts() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_title_aware_model(),
            model: "mock-model".to_string(),
            api_key: "test-key".to_string(),
            auto_approve: true,
            host_tools: false,
            web_tools: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let accepted = match plugin.call(
            "chat",
            &json!({"prompt": "请帮我讨论一个需求。\n\n需求描述：为 pdf-edit 添加 PDF 编辑页面"}),
        ) {
            ToolOutcome::Text(text) => serde_json::from_str::<Value>(&text).expect("json"),
            ToolOutcome::Error(error) => panic!("chat error: {error}"),
            _ => panic!("chat returned unexpected outcome"),
        };
        assert_eq!(accepted["accepted"], true);
        wait_idle(&mut plugin);
        let mut title = String::new();
        for _ in 0..100 {
            let list = call_json(&mut plugin, "sessions_list", &json!({}));
            title = list["sessions"][0]["title"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if title == "为 pdf-edit 添加 PDF 编辑页面" {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(title, "为 pdf-edit 添加 PDF 编辑页面");
    }

    fn start_blocking_compact_model() -> (
        String,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
        let address = listener.local_addr().expect("mock address");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            for (index, stream) in listener.incoming().take(2).enumerate() {
                let mut stream = stream.expect("accept");
                let _ = read_request(&mut stream);
                if index == 1 {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv_timeout(Duration::from_secs(2));
                }
                let body = text_sse(if index == 0 { "done" } else { "SUMMARY" });
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
                );
                stream
                    .write_all(response.as_bytes())
                    .expect("write mock response");
                stream.flush().expect("flush");
            }
        });
        (format!("http://{address}/v1"), entered_rx, release_tx)
    }

    #[test]
    fn compact_runs_in_background_and_allows_switching_sessions() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, summary_entered, release_summary) = start_blocking_compact_model();
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            keep_recent_messages: 1,
            min_reclaim_tokens: 1,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let initial = call_json(&mut plugin, "state", &json!({}));
        let session_a = initial["session_id"].as_str().expect("session a").to_string();
        call_json(&mut plugin, "chat", &json!({"prompt": "hello"}));
        wait_idle(&mut plugin);
        call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
        let session_b = call_json(
            &mut plugin,
            "session_new",
            &json!({"project": "proj-b"}),
        )["session_id"]
            .as_str()
            .expect("session b")
            .to_string();
        call_json(
            &mut plugin,
            "session_switch",
            &json!({"session_id": session_a}),
        );
        let started = std::time::Instant::now();
        let compact_accepted = call_json(&mut plugin, "chat", &json!({"prompt": "/compact"}));
        assert_eq!(compact_accepted["accepted"], true);
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "compact chat should return without waiting for summary"
        );
        summary_entered
            .recv_timeout(Duration::from_secs(2))
            .expect("compact summary request should start");
        let switched = call_json(
            &mut plugin,
            "session_switch",
            &json!({"session_id": session_b}),
        );
        assert_eq!(switched["ok"], true);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], session_b);
        let _ = release_summary.send(());
    }

    #[test]
    fn session_new_inherits_active_session_policy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let first_id = state["session_id"].as_str().expect("first id").to_string();
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": first_id, "mode": "full_access", "auto_approve": false}),
        );
        call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
        let created = call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        assert_eq!(created["reused"], false);
        assert_ne!(created["session_id"], first_id);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], created["session_id"]);
        assert_eq!(state["agent_mode"], "full_access");
        assert_eq!(state["session_auto_approve"], false);
    }

    #[test]
    fn session_delete_active_switches_to_next_session() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let first_id = state["session_id"].as_str().expect("first id").to_string();
        let first = parse_session_id(&first_id).expect("first session id");
        plugin.runtime.block_on(async {
            plugin
                .store
                .append(
                    first,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::User,
                            content: StoredContent::Text {
                                text: "第一条会话".to_string(),
                            },
                            reasoning_content: None,
                            reasoning_signature: None,
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                            images: Vec::new(),
                            tool_references: Vec::new(),
                            metadata: None,
                        },
                    },
                )
                .await
                .expect("append first session message");
        });
        let created = call_json(&mut plugin, "session_new", &json!({}));
        let active_id = created["session_id"].as_str().expect("new session id").to_string();
        assert_ne!(active_id, first_id);
        assert!(call_json(&mut plugin, "state", &json!({}))["messages"]
            .as_array()
            .expect("new session messages")
            .is_empty());
        let deleted = call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": active_id}),
        );
        assert_eq!(deleted["deleted"], true);
        assert_eq!(deleted["session_id"], first_id);
        assert_eq!(deleted["previous_session_id"], active_id);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], first_id);
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        let sessions = list["sessions"].as_array().expect("sessions");
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["id"], first_id);
    }

    #[test]
    fn plugin_manages_sessions_and_restores_active_after_restart() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let first_id = {
            let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
            let state = call_json(&mut plugin, "state", &json!({}));
            let first_id = state["session_id"].as_str().expect("first id").to_string();
            let reused = call_json(&mut plugin, "session_new", &json!({}));
            assert_eq!(reused["session_id"], first_id);
            assert_eq!(reused["reused"], true);
            call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
            let second = call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
            let second_id = second["session_id"]
                .as_str()
                .expect("second id")
                .to_string();
            assert_ne!(first_id, second_id);

            call_json(
                &mut plugin,
                "session_rename",
                &json!({"session_id": first_id, "title": "第一会话"}),
            );
            call_json(
                &mut plugin,
                "session_archive",
                &json!({"session_id": first_id}),
            );
            let list = call_json(&mut plugin, "sessions_list", &json!({}));
            let sessions = list["sessions"].as_array().expect("sessions");
            assert!(sessions.iter().any(|session| {
                session["id"] == first_id
                    && session["title"] == "第一会话"
                    && session["archived"] == true
            }));
            call_json(
                &mut plugin,
                "session_unarchive",
                &json!({"session_id": first_id}),
            );
            let switch = call_json(
                &mut plugin,
                "session_switch",
                &json!({"session_id": first_id}),
            );
            assert_eq!(switch["session_id"], first_id);
            let state = call_json(&mut plugin, "state", &json!({}));
            assert_eq!(state["session_id"], first_id);
            first_id
        };
        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut restored, "state", &json!({}));
        assert_eq!(state["session_id"], first_id);
        let sessions = state["sessions"].as_array().expect("sessions");
        assert!(sessions
            .iter()
            .any(|session| session["id"] == first_id && session["title"] == "第一会话"));
    }

    #[test]
    fn turn_summaries_and_paging_follow_ui_contract() {
        let mut messages = Vec::new();
        for index in 1..=35 {
            messages.push(Message::user(format!("prompt {index}")));
            messages.push(Message::assistant(format!("answer {index}")));
        }
        let turns = collect_turns(&messages);
        assert_eq!(turns.len(), 35);
        let (page, has_more) = page_turns(&turns, None, 20);
        assert_eq!(page.first().expect("first").turn, 16);
        assert_eq!(page.last().expect("last").turn, 35);
        assert!(has_more);
        let (older, has_more) = page_turns(&turns, Some(16), 10);
        assert_eq!(older.first().expect("first older").turn, 6);
        assert_eq!(older.last().expect("last older").turn, 15);
        assert!(has_more);
        let (oldest, has_more) = page_turns(&turns, Some(6), 10);
        assert_eq!(oldest.first().expect("oldest first").turn, 1);
        assert_eq!(oldest.last().expect("oldest last").turn, 5);
        assert!(!has_more);

        let messages = vec![
            Message::system("<skill_content name=\"ask-matt\">secret</skill_content>"),
            Message::user("  hello\n  world  ".repeat(20)),
            Message::assistant("  line1\n line2 ".repeat(30)),
            Message::tool("call-1", "tool output"),
            Message::assistant("last answer"),
        ];
        let turns = collect_turns(&messages);
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].turn, 1);
        assert!(turns[0].prompt.chars().count() <= TURN_PROMPT_PREVIEW_LIMIT);
        assert!(turns[0].prompt.ends_with('…'));
        assert_eq!(turns[0].response, "last answer");
    }

    #[test]
    fn plugin_projects_sessions_and_delete_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let default_session = state["session_id"]
            .as_str()
            .expect("default id")
            .to_string();
        assert_eq!(state["project"], "default");
        assert!(temp.path().join("workspace").join("default").is_dir());
        let view = call_json(
            &mut plugin,
            "session_view",
            &json!({"session_id": state["session_id"]}),
        );
        assert_eq!(view["read_only"], false);
        assert_eq!(view["messages"], json!([]));
        let subagents = call_json(&mut plugin, "subagent_children", &json!({}));
        assert_eq!(subagents["children"], json!([]));
        assert_eq!(subagents["pending"], json!([]));
        let tasks = call_json(&mut plugin, "background_tasks", &json!({}));
        assert_eq!(tasks["tasks"], json!([]));

        let created = call_json(&mut plugin, "project_create", &json!({"name": "proj-a"}));
        assert_eq!(created["project"]["name"], "proj-a");
        assert!(temp.path().join("workspace").join("proj-a").is_dir());
        for bad in ["../escape", "a/b", "CON", "", "bad|name"] {
            let ToolOutcome::Error(_) = plugin.call("project_create", &json!({"name": bad})) else {
                panic!("project_create should reject {bad:?}");
            };
        }
        let ToolOutcome::Error(_) = plugin.call("project_create", &json!({"name": "proj-a"}))
        else {
            panic!("duplicate project should fail");
        };

        let new = call_json(&mut plugin, "session_new", &json!({"project": "proj-a"}));
        let project_session = new["session_id"].as_str().expect("project id").to_string();
        assert_eq!(new["project"], "proj-a");
        assert!(new["workspace"]
            .as_str()
            .expect("workspace")
            .ends_with("proj-a"));
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        let sessions = list["sessions"].as_array().expect("sessions");
        assert!(sessions
            .iter()
            .any(|session| { session["id"] == project_session && session["project"] == "proj-a" }));
        assert!(sessions.iter().any(|session| {
            session["id"] == default_session && session["project"] == "default"
        }));

        let deleted = call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": default_session}),
        );
        assert_eq!(deleted["deleted"], true);
        let list = call_json(&mut plugin, "sessions_list", &json!({}));
        assert!(list["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|session| session["id"] != default_session));

        let deleted_active = call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": project_session}),
        );
        assert_eq!(deleted_active["deleted"], true);
        let replacement = deleted_active["session_id"]
            .as_str()
            .expect("replacement id")
            .to_string();
        assert_ne!(replacement, project_session);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], replacement);
        assert_eq!(state["project"], "proj-a");

        let ToolOutcome::Error(_) =
            plugin.call("session_new", &json!({"project": "missing-project"}))
        else {
            panic!("missing project should fail");
        };
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], replacement);
        assert_eq!(state["project"], "proj-a");
    }

    #[test]
    fn subagent_children_dedupe_prefers_completed_or_newest() {
        let out = dedupe_subagent_children(vec![
            json!({"id": "1", "title": "Spec 审查", "prompt": "P", "status": "interrupted"}),
            json!({"id": "2", "title": "Spec 审查", "prompt": "P", "status": "done"}),
            json!({"id": "3", "title": "Standards", "prompt": "Q", "status": "interrupted"}),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["id"], "2");
        assert_eq!(out[1]["id"], "3");
        let out = dedupe_subagent_children(vec![
            json!({"id": "5", "title": "X", "prompt": "P", "status": "interrupted"}),
            json!({"id": "6", "title": "X", "prompt": "P", "status": "interrupted"}),
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["id"], "6");
    }

    #[test]
    fn child_session_status_uses_tail_outcome() {
        let message_record = |role: Role, tool_calls: Vec<agent_core::ToolCall>| SessionRecord::Message {
            turn_id: TurnId::from(1),
            message: StoredMessage {
                role,
                content: StoredContent::Text {
                    text: "content".to_string(),
                },
                reasoning_content: None,
                reasoning_signature: None,
                tool_calls,
                tool_call_id: None,
                images: Vec::new(),
                tool_references: Vec::new(),
                metadata: None,
            },
        };
        let final_assistant = message_record(Role::Assistant, Vec::new());
        let tool_call_assistant = message_record(
            Role::Assistant,
            vec![agent_core::ToolCall::new("call-1", "grep", "{}")],
        );
        let error = SessionRecord::Error {
            turn_id: TurnId::from(1),
            message: "上下文超过上限".to_string(),
        };
        let summary = SessionRecord::Summary {
            turn_id: TurnId::from(1),
            content: "summary".to_string(),
            active_state: None,
            retained_from: 0,
        };
        let usage = SessionRecord::Usage {
            turn_id: TurnId::from(1),
            usage: agent_core::Usage::new(1, 1),
        };
        assert_eq!(child_session_status(&[]), "interrupted");
        assert_eq!(child_session_status(&[final_assistant.clone()]), "done");
        assert_eq!(
            child_session_status(&[final_assistant.clone(), usage.clone()]),
            "done"
        );
        assert_eq!(
            child_session_status(&[tool_call_assistant, usage.clone()]),
            "interrupted"
        );
        assert_eq!(
            child_session_status(&[final_assistant.clone(), error]),
            "failed"
        );
        assert_eq!(
            child_session_status(&[final_assistant, summary]),
            "interrupted"
        );
    }

    #[test]
    fn subagent_references_split_completed_and_pending_children() {
        let mut assistant = Message::assistant("calling");
        assistant.tool_calls.push(agent_core::ToolCall::new(
            "call-1",
            "subagent",
            r#"{"prompt":"inspect project","access":"read","name":"Inspect project"}"#,
        ));
        let tool = Message::tool("call-1", r#"{"session_id":"42","output":"done"}"#);
        let mut pending = Message::assistant("calling another");
        pending.tool_calls.push(agent_core::ToolCall::new(
            "call-2",
            "subagent",
            r#"{"prompt":"review code","access":"read"}"#,
        ));
        let (children, pending_refs) = subagent_references(&[assistant, tool, pending]);
        assert_eq!(
            children,
            vec![SubagentReference {
                id: Some("42".to_string()),
                prompt: "inspect project".to_string(),
                name: Some("Inspect project".to_string()),
                order: 0,
            }]
        );
        assert_eq!(
            pending_refs,
            vec![SubagentReference {
                id: None,
                prompt: "review code".to_string(),
                name: None,
                order: 1,
            }]
        );
        assert_eq!(subagent_title(Some("Inspect project"), "ignored"), "Inspect project");
        assert_eq!(
            subagent_title(
                None,
                "You are a code-review sub-agent doing the STANDARDS axis only. Work in repo"
            ),
            "审查 · STANDARDS"
        );
        assert!(
            subagent_title(
                None,
                "You are a research agent. Investigate a question against PRIMARY sources."
            )
            .starts_with("Investigate a question")
        );
    }

    #[test]
    fn subagent_references_preserve_spawn_order() {
        let mut assistant = Message::assistant("calling two review agents");
        assistant.tool_calls.push(agent_core::ToolCall::new(
            "call-a",
            "subagent",
            r#"{"prompt":"first review","access":"read"}"#,
        ));
        assistant.tool_calls.push(agent_core::ToolCall::new(
            "call-b",
            "subagent",
            r#"{"prompt":"second review","access":"read"}"#,
        ));
        let (children, pending_refs) = subagent_references(&[assistant]);
        assert!(children.is_empty());
        assert_eq!(
            pending_refs
                .iter()
                .map(|item| (item.prompt.as_str(), item.order))
                .collect::<Vec<_>>(),
            vec![("first review", 0), ("second review", 1)]
        );
    }

    #[test]
    fn subagent_sessions_are_hidden_from_sidebar_and_linked_in_main() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_id = parse_session_id(state["session_id"].as_str().expect("parent"))
            .expect("parse parent");
        let workspace = temp.path().join("workspace").join("default");
        let linked_id = SessionId::from(8080);
        let orphan_id = SessionId::from(8081);
        let orphan_prompt = "You are a code-review sub-agent doing the STANDARDS axis only.";
        plugin.runtime.block_on(async {
            plugin
                .store
                .create_session(SessionMeta {
                    id: linked_id,
                    workspace: workspace.clone(),
                    access: SessionAccess::ReadOnly,
                    root_session_id: Some(parent_id),
                })
                .await
                .expect("create linked child");
            plugin
                .store
                .append(
                    linked_id,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::User,
                            content: StoredContent::Text {
                                text: "linked child task".to_string(),
                            },
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                            images: Vec::new(),
                            tool_references: Vec::new(),
                            metadata: None,
                        
                        reasoning_content: None,
                        reasoning_signature: None,},
                    },
                )
                .await
                .expect("append linked prompt");
            plugin
                .store
                .create_session(SessionMeta {
                    id: orphan_id,
                    workspace: workspace.clone(),
                    access: SessionAccess::ReadOnly,
                    root_session_id: None,
                })
                .await
                .expect("create orphan child");
            plugin
                .store
                .append(
                    orphan_id,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::User,
                            content: StoredContent::Text {
                                text: orphan_prompt.to_string(),
                            },
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                            images: Vec::new(),
                            tool_references: Vec::new(),
                            metadata: None,
                        
                        reasoning_content: None,
                        reasoning_signature: None,},
                    },
                )
                .await
                .expect("append orphan prompt");
            plugin
                .store
                .append(
                    parent_id,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::Assistant,
                            content: StoredContent::Text {
                                text: String::new(),
                            },
                            tool_calls: vec![agent_core::ToolCall::new(
                                "call-orphan",
                                "subagent",
                                json!({
                                    "prompt": orphan_prompt,
                                    "access": "read",
                                    "name": "Standards 审查 孤儿"
                                })
                                .to_string(),
                            )],
                            tool_call_id: None,
                            images: Vec::new(),
                            tool_references: Vec::new(),
                            metadata: None,
                        
                        reasoning_content: None,
                        reasoning_signature: None,},
                    },
                )
                .await
                .expect("append parent subagent call");
            let metas = plugin.store.list_sessions().expect("list metas");
            let linked = metas
                .iter()
                .find(|meta| meta.id == linked_id)
                .expect("linked meta");
            assert_eq!(linked.root_session_id, Some(parent_id));
        });
        let state = call_json(&mut plugin, "state", &json!({}));
        let sessions = state["sessions"].as_array().expect("sessions");
        assert!(sessions
            .iter()
            .any(|session| session["id"] == parent_id.to_string()));
        assert!(!sessions
            .iter()
            .any(|session| session["id"] == linked_id.to_string()));
        assert!(!sessions
            .iter()
            .any(|session| session["id"] == orphan_id.to_string()));
        for query in ["linked child task", "code-review sub-agent"] {
            let search = call_json(
                &mut plugin,
                "session_search",
                &json!({"query": query}),
            );
            let hits = search["sessions"].as_array().expect("search results");
            assert!(hits.iter().all(|item| {
                item["id"] != linked_id.to_string() && item["id"] != orphan_id.to_string()
            }));
        }
        let children = call_json(&mut plugin, "subagent_children", &json!({}));
        let ids: Vec<&str> = children["children"]
            .as_array()
            .expect("children")
            .iter()
            .filter_map(|child| child["id"].as_str())
            .collect();
        assert!(ids.contains(&linked_id.to_string().as_str()));
        assert!(ids.contains(&orphan_id.to_string().as_str()));
        let orphan = children["children"]
            .as_array()
            .expect("children")
            .iter()
            .find(|child| child["id"] == orphan_id.to_string())
            .expect("orphan child");
        assert_eq!(orphan["title"], "Standards 审查 孤儿");
    }

    #[test]
    fn deleted_subagent_logs_do_not_stay_in_sidebar_count() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_id = parse_session_id(state["session_id"].as_str().expect("parent id"))
            .expect("parse parent");
        let child_id = SessionId::from(1);
        plugin
            .runtime
            .block_on(async {
                plugin
                    .store
                    .create_session(SessionMeta {
                        id: child_id,
                        workspace: plugin.workspace.clone(),
                        access: SessionAccess::ReadOnly,
                        root_session_id: Some(parent_id),
                    })
                    .await
                    .expect("create child");
                plugin
                    .store
                    .append(
                        child_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::User,
                                content: StoredContent::Text {
                                    text: "deleted child task".to_string(),
                                },
                                reasoning_content: None,
                                reasoning_signature: None,
                                tool_calls: Vec::new(),
                                tool_call_id: None,
                                images: Vec::new(),
                                tool_references: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append child prompt");
                plugin
                    .store
                    .append(
                        parent_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::Assistant,
                                content: StoredContent::Text {
                                    text: String::new(),
                                },
                                reasoning_content: None,
                                reasoning_signature: None,
                                tool_calls: vec![agent_core::ToolCall::new(
                                    "call-child",
                                    "subagent",
                                    json!({"prompt": "deleted child task", "access": "read"})
                                        .to_string(),
                                )],
                                tool_call_id: None,
                                images: Vec::new(),
                                tool_references: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append parent call");
                plugin
                    .store
                    .append(
                        parent_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::Tool,
                                content: StoredContent::Text {
                                    text: json!({"session_id": child_id.to_string()}).to_string(),
                                },
                                reasoning_content: None,
                                reasoning_signature: None,
                                tool_calls: Vec::new(),
                                tool_call_id: Some("call-child".to_string()),
                                images: Vec::new(),
                                tool_references: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append parent tool result");
                plugin
                    .store
                    .delete_session(child_id)
                    .await
                    .expect("delete child");
            });
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent = state["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|session| session["id"] == parent_id.to_string())
            .expect("parent session");
        assert_eq!(parent["subagent_count"], 0);
        let children = call_json(&mut plugin, "subagent_children", &json!({}));
        assert!(children["children"].as_array().expect("children").is_empty());
    }

    #[test]
    fn subagent_children_reports_running_child_as_pending() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_id = parse_session_id(state["session_id"].as_str().expect("session id"))
            .expect("parse parent");
        let workspace = plugin.workspace.clone();
        let child_id = parse_session_id("1797849999999999999").expect("parse child");
        let prompt = "running child prompt";
        let tool_call = agent_core::ToolCall::new(
            "call-live",
            "subagent",
            json!({"prompt": prompt, "access": "read", "name": "运行中的子代理"}).to_string(),
        );
        plugin
            .runtime
            .block_on(async {
                plugin
                    .store
                    .append(
                        parent_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::Assistant,
                                content: StoredContent::Text {
                                    text: String::new(),
                                },
                                reasoning_content: None,
                                reasoning_signature: None,
                                tool_calls: vec![tool_call],
                                tool_call_id: None,
                                images: Vec::new(),
                                tool_references: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append parent tool call");
                plugin
                    .store
                    .create_session(SessionMeta {
                        id: child_id,
                        workspace: workspace.clone(),
                        access: SessionAccess::ReadOnly,
                        root_session_id: Some(parent_id),
                    })
                    .await
                    .expect("create child");
                plugin
                    .store
                    .append(
                        child_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::User,
                                content: StoredContent::Text {
                                    text: prompt.to_string(),
                                },
                                reasoning_content: None,
                                reasoning_signature: None,
                                tool_calls: Vec::new(),
                                tool_call_id: None,
                                images: Vec::new(),
                                tool_references: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append child user");
                plugin
                    .store
                    .append(
                        child_id,
                        SessionRecord::Message {
                            turn_id: TurnId::from(1),
                            message: StoredMessage {
                                role: Role::Assistant,
                                content: StoredContent::Text {
                                    text: String::new(),
                                },
                                reasoning_content: None,
                                reasoning_signature: None,
                                tool_calls: vec![agent_core::ToolCall::new(
                                    "call-child",
                                    "read_file",
                                    r#"{"path":"a.txt"}"#,
                                )],
                                tool_call_id: None,
                                images: Vec::new(),
                                tool_references: Vec::new(),
                                metadata: None,
                            },
                        },
                    )
                    .await
                    .expect("append child running tool call");
                let mut guard = plugin.state.lock().await;
                guard.active.as_mut().expect("active").running = true;
            });
        let subagents = call_json(&mut plugin, "subagent_children", &json!({}));
        let pending = subagents["pending"].as_array().expect("pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0]["status"], "running");
        assert_eq!(pending[0]["id"], child_id.to_string());
        assert!(subagents["children"]
            .as_array()
            .expect("children")
            .is_empty());
    }

    #[test]
    fn background_tasks_ignore_dangling_pending_when_idle() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = parse_session_id(state["session_id"].as_str().expect("session id"))
            .expect("parse session");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::Message {
                    turn_id: TurnId::from(1),
                    message: StoredMessage {
                        role: Role::Assistant,
                        content: StoredContent::Text {
                            text: String::new(),
                        },
                        tool_calls: vec![agent_core::ToolCall::new(
                            "call-stale",
                            "subagent",
                            r#"{"prompt":"stale task","access":"read"}"#,
                        )],
                        tool_call_id: None,
                        images: Vec::new(),
                        tool_references: Vec::new(),
                        metadata: None,
                    
                    reasoning_content: None,
                    reasoning_signature: None,},
                },
            ))
            .expect("append dangling assistant");
        let subagents = call_json(&mut plugin, "subagent_children", &json!({}));
        assert!(subagents["pending"]
            .as_array()
            .expect("pending")
            .is_empty());
        let tasks = call_json(&mut plugin, "background_tasks", &json!({}));
        assert!(!tasks["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .any(|task| task["id"]
                .as_str()
                .unwrap_or("")
                .starts_with("pending-subagent")));
    }

    #[test]
    fn plugin_context_commands_do_not_add_user_metadata_and_reconcile_old_shift() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        call_json(&mut plugin, "chat", &json!({"prompt": "hello"}));
        wait_idle(&mut plugin);
        call_json(&mut plugin, "chat", &json!({"prompt": "/compact"}));
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(20));
            let current = call_json(&mut plugin, "state", &json!({}));
            if current["running"] == false {
                break;
            }
        }
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(
            state["user_prompts"],
            json!(["hello"]),
            "context commands must not append user metadata"
        );
        assert_eq!(
            state["user_message_times"].as_array().expect("times").len(),
            1
        );
        // 模拟旧版本遗留的 /compact 错位条目，state 应自动修复。
        {
            let mut overrides = plugin
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let entry = overrides
                .sessions
                .get_mut(&session_id)
                .expect("session override");
            entry.user_prompts.push("/compact".to_string());
            entry.user_message_times.push(123);
            entry.user_attachments.push(Vec::new());
        }
        plugin.save_session_overrides().expect("save overrides");
        let repaired = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(repaired["user_prompts"], json!(["hello"]));
        assert_eq!(
            repaired["user_message_times"].as_array().expect("times").len(),
            1
        );
        assert_eq!(
            repaired["user_attachments"].as_array().expect("attachments").len(),
            1
        );
    }

    #[test]
    fn plugin_full_access_allows_writing_outside_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let outside = temp.path().join("outside.txt");
        let config = Config {
            base_url: start_outside_write_model(&outside.to_string_lossy()),
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": state["session_id"], "mode": "full_access"}),
        );
        call_json(&mut plugin, "chat", &json!({"prompt": "写入工作区之外的测试文件"}));
        wait_idle(&mut plugin);
        assert_eq!(
            std::fs::read_to_string(&outside).expect("outside file"),
            "hello outside"
        );
    }

    #[test]
    fn plugin_session_delete_cleans_session_blobs() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = parse_session_id(state["session_id"].as_str().expect("session"))
            .expect("session id");
        let blob_id = plugin.runtime.block_on(async {
            let blob = plugin
                .store
                .write_blob(b"big tool output")
                .await
                .expect("write blob");
            plugin
                .store
                .append(
                    session_id,
                    SessionRecord::Message {
                        turn_id: TurnId::from(1),
                        message: StoredMessage {
                            role: Role::Tool,
                            content: StoredContent::Blob {
                                blob_id: blob.clone(),
                                bytes: 15,
                            },
                            tool_calls: Vec::new(),
                            tool_call_id: Some("call-blob".to_string()),
                            images: Vec::new(),
                            tool_references: Vec::new(),
                            metadata: None,
                        
                        reasoning_content: None,
                        reasoning_signature: None,},
                    },
                )
                .await
                .expect("append blob message");
            blob
        });
        assert!(plugin
            .store
            .root()
            .join("blobs")
            .join(blob_id.as_str())
            .is_file());
        call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": session_id.to_string()}),
        );
        assert!(!plugin
            .store
            .root()
            .join("blobs")
            .join(blob_id.as_str())
            .is_file());
    }

    #[test]
    fn plugin_session_delete_cleans_session_attachments() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_a = state["session_id"].as_str().expect("session").to_string();
        let upload = |plugin: &mut AgentPlugin, session: &str, name: &str, text: &str| {
            let blob_path = temp.path().join(format!("blob-{name}"));
            std::fs::write(&blob_path, text).expect("blob file");
            call_json(
                plugin,
                "attachment_upload",
                &json!({
                    "session_id": session,
                    "name": name,
                    "mime": "text/plain",
                    "blob": {
                        "$blob": format!("sha256:{name}"),
                        "path": blob_path.to_string_lossy(),
                        "size": text.len()
                    },
                }),
            )
        };
        let orphan = upload(&mut plugin, &session_a, "orphan.txt", "orphan");
        let shared = upload(&mut plugin, &session_a, "shared.txt", "shared");
        let orphan_file = temp
            .path()
            .join(orphan["attachment"]["path"].as_str().expect("orphan path"));
        let shared_file = temp
            .path()
            .join(shared["attachment"]["path"].as_str().expect("shared path"));
        assert!(orphan_file.is_file());
        assert!(shared_file.is_file());
        call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
        let created = call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        let session_b = created["session_id"].as_str().expect("new session").to_string();
        assert_ne!(session_b, session_a);
        let other = upload(&mut plugin, &session_b, "other.txt", "other");
        let other_file = temp
            .path()
            .join(other["attachment"]["path"].as_str().expect("other path"));
        assert!(other_file.is_file());
        {
            let mut overrides = plugin
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let entry = overrides.sessions.entry(session_b.clone()).or_default();
            entry.user_attachments.push(vec![
                serde_json::from_value(shared["attachment"].clone()).expect("attachment info"),
            ]);
        }
        plugin.save_session_overrides().expect("save overrides");
        call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": session_a}),
        );
        assert!(!orphan_file.exists());
        assert!(shared_file.is_file());
        assert!(temp
            .path()
            .join("attachments")
            .join(&session_a)
            .is_dir());
        assert!(other_file.is_file());
        call_json(
            &mut plugin,
            "session_delete",
            &json!({"session_id": session_b}),
        );
        assert!(!shared_file.exists());
        assert!(!other_file.exists());
        assert!(!temp
            .path()
            .join("attachments")
            .join(&session_a)
            .exists());
        assert!(!temp
            .path()
            .join("attachments")
            .join(&session_b)
            .exists());
    }

    #[test]
    fn plugin_chat_steer_merges_message_into_running_turn() {
        let temp = tempfile::tempdir().expect("tempdir");
        let (base_url, entered, release) = start_steer_model();
        let config = Config {
            base_url,
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        call_json(&mut plugin, "state", &json!({}));
        let accepted = call_json(&mut plugin, "chat", &json!({"prompt": "original"}));
        assert_eq!(accepted["accepted"], true);
        entered
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("first model request");
        let steered = call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "插话：先想想方案", "steer": true}),
        );
        assert_eq!(steered["steered"], true);
        release.send(()).expect("release model");
        let mut final_state = Value::Null;
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(50));
            let state = call_json(&mut plugin, "state", &json!({}));
            if state["running"] == false
                && state["messages"]
                    .as_array()
                    .is_some_and(|messages| messages.len() >= 4)
            {
                final_state = state;
                break;
            }
        }
        assert!(!final_state.is_null(), "steered turn should finish");
        let messages = final_state["messages"].as_array().expect("messages");
        let user_messages: Vec<&str> = messages
            .iter()
            .filter(|message| message["role"] == "user")
            .filter_map(|message| message["content"].as_str())
            .collect();
        assert_eq!(user_messages, vec!["original", "插话：先想想方案"]);
        assert_eq!(final_state["user_prompts"][0], "original");
        assert_eq!(final_state["user_prompts"][1], "插话：先想想方案");
        assert_eq!(
            final_state["user_message_times"]
                .as_array()
                .expect("times")
                .len(),
            2
        );
    }

    #[test]
    fn plugin_presets_mcp_and_project_management_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let default_session = state["session_id"].as_str().expect("session").to_string();

        let presets = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(presets["active"], "standard");
        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Fast",
                "description": "快速预设",
                "system_prompt": "Fast preset rules",
                "auto_approve": true,
                "approval_timeout_secs": 30,
                "tool_groups": ["host_read", "svcd"],
                "host_tools": ["svcd.services"]
            }),
        );
        let preset_id = saved["preset"]["id"]
            .as_str()
            .expect("preset id")
            .to_string();
        call_json(&mut plugin, "preset_activate", &json!({"id": preset_id}));
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], default_session);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["active_preset"], preset_id);
        assert_eq!(status["model"], "mock-model");
        assert_eq!(status["auto_approve"], true);
        let saved_model = call_json(
            &mut plugin,
            "session_set_options",
            &json!({"provider": "default", "model": "mock-fast", "reasoning_effort": "high"}),
        );
        assert_eq!(saved_model["model"], "mock-fast");
        assert_eq!(saved_model["reasoning_effort"], "high");
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["model"], "mock-fast");
        assert_eq!(status["base_url"], "http://127.0.0.1:1/v1");
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["active"], preset_id);
        assert_eq!(listed["model"], "mock-model");
        assert_eq!(listed["base_url"], "http://127.0.0.1:1/v1");
        let saved_preset = listed["presets"]
            .as_array()
            .expect("presets")
            .iter()
            .find(|preset| preset["id"] == preset_id)
            .expect("saved preset");
        assert_eq!(saved_preset["tool_groups"], json!(["host_read", "svcd"]));
        assert_eq!(saved_preset["host_tools"], json!(["svcd.services"]));
        let ToolOutcome::Error(message) = plugin.call(
            "preset_save",
            &json!({"name": "Bad", "host_tools": "svcd.services"}),
        ) else {
            panic!("non-array host_tools must fail");
        };
        assert!(message.contains("host_tools"), "{message}");
        assert_eq!(
            listed["presets"]
                .as_array()
                .expect("presets")
                .iter()
                .filter(|preset| preset["name"] == "自定义模型配置")
                .count(),
            0
        );
        let ToolOutcome::Error(_) = plugin.call("preset_delete", &json!({"id": preset_id})) else {
            panic!("active preset must not be deletable");
        };
        let ToolOutcome::Error(_) =
            plugin.call("preset_save", &json!({"id": "standard", "name": "No"}))
        else {
            panic!("builtin preset must not be editable");
        };

        let project = call_json(&mut plugin, "project_create", &json!({"name": "proj-x"}));
        assert_eq!(project["project"]["name"], "proj-x");
        let ToolOutcome::Error(message) =
            plugin.call("project_reveal", &json!({"name": "missing-project"}))
        else {
            panic!("revealing a missing project should fail");
        };
        assert!(
            message.contains("项目不存在"),
            "unexpected project_reveal error: {message}"
        );
        let session = call_json(&mut plugin, "session_new", &json!({"project": "proj-x"}));
        let project_session = session["session_id"]
            .as_str()
            .expect("project session")
            .to_string();
        let mcp = call_json(
            &mut plugin,
            "mcp_save",
            &json!({
                "name": "mock-mcp",
                "command": "node",
                "args": ["server.js"],
                "env": {"TOKEN": "x"},
                "projects": ["proj-x"]
            }),
        );
        let mcp_id = mcp["server"]["id"].as_str().expect("mcp id").to_string();
        let mcp_list = call_json(&mut plugin, "mcp_list", &json!({}));
        assert!(mcp_list["servers"]
            .as_array()
            .expect("servers")
            .iter()
            .any(|server| server["id"] == mcp_id && server["projects"][0] == "proj-x"));
        let ToolOutcome::Error(message) = plugin.call(
            "mcp_save",
            &json!({"name": "local", "projects": ["proj-x"]}),
        ) else {
            panic!("reserved host bridge server must be rejected");
        };
        assert!(message.contains("保留"), "unexpected error: {message}");
        let filtered = call_json(
            &mut plugin,
            "mcp_save",
            &json!({
                "name": "mock-mcp",
                "id": mcp_id,
                "projects": ["proj-x"],
                "allow_tools": ["read_*", "list"],
                "deny_tools": ["delete_*"]
            }),
        );
        assert_eq!(filtered["server"]["allow_tools"][0], "read_*");
        assert_eq!(filtered["server"]["deny_tools"][0], "delete_*");
        call_json(
            &mut plugin,
            "mcp_toggle_tool",
            &json!({"server": "mock-mcp", "tool": "list", "allowed": false}),
        );
        let listed = call_json(&mut plugin, "mcp_list", &json!({}));
        assert!(listed["servers"]
            .as_array()
            .expect("servers")
            .iter()
            .any(|server| server["id"] == mcp_id
                && server["deny_tools"]
                    .as_array()
                    .is_some_and(|rules| rules.iter().any(|rule| rule == "list"))));
        let ToolOutcome::Error(_) = plugin.call(
            "mcp_save",
            &json!({"name": "bad", "command": "node", "projects": ["missing"]}),
        ) else {
            panic!("unknown project should be rejected");
        };
        call_json(&mut plugin, "mcp_delete", &json!({"id": mcp_id}));

        let renamed = call_json(
            &mut plugin,
            "project_rename",
            &json!({"name": "proj-x", "new_name": "proj-y"}),
        );
        assert_eq!(renamed["project"]["name"], "proj-y");
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        assert!(sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .any(|item| item["id"] == project_session && item["project"] == "proj-y"));
        let deleted = call_json(
            &mut plugin,
            "project_delete",
            &json!({"name": "proj-y", "delete_scratch": true}),
        );
        assert_eq!(deleted["deleted"], true);
        assert!(!temp.path().join("workspace").join("proj-y").exists());
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        assert!(sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|item| item["id"] != project_session));

        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored plugin");
        let status = call_json(&mut restored, "status", &json!({}));
        assert_eq!(status["active_preset"], preset_id);
        assert_eq!(status["model"], "mock-model", "project session has its own default");
        assert_eq!(status["auto_approve"], true);
        call_json(
            &mut restored,
            "session_switch",
            &json!({"session_id": default_session}),
        );
        let status = call_json(&mut restored, "status", &json!({}));
        assert_eq!(status["model"], "mock-fast");
        call_json(&mut restored, "preset_activate", &json!({"id": "standard"}));
        let status = call_json(&mut restored, "status", &json!({}));
        assert_eq!(status["active_preset"], "standard");
        assert_eq!(status["model"], "mock-fast");
        call_json(&mut restored, "preset_delete", &json!({"id": preset_id}));
        let list = call_json(&mut restored, "sessions_list", &json!({}));
        assert!(list["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .any(|item| item["id"] == default_session));
    }

    #[test]
    fn legacy_generated_model_preset_is_removed_on_load() {
        let temp = tempfile::tempdir().expect("tempdir");
        let presets = json!({
            "active": "custom-1",
            "presets": [
                {
                    "id": "custom-1",
                    "name": "自定义模型配置",
                    "description": "沿用插件配置的模型、技能与审批策略",
                    "model": "deepseek-flash",
                    "base_url": null,
                    "skills_root": null,
                    "auto_approve": null,
                    "approval_timeout_secs": null
                },
                {
                    "id": "custom-2",
                    "name": "Review",
                    "description": "审查预设",
                    "system_prompt": "Review only.",
                    "skills_root": null,
                    "auto_approve": null,
                    "approval_timeout_secs": null
                }
            ]
        });
        std::fs::write(
            temp.path().join("presets.json"),
            serde_json::to_string_pretty(&presets).expect("presets json"),
        )
        .expect("write presets");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["active"], "standard");
        let ids: Vec<&str> = listed["presets"]
            .as_array()
            .expect("presets")
            .iter()
            .filter_map(|preset| preset["id"].as_str())
            .collect();
        assert_eq!(ids, vec!["standard", "coding", "custom-2"]);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["active_preset"], "standard");
        assert_eq!(status["model"], "mock-model");
        assert_eq!(status["base_url"], "http://127.0.0.1:1/v1");
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["presets"].as_array().expect("presets").len(), 3);
        drop(plugin);

        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
        let status = call_json(&mut restored, "status", &json!({}));
        assert_eq!(status["model"], "mock-model");
        assert_eq!(status["base_url"], "http://127.0.0.1:1/v1");
        assert_eq!(
            call_json(&mut restored, "presets_list", &json!({}))["active"],
            "standard"
        );
    }

    #[test]
    fn slash_suggestions_list_commands_and_effective_skills() {
        let temp = tempfile::tempdir().expect("tempdir");
        let skills = temp.path().join("skills");
        std::fs::create_dir_all(skills.join("custom")).expect("skills dir");
        std::fs::write(
            skills.join("custom").join("SKILL.md"),
            "---\nname: custom\ndescription: 自定义技能\nargument-hint: task\n---\nbody\n",
        )
        .expect("skill file");
        let other_skills = temp.path().join("other-skills");
        std::fs::create_dir_all(other_skills.join("other")).expect("other skills dir");
        std::fs::write(
            other_skills.join("other").join("SKILL.md"),
            "---\nname: other\ndescription: 另一个技能\n---\nbody\n",
        )
        .expect("other skill file");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), Some(skills)).expect("plugin");
        let all = call_json(&mut plugin, "slash_suggestions", &json!({}));
        let commands = all["commands"].as_array().expect("commands");
        assert_eq!(commands.len(), 8);
        assert!(commands
            .iter()
            .any(|command| command["name"] == "compact" && command["insert"] == "/compact"));
        let skills = all["skills"].as_array().expect("skills");
        assert!(skills.iter().any(|skill| {
            skill["name"] == "custom"
                && skill["insert"] == "/custom"
                && skill["argument_hint"] == "task"
        }));
        let compact = call_json(&mut plugin, "slash_suggestions", &json!({"query": "co"}));
        assert_eq!(compact["commands"].as_array().expect("commands").len(), 1);
        assert_eq!(compact["commands"][0]["name"], "compact");
        let skill_query = call_json(
            &mut plugin,
            "slash_suggestions",
            &json!({"query": "skill:cu"}),
        );
        assert_eq!(skill_query["commands"], json!([]));
        assert_eq!(skill_query["skills"][0]["name"], "custom");
        let ToolOutcome::Error(_) = plugin.call("slash_suggestions", &json!({"unknown": true}))
        else {
            panic!("unknown argument should fail");
        };

        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Other skills",
                "skills_root": other_skills.display().to_string()
            }),
        );
        let preset_id = saved["preset"]["id"].as_str().expect("preset id");
        call_json(&mut plugin, "preset_activate", &json!({"id": preset_id}));
        let switched = call_json(&mut plugin, "slash_suggestions", &json!({"query": "ot"}));
        assert_eq!(switched["skills"][0]["name"], "other");
    }

    #[test]
    fn plugin_attachments_and_session_options_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        let blob_path = temp.path().join("blob-note.txt");
        std::fs::write(&blob_path, "hello").expect("blob file");
        let upload = call_json(
            &mut plugin,
            "attachment_upload",
            &json!({
                "session_id": session_id,
                "name": "note.txt",
                "mime": "text/plain",
                "blob": {
                    "$blob": "sha256:note",
                    "path": blob_path.to_string_lossy(),
                    "size": 5
                }
            }),
        );
        let attachment = upload["attachment"].clone();
        let path = attachment["path"].as_str().expect("attachment path");
        assert!(temp.path().join(path).is_file());
        assert!(!temp
            .path()
            .join("workspace")
            .join("default")
            .join(path)
            .exists());
        let preview = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": session_id, "path": path}),
        );
        assert_eq!(preview["ok"], true);
        assert_eq!(preview["text"], "hello");
        let ToolOutcome::Error(_) = plugin.call(
            "attachment_upload",
            &json!({"name": "bad.txt", "blob": {"$blob": "sha256:bad"}}),
        ) else {
            panic!("blob without a resolved path should fail");
        };

        let read_only = call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": session_id, "mode": "read_only", "auto_approve": true}),
        );
        assert_eq!(read_only["mode"], "read_only");
        assert_eq!(read_only["auto_approve"], true);
        let parsed_session = parse_session_id(&session_id).expect("session id");
        let write_request = ApprovalRequest {
            session_id: parsed_session,
            root_session_id: None,
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "call-1".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        assert!(matches!(
            plugin
                .runtime
                .block_on(plugin.bridge.decide(write_request.clone())),
            ApprovalDecision::Deny
        ));
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"mode": "full_access"}),
        );
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(write_request)),
            ApprovalDecision::Approve
        ));
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["agent_mode"], "full_access");
        assert_eq!(state["session_auto_approve"], true);

        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "看看附件", "attachments": [attachment]}),
        );
        let state = wait_idle(&mut plugin);
        assert_eq!(state["user_prompts"][0], "看看附件");
        assert_eq!(state["user_attachments"][0][0]["name"], "note.txt");
        assert!(state["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));

        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"mode": "workspace_write", "auto_approve": null}),
        );
        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
        let state = call_json(&mut restored, "state", &json!({}));
        assert_eq!(state["agent_mode"], "workspace_write");
        assert!(state["session_auto_approve"].is_null());
        assert_eq!(state["user_prompts"][0], "看看附件");
    }

    #[test]
    fn restored_session_keeps_read_only_policy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"]
            .as_str()
            .expect("session id")
            .to_string();
        let options = call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": session_id, "mode": "read_only", "auto_approve": true}),
        );
        assert_eq!(options["mode"], "read_only");
        drop(plugin);

        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
        let state = call_json(&mut restored, "state", &json!({}));
        assert_eq!(state["session_id"], session_id);
        assert_eq!(state["agent_mode"], "read_only");
        let request = ApprovalRequest {
            session_id: parse_session_id(&session_id).expect("session id"),
            root_session_id: None,
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "call-after-restart".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        assert!(matches!(
            restored.runtime.block_on(restored.bridge.decide(request)),
            ApprovalDecision::Deny
        ));
    }

    #[test]
    fn preset_switch_rejected_while_active_running_keeps_state() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            auto_approve: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        call_json(&mut plugin, "state", &json!({}));
        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Auto",
                "description": "自动审批预设",
                "auto_approve": true
            }),
        );
        let preset_id = saved["preset"]["id"]
            .as_str()
            .expect("preset id")
            .to_string();
        plugin.runtime.block_on(async {
            let mut state = plugin.state.lock().await;
            state.active.as_mut().expect("active session").running = true;
        });
        let ToolOutcome::Error(message) = plugin.call("preset_activate", &json!({"id": preset_id}))
        else {
            panic!("preset switch must fail while active session is running");
        };
        assert!(message.contains("正在运行"), "unexpected error: {message}");
        assert_eq!(
            call_json(&mut plugin, "presets_list", &json!({}))["active"],
            "standard"
        );
        assert!(!plugin
            .bridge
            .auto_approve
            .load(std::sync::atomic::Ordering::Relaxed));
        drop(plugin);

        let mut restored = AgentPlugin::new(config, temp.path(), None).expect("restored");
        assert_eq!(
            call_json(&mut restored, "presets_list", &json!({}))["active"],
            "standard"
        );
    }

    #[test]
    fn subagent_requests_inherit_root_session_policy() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            auto_approve: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_session = state["session_id"].as_str().expect("parent session");
        let parent_id = parse_session_id(parent_session).expect("parent id");
        let child_id = parse_session_id("9990000000000000001").expect("child id");
        let request = || ApprovalRequest {
            session_id: child_id,
            root_session_id: Some(parent_id),
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "child-call".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": parent_session, "mode": "full_access", "auto_approve": false}),
        );
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(request())),
            ApprovalDecision::Approve
        ));
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": parent_session, "mode": "workspace_write", "auto_approve": true}),
        );
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(request())),
            ApprovalDecision::Approve
        ));
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": parent_session, "mode": "read_only", "auto_approve": true}),
        );
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(request())),
            ApprovalDecision::Deny
        ));
    }

    #[test]
    fn subagent_pending_approval_routes_to_root_and_remembers_on_root() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            auto_approve: false,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_session = state["session_id"].as_str().expect("parent session");
        let parent_id = parse_session_id(parent_session).expect("parent id");
        let child_id = parse_session_id("9990000000000000002").expect("child id");
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": parent_session, "mode": "workspace_write", "auto_approve": false}),
        );
        let request = ApprovalRequest {
            session_id: child_id,
            root_session_id: Some(parent_id),
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "child-pending".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({"path": "a.txt"}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        let bridge = Arc::clone(&plugin.bridge);
        plugin.runtime.spawn(async move {
            let _ = bridge.decide(request).await;
        });
        let mut pending = Vec::new();
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(10));
            pending = plugin.bridge.pending_for_session(parent_id);
            if !pending.is_empty() {
                break;
            }
        }
        assert_eq!(pending.len(), 1, "child approval must appear on parent");
        assert_eq!(pending[0]["session_id"], parent_session);
        assert_eq!(pending[0]["tool_call_id"], "child-pending");
        call_json(
            &mut plugin,
            "approve",
            &json!({"tool_call_id": "child-pending", "decision": "approve", "remember": true}),
        );
        let follow_up = ApprovalRequest {
            session_id: child_id,
            root_session_id: Some(parent_id),
            workspace: temp.path().join("workspace").join("default"),
            tool_call_id: "child-follow-up".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        assert!(matches!(
            plugin.runtime.block_on(plugin.bridge.decide(follow_up)),
            ApprovalDecision::Approve
        ));
    }

    #[test]
    fn plugin_state_uses_configured_context_budget_overrides() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            output_reserve_tokens: 8_192,
            headroom_tokens: 64_000,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["context_window"], 128_000);
        assert_eq!(state["compaction_threshold"], 55_808);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["compaction_threshold"], 55_808);
    }

    #[test]
    fn plugin_state_exposes_compactions_and_pending_approvals() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id =
            parse_session_id(state["session_id"].as_str().expect("session")).expect("session id");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::Summary {
                    turn_id: TurnId::from(1),
                    content: "SUMMARY_CONTENT".to_string(),
                    active_state: None,
                    retained_from: 2,
                },
            ))
            .expect("append summary");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::ContextMaintenance {
                    turn_id: TurnId::from(1),
                    kind: "tool_result_pruned".to_string(),
                    detail: "工具结果 tool-1 已修剪".to_string(),
                    tokens_before: Some(1_000),
                    tokens_after: Some(400),
                    chars_before: Some(20_000),
                    chars_after: Some(5_000),
                    spill_path: Some("/tmp/spill.txt".to_string()),
                    at_ms: 42,
                },
            ))
            .expect("append maintenance");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::ContextMaintenance {
                    turn_id: TurnId::from(1),
                    kind: "summary_degraded".to_string(),
                    detail: "摘要重试耗尽".to_string(),
                    tokens_before: Some(1_000),
                    tokens_after: Some(400),
                    chars_before: Some(20_000),
                    chars_after: Some(5_000),
                    spill_path: None,
                    at_ms: 43,
                },
            ))
            .expect("append summary degraded");
        plugin
            .runtime
            .block_on(plugin.store.append(
                session_id,
                SessionRecord::ContextMaintenance {
                    turn_id: TurnId::from(2),
                    kind: "tool_result_deduped".to_string(),
                    detail: "重复工具结果已省略".to_string(),
                    tokens_before: Some(500),
                    tokens_after: Some(100),
                    chars_before: Some(10_000),
                    chars_after: Some(1_000),
                    spill_path: Some("/tmp/spill.txt".to_string()),
                    at_ms: 44,
                },
            ))
            .expect("append deduped");
        let bridge = Arc::clone(&plugin.bridge);
        plugin.runtime.spawn(async move {
            let _ = bridge
                .decide(ApprovalRequest {
                    session_id,
                    root_session_id: None,
                    workspace: temp.path().join("workspace").join("default"),
                    tool_call_id: "pending-call".to_string(),
                    tool_name: "write_file".to_string(),
                    arguments: json!({"path": "a.txt"}),
                    requires_write: true,
                    permission: ToolPermission::Write,
                })
                .await;
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["context_window"], 128_000);
        assert_eq!(state["compaction_threshold"], 56_000);
        assert!(state["context_tokens"].as_u64().expect("context tokens") > 0);
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["context_window"], 128_000);
        assert_eq!(status["compaction_threshold"], 56_000);
        assert_eq!(status["context_tokens"], state["context_tokens"]);
        assert_eq!(state["compactions"][0]["content"], "SUMMARY_CONTENT");
        assert_eq!(
            state["context_policy"]["context_window"],
            state["context_window"]
        );
        assert_eq!(state["context_policy"]["spill_enabled"], true);
        assert_eq!(state["context_policy"]["prune_enabled"], true);
        assert_eq!(state["context_policy"]["compaction_enabled"], true);
        assert_eq!(state["context_policy"]["dedupe_ttl_secs"], 600);
        assert_eq!(state["context_maintenance"][0]["kind"], "tool_result_pruned");
        assert_eq!(state["context_maintenance"][0]["at_ms"], 42);
        assert_eq!(state["context_savings"]["events"], 2);
        assert_eq!(state["context_savings"]["saved_tokens"], 1_000);
        assert_eq!(state["context_savings"]["saved_chars"], 24_000);
        assert_eq!(status["context_policy"]["compaction_threshold"], 56_000);
        let pending = state["pending_approvals"].as_array().expect("pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0]["tool_call_id"], "pending-call");
        assert_eq!(pending[0]["tool_name"], "write_file");
        plugin.bridge.clear_pending_for_session(session_id);
    }

    #[test]
    fn build_system_prompt_includes_constraints_catalog_and_custom_text() {
        let temp = tempfile::tempdir().expect("tempdir");
        let skills = temp.path().join("skills");
        std::fs::create_dir_all(skills.join("custom")).expect("skills dir");
        std::fs::write(
            skills.join("custom").join("SKILL.md"),
            "---\nname: custom\ndescription: 自定义技能\nargument-hint: task\n---\nbody\n",
        )
        .expect("skill file");
        let config = Config {
            system_prompt: "CUSTOM_RULES".to_string(),
            auto_approve: false,
            ..Config::default()
        };
        let mut preset = standard_preset();
        preset.system_prompt = Some("PRESET_RULES".to_string());
        let prompt = build_system_prompt(&config, &preset, &Some(skills.clone()), true);
        assert!(prompt.contains("read_only"));
        assert!(prompt.contains("可用技能见 Skill 工具描述"));
        assert!(!prompt.contains("custom: 自定义技能"));
        assert!(prompt.contains("CUSTOM_RULES"));
        assert!(prompt.contains("PRESET_RULES"));
        assert!(prompt.contains("当前预设：Standard"));
        assert!(prompt.contains("host_tools_search"));
        assert!(prompt.contains("host_tools_describe"));
        assert!(prompt.contains("host_tools_call"));
        assert!(prompt.contains("生命周期操作"));
        assert!(prompt.contains("写操作先确认用户意图"));
        assert!(prompt.contains("不要凭记忆猜"));
        assert!(prompt.contains("评审类子代理"));
        assert!(prompt.contains("Standards 审查 #1 4315321"));
        assert!(prompt.contains("status=running"));
        assert!(prompt.contains("jobs wait"));
        assert!(prompt.contains("不要重复发起"));
        assert!(!prompt.contains("默认自动审批"), "系统提示不应重复运行时审批规则");
        let runtime = build_runtime_context(&config, &preset, true);
        assert!(runtime.contains("Web 工具：已启用"));
        assert!(runtime.contains("宿主工具目录：已启用"));
        assert!(!runtime.contains("工具规则"));
        assert!(runtime.contains("默认自动审批：关闭"));
        assert!(runtime.contains("工具同步等待窗口：10000 毫秒"));
        let unavailable_prompt = build_system_prompt(&config, &preset, &Some(skills.clone()), false);
        assert!(!unavailable_prompt.contains("host_tools_search"));
        let unavailable_runtime = build_runtime_context(&config, &preset, false);
        assert!(unavailable_runtime.contains("宿主工具目录：未启用"));
    }

    #[test]
    fn plugin_session_pin_fork_search_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        let initial = call_json(&mut plugin, "state", &json!({}));
        let source_id = initial["session_id"].as_str().expect("session").to_string();
        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "alpha-search-token"}),
        );
        let _ = wait_idle(&mut plugin);
        let pinned = call_json(
            &mut plugin,
            "session_pin",
            &json!({"session_id": source_id, "pinned": true}),
        );
        assert_eq!(pinned["pinned"], true);
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        let source_row = sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|session| session["id"] == source_id)
            .expect("source row");
        assert_eq!(source_row["pinned"], true);

        let fork = call_json(
            &mut plugin,
            "session_fork",
            &json!({"session_id": source_id}),
        );
        let fork_id = fork["session_id"].as_str().expect("fork id").to_string();
        assert_ne!(fork_id, source_id);
        assert_eq!(fork["forked_from"], source_id);
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["session_id"], fork_id);
        assert!(state["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|message| message["content"] == "alpha-search-token"));
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        let fork_row = sessions["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|session| session["id"] == fork_id)
            .expect("fork row");
        assert_eq!(fork_row["forked_from"], source_id);
        assert_eq!(fork_row["pinned"], false);
        assert!(fork_row["title"].as_str().unwrap_or("").contains("分叉"));

        let search = call_json(
            &mut plugin,
            "session_search",
            &json!({"query": "alpha-search-token"}),
        );
        let hits = search["sessions"].as_array().expect("search results");
        assert!(hits.iter().any(|item| item["id"] == source_id));
        assert!(hits.iter().any(|item| item["id"] == fork_id));
        let content_search = call_json(
            &mut plugin,
            "session_search",
            &json!({"query": "done"}),
        );
        let content_hits = content_search["sessions"]
            .as_array()
            .expect("content search results");
        assert!(content_hits.iter().any(|item| {
            item["id"] == source_id
                && item["matched_in"] == "content"
                && item["turn"] == 1
        }));
        assert!(content_hits.iter().any(|item| {
            item["id"] == fork_id
                && item["matched_in"] == "content"
                && item["turn"] == 1
        }));
        let title_search = call_json(&mut plugin, "session_search", &json!({"query": "分叉"}));
        assert!(title_search["sessions"]
            .as_array()
            .expect("title results")
            .iter()
            .any(|item| item["id"] == fork_id && item["matched_in"] == "title" && item["turn"].is_null()));
        call_json(
            &mut plugin,
            "session_pin",
            &json!({"session_id": fork_id, "pinned": true}),
        );
        let sessions = call_json(&mut plugin, "sessions_list", &json!({}));
        let first = sessions["sessions"]
            .as_array()
            .expect("sessions")
            .first()
            .expect("first");
        assert_eq!(first["pinned"], true);
        let _ = parse_session_id(&fork_id).expect("fork id valid");
    }

    #[test]
    fn plugin_jobs_capabilities_and_background_tasks_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let echo = if cfg!(windows) {
            vec![
                "cmd".to_string(),
                "/C".to_string(),
                "echo plugin-job-ok".to_string(),
            ]
        } else {
            vec![
                "sh".to_string(),
                "-c".to_string(),
                "echo plugin-job-ok".to_string(),
            ]
        };
        let state = call_json(&mut plugin, "state", &json!({}));
        let active_session = parse_session_id(state["session_id"].as_str().expect("session id"))
            .expect("parse session");
        let second_echo = echo.clone();
        let started = plugin
            .runtime
            .block_on(plugin.jobs.start(
                Some(active_session),
                temp.path().to_path_buf(),
                temp.path().to_path_buf(),
                echo,
            ))
            .expect("start job");
        let jobs = call_json(&mut plugin, "jobs_list", &json!({}));
        assert!(jobs["jobs"]
            .as_array()
            .expect("jobs")
            .iter()
            .any(|job| job["id"] == started.id));
        for _ in 0..200 {
            let output = call_json(&mut plugin, "jobs_output", &json!({"id": started.id}));
            if output["job"]["status"] == "settled" {
                assert!(output["job"]["output"]
                    .as_str()
                    .unwrap_or("")
                    .contains("plugin-job-ok"));
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let tasks = call_json(&mut plugin, "background_tasks", &json!({}));
        assert!(tasks["jobs"]
            .as_array()
            .expect("jobs")
            .iter()
            .any(|job| job["id"] == started.id));
        assert!(tasks["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .all(|task| task["kind"] != "subagent"));
        let cleared = call_json(&mut plugin, "background_tasks_clear", &json!({}));
        assert_eq!(cleared["removed_jobs"], 1);
        let after_clear = call_json(&mut plugin, "background_tasks", &json!({}));
        assert!(after_clear["jobs"].as_array().expect("jobs").is_empty());
        assert!(after_clear["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .all(|task| task["kind"] != "subagent"));
        let started2 = plugin
            .runtime
            .block_on(plugin.jobs.start(
                Some(active_session),
                temp.path().to_path_buf(),
                temp.path().to_path_buf(),
                second_echo,
            ))
            .expect("start second job");
        for _ in 0..200 {
            let output = call_json(&mut plugin, "jobs_output", &json!({"id": started2.id}));
            if output["job"]["status"] == "settled" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let removed = call_json(&mut plugin, "jobs_remove", &json!({"id": started2.id}));
        assert_eq!(removed["removed"], true);
    }

    #[test]
    fn tool_call_metrics_record_outcomes_without_arguments() {
        let mut metrics = ToolCallMetrics::default();
        metrics.record("host_tools_search", true, "ok", 12);
        metrics.record("svcd_stop", false, "disabled", 0);
        metrics.record("host_tools_serch", false, "unknown", 0);
        metrics.record("write_file", false, "denied", 0);
        metrics.record("read_file", false, "failed", 3);
        let value = serde_json::to_value(&metrics).expect("metrics json");
        assert_eq!(value["total"], 5);
        assert_eq!(value["success"], 1);
        assert_eq!(value["disabled"], 1);
        assert_eq!(value["unknown"], 1);
        assert_eq!(value["denied"], 1);
        assert_eq!(value["failed"], 1);
        assert_eq!(value["total_duration_ms"], 15);
        assert_eq!(value["recent"].as_array().unwrap().len(), 5);
        assert!(!value.to_string().contains("secret"));
        for index in 0..25 {
            metrics.record(&format!("tool_{index}"), true, "ok", 1);
        }
        assert_eq!(metrics.recent.len(), 20, "recent trace is bounded");
        assert_eq!(metrics.total, 30);
    }

    #[test]
    fn approval_memory_auto_allows_remembered_tool() {
        let bridge = ApprovalBridge::new(false, Duration::from_secs(1));
        let session_id = SessionId::from(7);
        bridge.remember_tool(session_id, "write_file");
        let request = ApprovalRequest {
            session_id,
            root_session_id: None,
            workspace: std::path::PathBuf::from("."),
            tool_call_id: "next-call".to_string(),
            tool_name: "write_file".to_string(),
            arguments: json!({}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        assert_eq!(
            runtime.block_on(bridge.decide(request)),
            ApprovalDecision::Approve
        );
    }

    #[test]
    fn host_tools_call_remember_key_is_target_specific() {
        let request = PendingApproval {
            session_id: SessionId::from(1),
            root_session_id: None,
            tool_call_id: "call-1".to_string(),
            tool_name: "host_tools_call".to_string(),
            arguments: json!({"name": "svcd.config_write", "arguments": {}}),
            requires_write: true,
            permission: ToolPermission::Write,
        };
        assert_eq!(
            ApprovalBridge::remember_key(&request),
            "host_tools_call:svcd.config_write"
        );
        let mut other = request.clone();
        other.arguments = json!({"name": "webxui.delete_page"});
        assert_ne!(
            ApprovalBridge::remember_key(&request),
            ApprovalBridge::remember_key(&other)
        );
    }

    #[test]
    fn pending_approvals_with_same_tool_call_id_do_not_collide_across_sessions() {
        let bridge = ApprovalBridge::new(false, Duration::from_secs(1));
        let first = SessionId::from(1);
        let second = SessionId::from(2);
        for session in [first, second] {
            let (sender, _receiver) = oneshot::channel();
            bridge
                .pending
                .lock()
                .expect("approval lock poisoned")
                .insert(
                    (session, "call-0".to_string()),
                    PendingApprovalEntry {
                        sender,
                        request: PendingApproval {
                            session_id: session,
                            root_session_id: None,
                            tool_call_id: "call-0".to_string(),
                            tool_name: "write_file".to_string(),
                            arguments: json!({}),
                            requires_write: true,
                            permission: ToolPermission::Write,
                        },
                    },
                );
        }
        assert_eq!(bridge.pending_for_session(first).len(), 1);
        assert_eq!(bridge.pending_for_session(second).len(), 1);
        assert!(
            bridge.find_pending_key(None, "call-0").is_err(),
            "无 session 的同名审批必须拒绝歧义"
        );
        assert!(bridge.find_pending_key(Some(first), "call-0").is_ok());
        assert!(bridge.find_pending_key(Some(second), "call-0").is_ok());
    }

    #[test]
    fn mcp_tool_policy_blocks_reserved_and_honors_allow_deny() {
        let mut server = McpServer {
            id: "mcp-policy".to_string(),
            name: "demo".to_string(),
            description: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            projects: vec!["proj-a".to_string()],
            all_projects: false,
            enabled: true,
            allow_tools: vec!["read_*".to_string(), "list".to_string()],
            deny_tools: vec!["read_secret*".to_string()],
        };
        assert!(mcp_tool_allowed(&server, "read_file"));
        assert!(mcp_tool_allowed(&server, "list"));
        assert!(!mcp_tool_allowed(&server, "read_secret_key"));
        assert!(!mcp_tool_allowed(&server, "write_file"));
        assert!(!mcp_tool_allowed(&server, "agent.approve"));
        assert!(!mcp_tool_allowed(&server, "mcp.call"));
        server.name = "local".to_string();
        server.allow_tools.clear();
        server.deny_tools.clear();
        assert!(!mcp_tool_allowed(&server, "read_file"));
    }

    #[test]
    fn loaded_mcp_tools_map_read_only_hint_into_permissions() {
        use agent_core::Tool;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
        let address = listener.local_addr().expect("mock address");
        let server = thread::spawn(move || {
            let bodies = [
                json!({"servers": [{"name": "demo", "timeout_ms": 12_345}]}),
                json!({
                    "tools": [
                        {
                            "name": "read_echo",
                            "description": "read",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "write_echo",
                            "description": "write",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": false}
                        },
                        {
                            "name": "missing_hint",
                            "description": "missing",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "non_bool_hint",
                            "description": "invalid",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": "true"}
                        }
                    ]
                }),
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                let request = read_request(&mut stream);
                assert!(
                    request.contains("mcp.servers") || request.contains("mcp.tools"),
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
        std::fs::create_dir_all(temp.path().join("proj-a")).expect("project dir");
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
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let client = Arc::new(
            SvcdPluginClient::new().with_base_url(format!("http://{address}")),
        );
        let project_path = std::fs::canonicalize(temp.path().join("proj-a"))
            .expect("canonical project");
        let projects = vec![Project {
            name: "proj-a".to_string(),
            path: project_path,
        }];
        let tools = load_mcp_tools_with_client(
            &runtime,
            &mcp,
            temp.path(),
            &projects,
            client,
            false,
            Arc::new(JobManager::default()),
            10_000,
        );
        server.join().expect("mock host");
        let permission = |name: &str| {
            tools
                .iter()
                .find(|tool| tool.spec().name == name)
                .unwrap_or_else(|| panic!("missing tool {name}"))
                .permission()
        };
        assert_eq!(permission("mcp__demo__read_echo"), ToolPermission::Write);
        assert_eq!(permission("mcp__demo__write_echo"), ToolPermission::Write);
        assert_eq!(permission("mcp__demo__missing_hint"), ToolPermission::Write);
        assert_eq!(permission("mcp__demo__non_bool_hint"), ToolPermission::Write);
    }

    #[test]
    fn host_tool_filter_excludes_self_lifecycle_and_raw_forwarding() {
        for allowed in [
            "webxui.list_pages",
            "file.read",
            "svcd.services",
            "svcd.config_write",
            "svcd.auth_password",
            "svcd.bundle",
            "svcd.flow_defs",
            "svcd.flow_run_definition",
            "svcd.flow_targets",
            "svcd.flow_def_put",
            "svcd.flow_run_submit",
            "svcd.flow_def_arm",
            "svcd.flow_run_approve",
            "svcd.flow_runs_start",
        ] {
            assert!(host_tool_allowed(allowed), "{allowed} should be allowed");
        }
        for denied in [
            "agent.status",
            "agent.start",
            "webxui.start",
            "mcp.call", "mcp.tools", "mcp.servers",
            "svcd.start",
            "svcd.stop",
            "svcd.restart",
            "svcd.enable",
            "svcd.disable",
            "svcd.reload",
            "svcd.install",
            "svcd.uninstall",
            "svcd.restart_daemon",
            "svcd.shutdown",
            "svcd.upgrade",
        ] {
            assert!(!host_tool_allowed(denied), "{denied} should be denied");
        }
    }

    #[test]
    fn load_host_tool_catalog_filters_policy_and_maps_permissions_from_mock_host() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
        let address = listener.local_addr().expect("mock address");
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            let bodies = [
                json!({
                    "tools": [
                        {
                            "name": "webxui.list_pages",
                            "description": "List webxui pages",
                            "tags": ["webxui", "pages"],
                            "inputSchema": {
                                "type": "object",
                                "properties": {"project": {"type": "string"}},
                                "required": ["project"],
                                "additionalProperties": false
                            },
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "svcd.config_write",
                            "description": "Write plugin config",
                            "inputSchema": {
                                "properties": {"path": {"type": "string"}},
                                "required": ["path"],
                                "additionalProperties": false
                            },
                            "annotations": {"readOnlyHint": false}
                        },
                        {
                            "name": "file.read",
                            "description": "Read a file",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "web-search.search",
                            "description": "搜索 Web",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "web-fetch.fetch",
                            "description": "抓取网页",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "bad.schema",
                            "description": "",
                            "inputSchema": "not-a-schema"
                        },
                        {
                            "name": "a.b_c",
                            "description": "first",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "a_b.c",
                            "description": "second",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "agent.status",
                            "description": "self",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "webxui.start",
                            "description": "start",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "svcd.stop",
                            "description": "stop",
                            "inputSchema": {"type": "object"}
                        },
                        {
                            "name": "mcp.call",
                            "description": "raw forwarding",
                            "inputSchema": {"type": "object"}
                        }
                    ]
                }),
                json!({
                    "services": [
                        {"summary": {"id": "webxui", "displayName": "WebXUI 页面管理"}},
                        {"summary": {"id": "svcd", "displayName": "宿主管理"}}
                    ],
                    "cores": [],
                    "packages": []
                }),
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                requests.push(read_request(&mut stream));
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
            requests
        });
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join("proj-a")).expect("project a");
        std::fs::create_dir_all(temp.path().join("proj-b")).expect("project b");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let client = Arc::new(
            SvcdPluginClient::new().with_base_url(format!("http://{address}")),
        );
        let catalog = load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            true,
            true,
            client,
        )
        .expect("host catalog");
        let requests = server.join().expect("mock host");
        assert_eq!(requests.len(), 2);
        assert!(requests[0].contains("\"name\":\"mcp.tools\""), "{}", requests[0]);
        assert!(requests[0].contains("\"server\":\"local\""), "{}", requests[0]);
        assert!(
            requests[1].contains("\"name\":\"mcp.call\""),
            "{}",
            requests[1]
        );
        assert!(
            requests[1].contains("\"tool\":\"svcd.services\""),
            "{}",
            requests[1]
        );
        let names: Vec<&str> = catalog
            .entries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "webxui.list_pages",
                "svcd.config_write",
                "bad.schema",
                "a.b_c",
                "a_b.c"
            ]
        );
        let read = catalog.find("webxui.list_pages").expect("read entry");
        assert_eq!(read.display_name, "webxui_list_pages");
        assert_eq!(read.plugin, "webxui");
        assert_eq!(read.plugin_display, "WebXUI 页面管理");
        assert_eq!(read.permission, ToolPermission::ReadOnly);
        assert!(read.description.contains("[WebXUI 页面管理]"));
        assert!(read.description.contains("只读，自动放行"));
        assert!(read.description.contains("生命周期操作"));
        assert!(!read.description.contains("host_tools_search"));
        assert!(read.description.chars().count() <= 400);
        assert_eq!(read.input_schema["type"], "object");
        assert_eq!(read.input_schema["required"], json!(["project"]));
        assert_eq!(read.input_schema["additionalProperties"], false);
        assert_eq!(read.tags, vec!["webxui".to_string(), "pages".to_string()]);
        assert_eq!(
            catalog.find("webxui_list_pages").expect("readable lookup").name,
            "webxui.list_pages"
        );
        let write = catalog.find("svcd.config_write").expect("write entry");
        assert_eq!(write.permission, ToolPermission::Write);
        assert_eq!(write.plugin_display, "宿主管理");
        assert!(write.description.contains("写操作，按会话权限与审批策略处理"));
        assert_eq!(write.input_schema["type"], "object");
        assert_eq!(write.input_schema["required"], json!(["path"]));
        assert_eq!(write.input_schema["additionalProperties"], false);
        assert_eq!(
            write.tags,
            vec!["config".to_string(), "svcd".to_string(), "write".to_string()]
        );
        let bad = catalog.find("bad.schema").expect("degraded schema entry");
        assert!(bad.schema_degraded);
        assert_eq!(
            bad.input_schema,
            json!({"type": "object", "properties": {}})
        );
        assert!(bad.description.contains("bad 的 schema 能力"));
        assert!(bad.description.contains("已降级为空对象"));
        assert_eq!(
            catalog.find("a.b_c").expect("first collision").display_name,
            "a_b_c"
        );
        assert_eq!(
            catalog.find("a_b.c").expect("second collision").display_name,
            "a_b_c_2"
        );
        assert_ne!(
            catalog.find("a.b_c").expect("first collision").display_name,
            catalog.find("a_b.c").expect("second collision").display_name
        );
        assert!(catalog.find("file.read").is_none());
        assert!(catalog.find("web-search.search").is_none());
        assert!(catalog.find("web-fetch.fetch").is_none());
        assert_eq!(
            catalog
                .replacement_for("file.read")
                .expect("file replacement")
                .replaced_by,
            "read_file"
        );
        assert_eq!(
            catalog
                .replacement_for("web_search_search")
                .expect("readable replacement lookup")
                .name,
            "web-search.search"
        );
        assert!(catalog.find("agent.status").is_none());
        assert!(catalog.find("webxui.start").is_none());
        assert!(catalog.find("svcd.stop").is_none());
        assert!(catalog.find("mcp.call").is_none());
        assert!(catalog.applies_to(&temp.path().join("proj-a")));
        assert!(catalog.applies_to(&temp.path().join("proj-b")));
        assert!(catalog.applies_to(temp.path()));
        let project_c = temp.path().join("proj-c");
        std::fs::create_dir_all(&project_c).expect("project c created later");
        assert!(
            catalog.applies_to(&project_c),
            "host tool catalog covers projects created after core build"
        );
        let outside = tempfile::tempdir().expect("outside dir");
        assert!(!catalog.applies_to(outside.path()));
    }

    #[test]
    fn configured_host_catalog_applies_preset_and_project_filters() {
        let temp = tempfile::tempdir().expect("tempdir");
        let project_a = temp.path().join("proj-a");
        let project_b = temp.path().join("proj-b");
        std::fs::create_dir_all(&project_a).expect("proj a");
        std::fs::create_dir_all(&project_b).expect("proj b");
        let catalog = HostToolCatalog::new(
            vec![
                HostToolEntry::new(
                    "webxui.list_pages",
                    "webxui",
                    "列出页面",
                    json!({"type": "object", "properties": {}}),
                    ToolPermission::ReadOnly,
                    vec![],
                ),
                HostToolEntry::new(
                    "svcd.config_write",
                    "svcd",
                    "写配置",
                    json!({"type": "object", "properties": {}}),
                    ToolPermission::Write,
                    vec![],
                ),
            ],
            temp.path(),
        );
        let config = Config {
            host_tool_projects: vec![crate::config::HostToolProjectAssignment {
                projects: vec!["PROJ-A".to_string()],
                all_projects: false,
                groups: vec!["webxui".to_string()],
                plugins: Vec::new(),
            }],
            ..Config::default()
        };
        let preset = Preset {
            tool_groups: Some(vec!["webxui".to_string()]),
            host_tools: Some(vec!["webxui.list_pages".to_string()]),
            ..standard_preset()
        };
        let catalog = configured_host_catalog(
            catalog,
            &config,
            &preset,
            vec!["webxui".to_string()],
            &[],
        );
        let read = catalog.find("webxui.list_pages").expect("read tool");
        let write = catalog.find("svcd.config_write").expect("write tool");
        assert!(catalog.entry_allowed(read, &project_a, false));
        assert!(!catalog.entry_allowed(write, &project_a, false));
        assert!(!catalog.entry_allowed(read, &project_b, false));
        assert!(!catalog.entry_allowed(read, temp.path(), false));
        assert!(catalog.entry_allowed(read, &project_a, true));
        let write_preset = Preset {
            tool_groups: None,
            host_tools: Some(Vec::new()),
            ..standard_preset()
        };
        let empty = configured_host_catalog(
            HostToolCatalog::new(
                vec![read.clone()],
                temp.path(),
            ),
            &Config::default(),
            &write_preset,
            Vec::new(),
            &[],
        );
        assert!(!empty.entry_allowed(read, &project_a, false));
    }

    #[test]
    fn preset_activate_rebuilds_core_with_tool_filters() {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

        let temp = tempfile::tempdir().expect("tempdir");
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let client = Arc::new(SvcdPluginClient::new().with_host_caller(
            move |service, capability, _arguments| {
                assert_eq!(service, "mcp");
                counter.fetch_add(1, AtomicOrdering::SeqCst);
                match capability {
                    "tools" => Ok(json!({
                        "content": [{
                            "type": "text",
                            "text": "{\"tools\":[{\"name\":\"svcd.services\",\"description\":\"List services\",\"inputSchema\":{\"type\":\"object\"},\"annotations\":{\"readOnlyHint\":true}}]}"
                        }],
                        "isError": false
                    })),
                    "call" => Ok(json!({
                        "content": [{
                            "type": "text",
                            "text": "{\"services\":[{\"summary\":{\"id\":\"svcd\",\"displayName\":\"宿主管理\"}}]}"
                        }],
                        "isError": false
                    })),
                    other => panic!("unexpected capability: {other}"),
                }
            },
        ));
        let config = Config {
            web_tools: false,
            host_tools: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new_with_host_client(
            config,
            temp.path(),
            None,
            client,
            false,
        )
        .expect("plugin");
        let initial_calls = calls.load(AtomicOrdering::SeqCst);
        assert!(initial_calls >= 2);
        let saved = call_json(
            &mut plugin,
            "preset_save",
            &json!({
                "name": "Filtered",
                "description": "仅只读宿主工具",
                "tool_groups": ["host_read"],
                "host_tools": ["svcd.services"]
            }),
        );
        let preset_id = saved["preset"]["id"]
            .as_str()
            .expect("preset id")
            .to_string();
        call_json(&mut plugin, "preset_activate", &json!({"id": preset_id}));
        let after = calls.load(AtomicOrdering::SeqCst);
        assert!(
            after >= initial_calls + 2,
            "activating the preset must rebuild core and reload the host catalog"
        );
        let listed = call_json(&mut plugin, "presets_list", &json!({}));
        assert_eq!(listed["active"], preset_id);
    }

    #[test]
    fn deferred_host_tools_load_on_first_capability_call() {
        let temp = tempfile::tempdir().expect("tempdir");
        let calls = Arc::new(StdMutex::new(Vec::<String>::new()));
        let recorded = Arc::clone(&calls);
        let client = Arc::new(SvcdPluginClient::new().with_host_caller(
            move |service, capability, arguments| {
                assert_eq!(service, "mcp");
                recorded
                    .lock()
                    .expect("counter lock poisoned")
                    .push(capability.to_string());
                match capability {
                    "tools" => Ok(json!({
                        "content": [{
                            "type": "text",
                            "text": "{\"tools\":[{\"name\":\"svcd.services\",\"description\":\"List services\",\"inputSchema\":{\"type\":\"object\"},\"annotations\":{\"readOnlyHint\":true}}]}"
                        }],
                        "isError": false
                    })),
                    "call" => {
                        assert_eq!(arguments["tool"], "svcd.services");
                        Ok(json!({
                            "content": [{
                                "type": "text",
                                "text": "{\"services\":[{\"summary\":{\"id\":\"svcd\",\"displayName\":\"宿主管理\"}}]}"
                            }],
                            "isError": false
                        }))
                    }
                    other => panic!("unexpected capability: {other}"),
                }
            },
        ));
        let mut plugin = AgentPlugin::new_with_host_client(
            Config::default(),
            temp.path(),
            None,
            client,
            true,
        )
        .expect("plugin");
        assert!(plugin.host_tools_pending);
        assert!(calls.lock().expect("counter lock poisoned").is_empty());
        let status = call_json(&mut plugin, "status", &json!({}));
        assert_eq!(status["ok"], true);
        assert!(!plugin.host_tools_pending);
        assert_eq!(
            *calls.lock().expect("counter lock poisoned"),
            vec!["call".to_string(), "tools".to_string(), "call".to_string()]
        );
        // TTL 内读取扩展列表复用缓存；手动刷新才会再次访问宿主目录。
        let before = calls.lock().expect("counter lock poisoned").len();
        let listed = call_json(&mut plugin, "extensions_list", &json!({}));
        assert_eq!(listed["ok"], true);
        assert_eq!(calls.lock().expect("counter lock poisoned").len(), before);
        let refreshed = call_json(&mut plugin, "extensions_refresh", &json!({}));
        assert_eq!(refreshed["ok"], true);
        assert_eq!(calls.lock().expect("counter lock poisoned").len(), before + 1);
    }

    #[test]
    fn host_web_tools_stay_in_catalog_when_native_web_tools_are_disabled() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock host");
        let address = listener.local_addr().expect("mock address");
        let server = thread::spawn(move || {
            let bodies = [
                json!({
                    "tools": [
                        {
                            "name": "web-search.search",
                            "description": "搜索 Web",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        },
                        {
                            "name": "web-fetch.fetch",
                            "description": "抓取网页",
                            "inputSchema": {"type": "object"},
                            "annotations": {"readOnlyHint": true}
                        }
                    ]
                }),
                json!({"services": [], "cores": [], "packages": []}),
            ];
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                let _ = read_request(&mut stream);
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
        let client = Arc::new(
            SvcdPluginClient::new().with_base_url(format!("http://{address}")),
        );
        let catalog = load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            true,
            false,
            client,
        )
        .expect("host catalog");
        server.join().expect("mock host");
        assert!(catalog.alternatives().is_empty());
        assert!(catalog.find("web-search.search").is_some());
        assert!(catalog.find("web-fetch.fetch").is_some());
    }

    #[test]
    fn load_host_tools_can_be_disabled() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let temp = tempfile::tempdir().expect("tempdir");
        let client = Arc::new(SvcdPluginClient::new().with_base_url("http://127.0.0.1:9"));
        assert!(load_host_tool_catalog_with_client(
            &runtime,
            temp.path(),
            false,
            true,
            client
        )
        .is_none());
    }

    #[test]
    fn mcp_tool_permission_defaults_write_and_trusts_hint_only_when_enabled() {
        let read_hint = json!({"annotations": {"readOnlyHint": true}});
        assert_eq!(
            mcp_tool_permission(&read_hint, false),
            ToolPermission::Write
        );
        assert_eq!(
            mcp_tool_permission(&read_hint, true),
            ToolPermission::ReadOnly
        );
        assert_eq!(
            mcp_tool_permission(&json!({"annotations": {"readOnlyHint": false}}), true),
            ToolPermission::Write
        );
        assert_eq!(
            mcp_tool_permission(&json!({"annotations": {}}), true),
            ToolPermission::Write
        );
        assert_eq!(
            mcp_tool_permission(&json!({"annotations": {"readOnlyHint": "true"}}), true),
            ToolPermission::Write
        );
        assert_eq!(
            mcp_tool_permission(&json!({"annotations": null}), true),
            ToolPermission::Write
        );
        assert_eq!(mcp_tool_permission(&json!({}), true), ToolPermission::Write);
    }

    #[test]
    fn mcp_allowed_workspaces_and_tool_names_follow_contract() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path().join("workspace");
        std::fs::create_dir_all(root.join("proj-a").join(".scratch")).expect("proj a");
        std::fs::create_dir_all(root.join("proj-b").join(".scratch")).expect("proj b");
        let server = McpServer {
            id: "mcp-1".to_string(),
            name: "local".to_string(),
            description: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            projects: vec!["proj-a".to_string()],
            all_projects: false,
            enabled: true,
            allow_tools: vec!["read_*".to_string()],
            deny_tools: vec!["delete_*".to_string()],
        };
        let projects = vec![
            Project {
                name: "proj-a".to_string(),
                path: std::fs::canonicalize(root.join("proj-a")).expect("proj a path"),
            },
            Project {
                name: "proj-b".to_string(),
                path: std::fs::canonicalize(root.join("proj-b")).expect("proj b path"),
            },
        ];
        let allowed = mcp_allowed_workspaces(&root, &projects, &server);
        assert_eq!(allowed.len(), 1);
        assert!(allowed[0].ends_with("proj-a"));
        let mut all = server.clone();
        all.all_projects = true;
        all.projects.clear();
        let allowed_all = mcp_allowed_workspaces(&root, &projects, &all);
        assert!(allowed_all.iter().any(|path| path.ends_with("proj-a")));
        assert!(allowed_all.iter().any(|path| path.ends_with("proj-b")));
        let mut names = HashSet::new();
        let first = unique_mcp_tool_name("local", "echo", &mut names);
        let second = unique_mcp_tool_name("local", "echo", &mut names);
        assert_eq!(first, "mcp__local__echo");
        assert!(second.ends_with("_2"));
        assert!(second.len() <= 64);
        let long = unique_mcp_tool_name(&"s".repeat(100), &"t".repeat(100), &mut names);
        assert!(long.len() <= 64);
    }

    #[test]
    fn rebuilding_core_keeps_the_active_session_usable() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session").to_string();
        // mcp_save rebuilds the Core for new sessions while the active session
        // must stay alive on the old Core; no projects means no host MCP call.
        call_json(
            &mut plugin,
            "mcp_save",
            &json!({"name": "noop-mcp", "enabled": true, "projects": []}),
        );
        call_json(
            &mut plugin,
            "chat",
            &json!({"prompt": "after core rebuild"}),
        );
        let state = wait_idle(&mut plugin);
        assert_eq!(state["session_id"], session_id);
        assert!(state["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn reveal_powershell_command_reuses_window() {
        let (_, args) = reveal_powershell_command(Path::new(
            r"D:\svcd\data\plugins\agent\data\workspace\default",
        ));
        let encoded = args.split_whitespace().last().expect("encoded");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("base64");
        let units: Vec<u16> = bytes
            .chunks(2)
            .filter(|chunk| chunk.len() == 2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        let script = String::from_utf16_lossy(&units);
        assert!(script.contains("LocationURL"));
        assert!(script.contains("SvcdForeground"));
        assert!(script.contains("SetWindowPos"));
        assert!(script.contains("explorer.exe"));
    }

    #[test]
    fn reveal_display_path_strips_windows_verbatim_prefix() {
        assert_eq!(
            reveal_display_path(Path::new(r"\\?\D:\work\proj")),
            PathBuf::from(r"D:\work\proj")
        );
        assert_eq!(
            reveal_display_path(Path::new(r"\\?\UNC\server\share\proj")),
            PathBuf::from(r"\\server\share\proj")
        );
        assert_eq!(
            reveal_display_path(Path::new(r"D:\work\proj")),
            PathBuf::from(r"D:\work\proj")
        );
    }

    #[test]
    fn plugin_file_preview_download_and_guard() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["project"], "default");
        assert_eq!(state["reveal_supported"], reveal_supported());
        let workspace = temp.path().join("workspace").join("default");
        std::fs::write(workspace.join("note.txt"), "你好\n").expect("text file");
        std::fs::write(workspace.join("pic.png"), b"\x89PNG\r\n\x1a\nDATA").expect("png file");
        std::fs::write(workspace.join("data.bin"), [0_u8, 1, 2, 3]).expect("binary file");
        std::fs::write(temp.path().join("outside.txt"), "secret").expect("outside file");

        let text = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": "note.txt"}),
        );
        assert_eq!(text["kind"], "text");
        assert_eq!(text["name"], "note.txt");
        assert_eq!(text["text"], "你好\n");

        let image = call_json(&mut plugin, "file_preview", &json!({"path": "pic.png"}));
        assert_eq!(image["kind"], "image");
        assert!(image["data_url"]
            .as_str()
            .expect("data url")
            .starts_with("data:image/png;base64,"));

        let binary = call_json(&mut plugin, "file_preview", &json!({"path": "data.bin"}));
        assert_eq!(binary["kind"], "other");
        assert!(binary.get("text").is_none());
        assert!(binary.get("data_url").is_none());

        let external_root = temp.path().to_string_lossy().to_string();
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"path": "outside.txt", "workspace": external_root}),
        ) else {
            panic!("workspace override outside session must reject");
        };
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"path": "../outside.txt", "workspace": "relative-root"}),
        ) else {
            panic!("relative workspace override should reject");
        };

        let download = call_json(&mut plugin, "file_download", &json!({"path": "note.txt"}));
        assert_eq!(
            download["base64"],
            base64::engine::general_purpose::STANDARD.encode("你好\n")
        );
        assert_eq!(download["name"], "note.txt");

        for (name, args) in [
            ("file_preview", json!({"path": "../outside.txt"})),
            (
                "file_preview",
                json!({"path": temp.path().join("outside.txt")}),
            ),
            ("file_preview", json!({"path": "missing.txt"})),
            ("file_preview", json!({"path": "."})),
            (
                "file_download",
                json!({"path": "outside.txt", "workspace": external_root}),
            ),
            (
                "reveal_path",
                json!({"path": "outside.txt", "workspace": external_root}),
            ),
            ("reveal_path", json!({"path": "../outside.txt"})),
        ] {
            let ToolOutcome::Error(_) = plugin.call(name, &args) else {
                panic!("{name} should reject {args:?}");
            };
        }
    }

    #[test]
    fn full_access_session_previews_and_downloads_files_outside_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let outside = temp.path().join("outside.txt");
        std::fs::write(&outside, "outside").expect("outside file");
        let relative_outside = temp.path().join("workspace").join("relative.txt");
        std::fs::write(&relative_outside, "relative").expect("relative outside file");
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": state["session_id"], "mode": "full_access"}),
        );
        let absolute = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(absolute["kind"], "text");
        assert_eq!(absolute["text"], "outside");
        let relative = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": "../relative.txt"}),
        );
        assert_eq!(relative["text"], "relative");
        let download = call_json(
            &mut plugin,
            "file_download",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(
            download["base64"],
            base64::engine::general_purpose::STANDARD.encode("outside")
        );
        // 切到另一项目的新会话后，原 full_access 会话不在活动状态，也应能打开工作区外文件。
        call_json(&mut plugin, "project_create", &json!({"name": "proj-b"}));
        call_json(&mut plugin, "session_new", &json!({"project": "proj-b"}));
        let inactive = call_json(
            &mut plugin,
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        );
        assert_eq!(inactive["text"], "outside");
        call_json(
            &mut plugin,
            "session_set_options",
            &json!({"session_id": state["session_id"], "mode": "workspace_write"}),
        );
        let ToolOutcome::Error(_) = plugin.call(
            "file_preview",
            &json!({"session_id": state["session_id"], "path": outside}),
        ) else {
            panic!("workspace_write session should reject workspace-outside files");
        };
    }

    #[test]
    fn plugin_keeps_slash_command_as_user_message_and_hides_skill_body() {
        let temp = tempfile::tempdir().expect("tempdir");
        let skills = temp.path().join("skills");
        std::fs::create_dir_all(skills.join("custom")).expect("skill dir");
        std::fs::write(
            skills.join("custom").join("SKILL.md"),
            "---\nname: custom\ndescription: test skill\n---\nSECRET_SKILL_BODY\n",
        )
        .expect("skill file");
        let config = Config {
            base_url: start_text_model(),
            model: "mock-model".to_string(),
            auto_approve: true,
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), Some(skills)).expect("plugin");
        call_json(&mut plugin, "state", &json!({}));
        call_json(&mut plugin, "chat", &json!({"prompt": "/custom do it"}));
        let state = wait_idle(&mut plugin);
        let messages = state["messages"].as_array().expect("messages");
        assert!(messages
            .iter()
            .any(|message| { message["role"] == "user" && message["content"] == "/custom do it" }));
        assert!(messages.iter().any(|message| {
            message["role"] == "system"
                && message["content"]
                    .as_str()
                    .unwrap_or("")
                    .contains("SECRET_SKILL_BODY")
        }));
        assert!(messages.iter().all(|message| {
            !(message["role"] == "user"
                && message["content"]
                    .as_str()
                    .unwrap_or("")
                    .contains("SECRET_SKILL_BODY"))
        }));
        assert!(messages
            .iter()
            .any(|message| message["role"] == "assistant" && message["content"] == "done"));

        let history = call_json(
            &mut plugin,
            "history_turns",
            &json!({"session_id": state["session_id"], "limit": 20}),
        );
        let turns = history["turns"].as_array().expect("turns");
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0]["turn"], 1);
        assert_eq!(turns[0]["prompt"], "/custom do it");
        assert_eq!(turns[0]["response"], "done");
        assert_eq!(history["has_more"], false);
    }

    #[test]
    fn frame_guard_shrinks_large_json_and_rejects_binary_overflow() {
        let messages: Vec<Value> = (0..200)
            .map(|index| json!({"role": "user", "content": format!("{index}-{}", "字".repeat(2_000))}))
            .collect();
        let huge = json!({
            "messages": messages,
            "messages_offset": 0,
            "compactions": [json!({"content": "x".repeat(300_000)})],
            "context_maintenance": [json!({"detail": "y".repeat(300_000)})],
        })
        .to_string();
        assert!(huge.len() > MAX_FRAME_BYTES);
        let fitted = fit_text_for_frame(huge).expect("should shrink");
        assert!(fitted.len() <= MAX_FRAME_BYTES);
        let value: Value = serde_json::from_str(&fitted).expect("valid json");
        assert!(value["messages_offset"].as_u64().unwrap_or(0) > 0);
        let binary = json!({"ok": true, "base64": "A".repeat(MAX_FRAME_BYTES + 1)}).to_string();
        assert!(fit_text_for_frame(binary).is_err());
    }

    #[test]
    fn trim_messages_for_frame_keeps_newest_suffix_within_budget() {
        let messages = Value::Array(
            (0..30)
                .map(|index| {
                    json!({
                        "role": if index % 2 == 0 { "user" } else { "assistant" },
                        "content": format!("{index:02}-{}", "x".repeat(10_000)),
                    })
                })
                .collect(),
        );
        let (trimmed, offset, turns_before) = trim_messages_for_frame(messages);
        let kept = trimmed.as_array().expect("trimmed messages");
        assert!(offset > 0);
        assert_eq!(kept.len() + offset, 30);
        assert!(kept.len() < 30);
        assert!(serde_json::to_string(&trimmed).expect("json").len()
            <= RESPONSE_MESSAGE_BUDGET_BYTES);
        assert!(kept
            .last()
            .and_then(|message| message["content"].as_str())
            .is_some_and(|content| content.starts_with("29-")));
        assert_eq!(turns_before, (0..offset).filter(|index| index % 2 == 0).count());
    }

    #[test]
    fn messages_json_for_frame_matches_value_trim() {
        let messages: Vec<Message> = (0..30)
            .map(|index| {
                let text = format!("{index:02}-{}", "x".repeat(10_000));
                if index % 2 == 0 {
                    Message::user(text)
                } else {
                    Message::assistant(text)
                }
            })
            .collect();
        let (from_messages, offset_a, turns_a) = messages_json_for_frame(&messages);
        let (from_values, offset_b, turns_b) =
            trim_messages_for_frame(messages_json(&messages));
        assert_eq!(offset_a, offset_b);
        assert_eq!(turns_a, turns_b);
        assert_eq!(from_messages, from_values);
        assert!(offset_a > 0);
        assert_eq!(from_messages.as_array().map(Vec::len).unwrap_or(0) + offset_a, 30);
    }

    #[test]
    fn session_id_extraction_ignores_escaped_mentions() {
        let content = r#"{"events":["\"session_id\": \"session-1\""],"output":"x","session_id":"session-1797687029208335200"}"#;
        assert_eq!(
            session_id_from_tool_content(content).as_deref(),
            Some("session-1797687029208335200")
        );
        assert_eq!(session_id_from_tool_content("{\"other\": 1}"), None);
        assert_eq!(session_id_from_tool_content("工具调用已中断"), None);
    }

    #[test]
    fn state_and_switch_embed_switch_auxiliary_data() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let first_id = state["session_id"].as_str().expect("first id").to_string();
        assert!(state["history_turns"]["turns"].is_array());
        assert!(state["subagent_children"]["children"].is_array());
        assert!(state["subagent_children"]["pending"].is_array());
        assert!(state["background_tasks"]["tasks"].is_array());
        assert!(state["background_tasks"]["jobs"].is_array());

        call_json(&mut plugin, "project_create", &json!({"name": "proj-switch"}));
        let other = call_json(&mut plugin, "session_new", &json!({"project": "proj-switch"}));
        let other_id = other["session_id"].as_str().expect("other id").to_string();
        assert_ne!(other_id, first_id);
        let rejected = plugin.call(
            "session_switch",
            &json!({"session_id": first_id, "include_state": true}),
        );
        assert!(matches!(rejected, ToolOutcome::Error(_)));
        let switched = call_json(
            &mut plugin,
            "session_switch",
            &json!({"session_id": first_id}),
        );
        assert_eq!(switched["ok"], true);
        assert_eq!(switched["session_id"], first_id);
        assert!(switched.get("state").is_none());
        let session_state = call_json(&mut plugin, "session_state", &json!({}));
        assert_eq!(session_state["session_id"], first_id);
        assert!(session_state["history_turns"]["turns"].is_array());
        assert!(session_state["subagent_children"]["children"].is_array());
        assert!(session_state["background_tasks"]["tasks"].is_array());
        assert_eq!(session_state["project"], state["project"]);
        assert_eq!(session_state["selected_project"], state["project"]);
        assert!(session_state["session_workspace"].as_str().is_some());
        assert!(session_state.get("sessions").is_none());
        assert!(session_state.get("projects").is_none());
    }

    #[test]
    fn preview_text_matches_full_normalization_semantics() {
        assert_eq!(preview_text("  a\n\t b   c  ", 20), "a b c");
        assert_eq!(preview_text("a\n\t b   c  ", 5), "a b c");
        assert_eq!(preview_text("a b c d", 5), "a b…");
        assert_eq!(preview_text("abc def", 3), "ab…");
        assert_eq!(preview_text("   ", 5), "");
    }

    #[test]
    fn state_returns_newest_messages_under_frame_budget() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let initial = call_json(&mut plugin, "state", &json!({}));
        let session_id =
            parse_session_id(initial["session_id"].as_str().expect("session id")).expect("parse");
        plugin.runtime.block_on(async {
            for turn in 1..=15_u64 {
                for (role, text) in [
                    (Role::User, format!("user-{turn:02}-{}", "x".repeat(10_000))),
                    (
                        Role::Assistant,
                        format!("assistant-{turn:02}-{}", "y".repeat(10_000)),
                    ),
                ] {
                    plugin
                        .store
                        .append(
                            session_id,
                            SessionRecord::Message {
                                turn_id: TurnId::from(turn),
                                message: StoredMessage {
                                    role,
                                    content: StoredContent::Text { text },
                                    reasoning_content: None,
                                    reasoning_signature: None,
                                    tool_calls: Vec::new(),
                                    tool_call_id: None,
                                    images: Vec::new(),
                                    tool_references: Vec::new(),
                                    metadata: None,
                                },
                            },
                        )
                        .await
                        .expect("append message");
                }
            }
        });
        let state = call_json(&mut plugin, "state", &json!({}));
        assert_eq!(state["messages_total"], 30);
        let offset = state["messages_offset"].as_u64().expect("offset") as usize;
        assert!(offset > 0);
        assert!(state["user_turns_before"].as_u64().expect("turns before") > 0);
        let messages = state["messages"].as_array().expect("messages");
        assert_eq!(messages.len() + offset, 30);
        assert!(serde_json::to_string(&state["messages"]).expect("json").len()
            <= RESPONSE_MESSAGE_BUDGET_BYTES);
        assert_eq!(
            messages
                .last()
                .and_then(|message| message["content"].as_str())
                .map(|content| content.starts_with("assistant-15-")),
            Some(true)
        );
        let older = call_json(
            &mut plugin,
            "session_view",
            &json!({"session_id": state["session_id"], "offset": 0, "limit": 5}),
        );
        assert_eq!(older["messages"].as_array().expect("older").len(), 5);
        assert!(older["messages"][0]["content"]
            .as_str()
            .is_some_and(|content| content.starts_with("user-01-")));
    }

    #[test]
    fn catalog_tracks_store_creates_and_deletes_incrementally() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let parent_id = parse_session_id(state["session_id"].as_str().expect("parent"))
            .expect("parse parent");
        let project = state["project"].as_str().expect("project").to_string();
        let workspace = PathBuf::from(state["session_workspace"].as_str().expect("workspace"));
        let child_id = SessionId::from(9101);
        plugin.runtime.block_on(async {
            plugin
                .store
                .create_session(SessionMeta {
                    id: child_id,
                    workspace,
                    access: SessionAccess::ReadOnly,
                    root_session_id: Some(parent_id),
                })
                .await
                .expect("create child");
        });
        assert!(plugin.catalog.contains(child_id));
        assert_eq!(
            plugin.catalog.project_for_session(child_id).as_deref(),
            Some(project.as_str())
        );
        assert!(plugin
            .catalog
            .children_of_root(parent_id)
            .iter()
            .any(|meta| meta.id == child_id));
        assert_eq!(
            plugin.catalog.project_counts().get(&project).copied(),
            Some(2)
        );
        plugin.runtime.block_on(async {
            plugin
                .store
                .delete_session(child_id)
                .await
                .expect("delete child");
        });
        assert!(!plugin.catalog.contains(child_id));
        assert!(!plugin
            .catalog
            .children_of_root(parent_id)
            .iter()
            .any(|meta| meta.id == child_id));
        assert_eq!(
            plugin.catalog.project_counts().get(&project).copied(),
            Some(1)
        );
    }

    #[test]
    fn catalog_revision_advances_across_mutations() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config, temp.path(), None).expect("plugin");
        let state = call_json(&mut plugin, "state", &json!({}));
        let session_id = state["session_id"].as_str().expect("session id").to_string();
        let initial = call_json(&mut plugin, "sessions_list", &json!({}));
        let revision = initial["revision"].as_u64().expect("revision");
        call_json(&mut plugin, "project_create", &json!({"name": "proj-revision"}));
        let projects = call_json(&mut plugin, "projects_list", &json!({}));
        let after_project = projects["revision"].as_u64().expect("project revision");
        assert!(after_project > revision);
        call_json(&mut plugin, "session_new", &json!({"project": "proj-revision"}));
        let after_new = call_json(&mut plugin, "sessions_list", &json!({}));
        let after_new_revision = after_new["revision"].as_u64().expect("new revision");
        assert!(after_new_revision > after_project);
        call_json(
            &mut plugin,
            "session_rename",
            &json!({"session_id": session_id, "title": "改个名字"}),
        );
        let after_rename = call_json(&mut plugin, "sessions_list", &json!({}));
        let rename_revision = after_rename["revision"].as_u64().expect("rename revision");
        assert!(rename_revision > after_new_revision);
        call_json(
            &mut plugin,
            "session_pin",
            &json!({"session_id": session_id, "pinned": true}),
        );
        let after_pin = call_json(&mut plugin, "sessions_list", &json!({}));
        assert!(after_pin["revision"].as_u64().expect("pin revision") > rename_revision);
    }

    #[test]
    fn catalog_persists_snapshot_and_recovers_after_interrupted_change() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = Config {
            base_url: "http://127.0.0.1:1/v1".to_string(),
            model: "mock-model".to_string(),
            ..Config::default()
        };
        let mut plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("plugin");
        call_json(&mut plugin, "state", &json!({}));
        let child_id = SessionId::from(9201);
        plugin.runtime.block_on(async {
            plugin
                .store
                .create_session(SessionMeta {
                    id: child_id,
                    workspace: temp.path().join("workspace").join("default"),
                    access: SessionAccess::ReadOnly,
                    root_session_id: None,
                })
                .await
                .expect("create session");
        });
        let snapshot = temp.path().join("session-catalog.json");
        let dirty = temp.path().join("session-catalog.dirty");
        assert!(snapshot.is_file());
        assert!(!dirty.exists());
        let child_meta = plugin
            .store
            .root()
            .join("sessions")
            .join(child_id.to_string())
            .join("meta.json");
        drop(plugin);
        // 正常启动直接读快照：即使会话目录里的 meta 不在，目录仍保留快照条目。
        std::fs::remove_file(child_meta).expect("remove meta");
        let plugin = AgentPlugin::new(config.clone(), temp.path(), None).expect("reload snapshot");
        assert!(plugin.catalog.contains(child_id));
        drop(plugin);
        // 遗留 dirty 标记表示上次写入可能中断，启动时从 meta 重建并清标记。
        std::fs::write(&dirty, "dirty\n").expect("write dirty marker");
        let plugin = AgentPlugin::new(config, temp.path(), None).expect("rebuild catalog");
        assert!(!plugin.catalog.contains(child_id));
        assert!(!dirty.exists());
    }

    #[test]
    fn session_index_files_are_per_session() {
        let temp = tempfile::tempdir().expect("tempdir");
        let entry = SessionIndexEntry {
            index_version: SESSION_INDEX_VERSION,
            fingerprint: "1:1".into(),
            title: "标题".into(),
            search_text: "搜索".into(),
            first_user_prompt: "首条".into(),
            ..Default::default()
        };
        write_session_index_entry(temp.path(), "session-a", &entry);
        write_session_index_entry(temp.path(), "session-b", &entry);
        let loaded = load_session_index_entry(temp.path(), "session-a").expect("entry");
        assert_eq!(loaded.fingerprint, "1:1");
        assert_eq!(loaded.first_user_prompt, "首条");
        remove_session_index_entry_file(temp.path(), "session-a");
        assert!(!temp
            .path()
            .join("session-index")
            .join("session-a.json")
            .exists());
        assert!(temp
            .path()
            .join("session-index")
            .join("session-b.json")
            .is_file());
    }

    #[test]
    fn session_index_startup_does_not_scan_or_delete_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join("session-index.json"), "legacy").expect("legacy file");
        let entry = SessionIndexEntry {
            index_version: SESSION_INDEX_VERSION,
            ..Default::default()
        };
        write_session_index_entry(temp.path(), "session-ghost", &entry);
        let plugin = AgentPlugin::new(Config::default(), temp.path(), None).expect("plugin");
        drop(plugin);
        assert!(temp.path().join("session-index.json").is_file());
        assert!(temp
            .path()
            .join("session-index")
            .join("session-ghost.json")
            .is_file());
    }

    #[test]
    fn manifest_capabilities_match_plugin_capabilities() {
        let manifest: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        )))
        .expect("manifest json");
        let capabilities = manifest["capabilities"]
            .as_array()
            .expect("manifest capabilities");
        let declared: std::collections::BTreeSet<&str> = capabilities
            .iter()
            .filter_map(|capability| capability["name"].as_str())
            .collect();
        let implemented: std::collections::BTreeSet<&str> =
            CAPABILITIES.iter().copied().collect();
        assert_eq!(
            declared, implemented,
            "package/manifest.json 的 capabilities 与 CAPABILITIES 不一致"
        );
        assert_eq!(
            capabilities.len(),
            CAPABILITIES.len(),
            "package/manifest.json 的 capabilities 有重复项"
        );
    }
