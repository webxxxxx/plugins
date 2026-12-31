#![cfg(test)]
//! S4 前置 spike 的集成测试：后台会话寻址、审批/交互按会话查询与回写、
//! chat.notify 三路径通知（真实协议外壳 + mock 模型 + 假宿主）。

use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::Mutex as TestMutex;
use std::thread;
use std::time::Duration;
use svcd_plugin::ToolOutcome;

fn text_sse(text: &str) -> String {
    format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices": [{"index": 0, "delta": {"content": text}}]}),
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
    )
}

fn read_request(stream: &mut TcpStream) -> String {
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

fn write_response(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n{body}"
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn start_model(
    handler: impl Fn(usize, &str, &mut TcpStream) + Send + 'static,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock model");
    let address = listener.local_addr().expect("mock address");
    thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { return };
            let request = read_request(&mut stream);
            handler(index, &request, &mut stream);
        }
    });
    format!("http://{address}/v1")
}

fn call_json(plugin: &mut AgentPlugin, name: &str, arguments: &Value) -> Value {
    let ToolOutcome::Text(text) = plugin.call(name, arguments) else {
        panic!("{name} should return text");
    };
    serde_json::from_str(&text).expect("json result")
}

fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ready() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn make_plugin(
    temp: &Path,
    base_url: String,
    auto_approve: bool,
) -> (AgentPlugin, Arc<StdMutex<Vec<Value>>>) {
    make_plugin_with_host_events(temp, base_url, auto_approve, false)
}

fn make_plugin_with_host_events(
    temp: &Path,
    base_url: String,
    auto_approve: bool,
    host_events: bool,
) -> (AgentPlugin, Arc<StdMutex<Vec<Value>>>) {
    make_plugin_with_options(temp, base_url, auto_approve, host_events, false)
}

fn make_plugin_with_failing_publish(
    temp: &Path,
    base_url: String,
) -> (AgentPlugin, Arc<StdMutex<Vec<Value>>>) {
    make_plugin_with_options(temp, base_url, true, true, true)
}

fn make_plugin_with_options(
    temp: &Path,
    base_url: String,
    auto_approve: bool,
    host_events: bool,
    fail_events_publish: bool,
) -> (AgentPlugin, Arc<StdMutex<Vec<Value>>>) {
    let calls = Arc::new(StdMutex::new(Vec::new()));
    let recorded = Arc::clone(&calls);
    let client = Arc::new(SvcdPluginClient::new().with_host_caller(
        move |service, capability, arguments| {
            recorded
                .lock()
                .expect("host call lock")
                .push(json!({
                    "service": service,
                    "capability": capability,
                    "arguments": arguments,
                }));
            if fail_events_publish && capability == "events_publish" {
                return Err(agent_core::PluginError::Failed(
                    "host event publish failed".to_string(),
                ));
            }
            match capability {
                "flow_run_signal" => Ok(json!({"ok": true})),
                "services" => Ok(json!({"services": []})),
                _ => Ok(json!({})),
            }
        },
    ));
    let config = Config {
        base_url,
        model: "mock-model".to_string(),
        auto_approve,
        host_tools: false,
        web_tools: false,
        max_concurrent_sessions: 4,
        ..Config::default()
    };
    let plugin = AgentPlugin::new_with_host_client(config, temp, None, client, host_events)
        .expect("plugin");
    (plugin, calls)
}

fn flow_signal_calls(calls: &Arc<StdMutex<Vec<Value>>>) -> Vec<Value> {
    calls
        .lock()
        .expect("calls")
        .iter()
        .filter(|call| call["capability"] == "flow_run_signal")
        .cloned()
        .collect()
}

#[test]
fn idle_background_sessions_do_not_consume_running_concurrency_quota() {
    // max_concurrent_sessions=4 只限制运行中的 chat 回合；待运行的后台根会话
    // 由独立的 max_loaded_sessions（默认 0=不限）控制，不能在建会话时被 4+1 卡住。
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut plugin, _calls) = make_plugin(temp.path(), "http://127.0.0.1:9/v1".to_string(), true);
    let mut ids = Vec::new();
    for _ in 0..8 {
        let created = call_json(&mut plugin, "session_new", &json!({"active": false}));
        assert_eq!(created["active"], json!(false));
        ids.push(created["session_id"].as_str().expect("session id").to_string());
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 8, "8 个空闲后台根会话应全部创建成功");
}

#[test]
fn background_session_chat_is_addressable_without_stealing_active() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let base_url = start_model(move |_index, _request, stream| {
        let _ = release_rx.recv();
        write_response(stream, "200 OK", &text_sse("background reply"));
    });
    let (mut plugin, host_calls) = make_plugin(temp.path(), base_url, true);

    let active = call_json(&mut plugin, "session_new", &json!({}));
    let active_id = active["session_id"].as_str().expect("active id").to_string();
    let background = call_json(&mut plugin, "session_new", &json!({"active": false}));
    assert_eq!(background["active"], json!(false));
    let background_id = background["session_id"].as_str().expect("bg id").to_string();
    assert_ne!(active_id, background_id);

    // active 未被抢走。
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["session_id"], json!(active_id));

    let accepted = call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": background_id,
            "prompt": "先说一半",
            "notify": {
                "run_id": "run-1",
                "wait_id": "wait-1",
                "signal": "agent.turn_done",
                "key": "k1"
            }
        }),
    );
    assert_eq!(accepted["accepted"], json!(true));
    assert_eq!(accepted["session_id"], json!(background_id));
    wait_until("background session running", || {
        let status = call_json(
            &mut plugin,
            "session_status",
            &json!({"session_id": background_id}),
        );
        status["running"] == json!(true)
    });
    let status = call_json(
        &mut plugin,
        "session_status",
        &json!({"session_id": background_id}),
    );
    assert_eq!(status["active"], json!(false));
    assert_eq!(status["background"], json!(true));

    // state 可按后台 session_id 读，且不切换 active。
    let background_state = call_json(
        &mut plugin,
        "state",
        &json!({"session_id": background_id}),
    );
    assert_eq!(background_state["session_id"], json!(background_id));
    assert_eq!(background_state["running"], json!(true));
    let active_state = call_json(
        &mut plugin,
        "session_state",
        &json!({"session_id": active_id}),
    );
    assert_eq!(active_state["session_id"], json!(active_id));
    assert_eq!(active_state["running"], json!(false));
    let still_active = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(still_active["session_id"], json!(active_id));

    release_tx.send(()).expect("release model");
    wait_until("flow notify completed", || {
        flow_signal_calls(&host_calls)
            .iter()
            .any(|call| call["arguments"]["payload"]["status"] == "completed")
    });
    let notify = flow_signal_calls(&host_calls)
        .into_iter()
        .find(|call| call["arguments"]["payload"]["status"] == "completed")
        .expect("completed notify");
    assert_eq!(notify["service"], json!("svcd"));
    assert_eq!(notify["arguments"]["id"], json!("run-1"));
    assert_eq!(notify["arguments"]["wait_id"], json!("wait-1"));
    assert_eq!(notify["arguments"]["payload"]["session_id"], json!(background_id));
    assert_eq!(notify["arguments"]["payload"]["key"], json!("k1"));
    assert_eq!(notify["arguments"]["payload"]["signal"], json!("agent.turn_done"));

    // 回合结束后的会话仍可读只读视图/状态（不在内存里则是 background=false）。
    let done_status = call_json(
        &mut plugin,
        "session_status",
        &json!({"session_id": background_id}),
    );
    assert_eq!(done_status["running"], json!(false));
    let view = call_json(
        &mut plugin,
        "session_view",
        &json!({"session_id": background_id}),
    );
    assert_eq!(view["session_id"], json!(background_id));
    assert_eq!(view["messages_total"], json!(2));
}

#[test]
fn background_session_retry_turn_reuses_history_without_new_user_message() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    let (mut plugin, _host_calls) = make_plugin(temp.path(), base_url, true);
    let active = call_json(&mut plugin, "session_new", &json!({}));
    let active_id = active["session_id"].as_str().expect("active id").to_string();
    let background = call_json(&mut plugin, "session_new", &json!({"active": false}));
    let background_id = background["session_id"]
        .as_str()
        .expect("background id")
        .to_string();
    let accepted = call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": background_id, "prompt": "原始输入"}),
    );
    assert_eq!(accepted["accepted"], json!(true));
    wait_until("background first turn done", || {
        let view = call_json(
            &mut plugin,
            "session_view",
            &json!({"session_id": background_id}),
        );
        view["running"] == json!(false) && view["messages_total"].as_u64().unwrap_or(0) >= 2
    });
    let before = call_json(
        &mut plugin,
        "session_view",
        &json!({"session_id": background_id}),
    );
    assert_eq!(
        before["user_prompts"].as_array().map(Vec::len),
        Some(1),
        "首次 chat 只有一条用户消息"
    );

    let retried = call_json(
        &mut plugin,
        "retry_turn",
        &json!({"session_id": background_id, "max_model_steps": 8}),
    );
    assert_eq!(retried["accepted"], json!(true), "{retried}");
    assert_eq!(retried["session_id"], json!(background_id));
    wait_until("background retry done", || {
        let view = call_json(
            &mut plugin,
            "session_view",
            &json!({"session_id": background_id}),
        );
        view["running"] == json!(false) && view["messages_total"].as_u64().unwrap_or(0) >= 3
    });
    let after = call_json(
        &mut plugin,
        "session_view",
        &json!({"session_id": background_id}),
    );
    assert_eq!(
        after["user_prompts"].as_array().map(Vec::len),
        Some(1),
        "retry_turn 不能新增用户消息: {after}"
    );
    assert_eq!(after["messages_total"], json!(3));
    let state = call_json(&mut plugin, "state", &json!({}));
    assert_eq!(state["session_id"], json!(active_id), "retry 后台会话不抢 active");
}

#[test]
fn background_session_new_can_bind_workspace_inside_project() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (mut plugin, _calls) = make_plugin(
        temp.path(),
        "http://127.0.0.1:9/v1".to_string(),
        true,
    );
    let project = call_json(&mut plugin, "project_create", &json!({"name": "proj-ws"}));
    let project_path = PathBuf::from(
        project["project"]["path"]
            .as_str()
            .expect("project path"),
    );
    let worktree = project_path.join(".worktrees").join("ticket-1");
    std::fs::create_dir_all(&worktree).expect("worktree dir");
    let created = call_json(
        &mut plugin,
        "session_new",
        &json!({
            "project": "proj-ws",
            "active": false,
            "title": "T1 worktree",
            "workspace": worktree.to_string_lossy(),
        }),
    );
    assert_eq!(created["project"], json!("proj-ws"));
    assert_eq!(
        created["workspace"],
        json!(std::fs::canonicalize(&worktree).expect("canonical").to_string_lossy())
    );
    let session_id = created["session_id"].as_str().expect("session id").to_string();
    let list = call_json(&mut plugin, "sessions_list", &json!({}));
    let row = list["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["id"] == json!(session_id))
        .expect("worktree session listed");
    assert_eq!(row["project"], json!("proj-ws"));
    let state = call_json(
        &mut plugin,
        "session_state",
        &json!({"session_id": session_id}),
    );
    assert_eq!(
        std::fs::canonicalize(PathBuf::from(
            state["session_workspace"].as_str().expect("session workspace")
        ))
        .expect("state workspace"),
        std::fs::canonicalize(&worktree).expect("canonical")
    );
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside dir");
    let rejected = plugin.call(
        "session_new",
        &json!({
            "project": "proj-ws",
            "active": false,
            "workspace": outside.to_string_lossy(),
        }),
    );
    assert!(matches!(rejected, ToolOutcome::Error(_)), "outside workspace must be rejected");
    let active_rejected = plugin.call(
        "session_new",
        &json!({
            "project": "proj-ws",
            "active": true,
            "workspace": worktree.to_string_lossy(),
        }),
    );
    assert!(
        matches!(active_rejected, ToolOutcome::Error(_)),
        "workspace override is only for background sessions"
    );
}

#[test]
fn session_state_events_are_published_on_turn_start_and_end() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let base_url = start_model(move |_index, _request, stream| {
        let _ = release_rx.recv();
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    let (mut plugin, host_calls) =
        make_plugin_with_host_events(temp.path(), base_url, true, true);
    let created = call_json(&mut plugin, "session_new", &json!({}));
    let session_id = created["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let accepted = call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "hi"}),
    );
    assert_eq!(accepted["accepted"], json!(true));
    wait_until("running state event", || {
        host_calls.lock().expect("calls").iter().any(|call| {
            call["capability"] == "events_publish"
                && call["arguments"]["topic"] == "agent.session.state_changed"
                && call["arguments"]["payload"]["state"] == "running"
        })
    });
    let running = host_calls
        .lock()
        .expect("calls")
        .iter()
        .find(|call| {
            call["capability"] == "events_publish"
                && call["arguments"]["payload"]["state"] == "running"
        })
        .cloned()
        .expect("running event");
    assert_eq!(running["service"], json!("svcd"));
    assert_eq!(running["arguments"]["payload"]["session_id"], json!(session_id));
    assert_eq!(running["arguments"]["payload"]["running"], json!(true));
    assert!(running["arguments"]["payload"]["turn_id"].is_string());
    assert!(running["arguments"]["payload"].get("status").is_none());

    release_tx.send(()).expect("release model");
    wait_until("idle state event", || {
        host_calls.lock().expect("calls").iter().any(|call| {
            call["capability"] == "events_publish"
                && call["arguments"]["topic"] == "agent.session.state_changed"
                && call["arguments"]["payload"]["state"] == "idle"
        })
    });
    let idle = host_calls
        .lock()
        .expect("calls")
        .iter()
        .find(|call| {
            call["capability"] == "events_publish"
                && call["arguments"]["payload"]["state"] == "idle"
        })
        .cloned()
        .expect("idle event");
    assert_eq!(idle["arguments"]["payload"]["session_id"], json!(session_id));
    assert_eq!(idle["arguments"]["payload"]["running"], json!(false));
    assert_eq!(idle["arguments"]["payload"]["status"], json!("completed"));
}

#[test]
fn session_state_events_are_not_published_without_host_bridge() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    let (mut plugin, host_calls) = make_plugin(temp.path(), base_url, true);
    let created = call_json(&mut plugin, "session_new", &json!({}));
    let session_id = created["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "hi"}),
    );
    wait_until("turn done", || {
        let state = call_json(&mut plugin, "state", &json!({"session_id": session_id}));
        state["running"] == json!(false)
            && state["messages"].as_array().is_some_and(|rows| rows.len() >= 2)
    });
    assert!(
        host_calls
            .lock()
            .expect("calls")
            .iter()
            .all(|call| call["capability"] != "events_publish"),
        "plugin without host bridge must stay silent"
    );
}

#[test]
fn session_state_event_publish_failure_does_not_break_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    let (mut plugin, host_calls) = make_plugin_with_failing_publish(temp.path(), base_url);
    let created = call_json(&mut plugin, "session_new", &json!({}));
    let session_id = created["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "hi"}),
    );
    wait_until("turn done despite publish failure", || {
        let state = call_json(&mut plugin, "state", &json!({"session_id": session_id}));
        state["running"] == json!(false)
            && state["messages"].as_array().is_some_and(|rows| rows.len() >= 2)
    });
    assert!(host_calls
        .lock()
        .expect("calls")
        .iter()
        .any(|call| call["capability"] == "events_publish"));
}

#[test]
fn interrupted_lease_is_exposed_in_session_status() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    let (mut plugin, _calls) = make_plugin(temp.path(), base_url, true);
    let created = call_json(&mut plugin, "session_new", &json!({}));
    let session_text = created["session_id"].as_str().expect("session id").to_string();
    let session_id = parse_session_id(&session_text).expect("parse session id");
    turn_leases::mark_running(temp.path(), session_id, TurnId::from(9)).expect("mark");
    let recovered = turn_leases::recover_interrupted(temp.path());
    assert_eq!(recovered.len(), 1);
    let status = call_json(
        &mut plugin,
        "session_status",
        &json!({"session_id": session_text}),
    );
    assert_eq!(status["interrupted"], json!(true));
    assert_eq!(status["interrupted_turn"]["turn_id"], json!("turn-9"));
    turn_leases::mark_running(temp.path(), session_id, TurnId::from(10)).expect("new turn");
    let status = call_json(
        &mut plugin,
        "session_status",
        &json!({"session_id": session_text}),
    );
    assert_eq!(status["interrupted"], json!(false));
}

#[test]
fn interrupted_lease_publishes_event_after_restart() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    let session_id = SessionId::from(42);
    turn_leases::mark_running(temp.path(), session_id, TurnId::from(3)).expect("mark");
    let (plugin, host_calls) =
        make_plugin_with_host_events(temp.path(), base_url, true, true);
    plugin.publish_interrupted_turns();
    wait_until("interrupted host event", || {
        host_calls.lock().expect("calls").iter().any(|call| {
            call["capability"] == "events_publish"
                && call["arguments"]["topic"] == "agent.turn.interrupted"
        })
    });
    let event = host_calls
        .lock()
        .expect("calls")
        .iter()
        .find(|call| {
            call["capability"] == "events_publish"
                && call["arguments"]["topic"] == "agent.turn.interrupted"
        })
        .cloned()
        .expect("interrupted event");
    let payload = &event["arguments"]["payload"];
    assert_eq!(payload["session_id"], json!("session-42"));
    assert_eq!(payload["turn_id"], json!("turn-3"));
    assert_eq!(payload["reason"], json!("agent_restarted"));
    assert!(payload["interrupted_at_ms"].is_number());
}

#[test]
fn interrupted_lease_without_host_bridge_is_silent() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    turn_leases::mark_running(temp.path(), SessionId::from(42), TurnId::from(3))
        .expect("mark");
    let (plugin, calls) = make_plugin(temp.path(), base_url, true);
    plugin.publish_interrupted_turns();
    assert!(calls
        .lock()
        .expect("calls")
        .iter()
        .all(|call| call["capability"] != "events_publish"));
}

#[test]
fn interrupted_lease_retries_failed_publish() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    turn_leases::mark_running(temp.path(), SessionId::from(42), TurnId::from(3))
        .expect("mark");
    let (plugin, calls) = make_plugin_with_failing_publish(temp.path(), base_url);
    plugin.publish_interrupted_turns();
    wait_until("interrupted publish retry", || {
        calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|call| {
                call["capability"] == "events_publish"
                    && call["arguments"]["topic"] == "agent.turn.interrupted"
            })
            .count()
            >= 2
    });
}

#[test]
fn normal_turn_clears_turn_lease() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    let (mut plugin, _calls) = make_plugin(temp.path(), base_url, true);
    let created = call_json(&mut plugin, "session_new", &json!({"active": false}));
    let session_text = created["session_id"].as_str().expect("session id").to_string();
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_text, "prompt": "完成"}),
    );
    let path = temp.path().join("turn-leases.json");
    wait_until("normal turn clears lease", || {
        std::fs::read_to_string(&path)
            .map(|text| !text.contains(&session_text))
            .unwrap_or(true)
    });
    assert!(turn_leases::interrupted_for(
        temp.path(),
        parse_session_id(&session_text).expect("session id")
    )
    .is_none());
}

#[test]
fn interaction_questions_are_pending_by_session_and_answer_via_chat() {
    const QUESTION: &str = "```question\n{\"id\":\"deploy\",\"title\":\"怎么部署\",\"options\":[{\"id\":\"local\",\"label\":\"本地\"},{\"id\":\"remote\",\"label\":\"远端\"}],\"recommendation\":{\"selected\":[\"local\"]}}\n```";
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(move |index, _request, stream| {
        let body = if index == 0 {
            text_sse(QUESTION)
        } else {
            text_sse("收到选择")
        };
        write_response(stream, "200 OK", &body);
    });
    let (mut plugin, _calls) = make_plugin(temp.path(), base_url, true);
    let created = call_json(&mut plugin, "session_new", &json!({}));
    let session_id = created["session_id"].as_str().expect("session id").to_string();
    call_json(&mut plugin, "chat", &json!({"prompt": "提问"}));
    wait_until("question turn done", || {
        let state = call_json(&mut plugin, "state", &json!({}));
        state["running"] == json!(false)
            && state["messages"].as_array().is_some_and(|rows| rows.len() >= 2)
    });

    let pending = call_json(
        &mut plugin,
        "pending_interactions",
        &json!({"session_id": session_id}),
    );
    let items = pending["pending_interactions"].as_array().expect("pending");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["kind"], json!("question"));
    assert_eq!(items[0]["interactionId"], json!("deploy"));
    assert_eq!(items[0]["options"][0]["id"], json!("local"));
    assert_eq!(items[0]["recommendation"], json!({"selected": ["local"]}));

    // 回写走 chat.interaction_responses（按 session_id 寻址）。
    let accepted = call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": session_id,
            "prompt": "",
            "interaction_responses": [{
                "kind": "question",
                "interactionId": "deploy",
                "sourceMessageIndex": 1,
                "selected": ["remote"]
            }]
        }),
    );
    assert_eq!(accepted["accepted"], json!(true));
    wait_until("interaction answer processed", || {
        let pending = call_json(
            &mut plugin,
            "pending_interactions",
            &json!({"session_id": session_id}),
        );
        pending["pending_interactions"]
            .as_array()
            .is_some_and(|rows| rows.is_empty())
    });
}

#[test]
fn question_transition_events_are_published_at_turn_end() {
    const QUESTION: &str = "```question\n{\"id\":\"deploy\",\"title\":\"怎么部署\",\"options\":[{\"id\":\"local\",\"label\":\"本地\"},{\"id\":\"remote\",\"label\":\"远端\"}],\"recommendation\":{\"selected\":[\"local\"]}}\n```";
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(move |index, _request, stream| {
        let body = if index == 0 {
            text_sse(QUESTION)
        } else {
            text_sse("收到选择")
        };
        write_response(stream, "200 OK", &body);
    });
    let (mut plugin, host_calls) =
        make_plugin_with_host_events(temp.path(), base_url, true, true);
    let created = call_json(&mut plugin, "session_new", &json!({}));
    let session_id = created["session_id"].as_str().expect("session id").to_string();
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "提问"}),
    );

    let found_requested = |calls: &Arc<StdMutex<Vec<Value>>>| {
        calls
            .lock()
            .expect("calls")
            .iter()
            .find(|call| {
                call["capability"] == "events_publish"
                    && call["arguments"]["topic"] == "agent.question.requested"
            })
            .cloned()
    };
    wait_until("question requested event after turn end", || {
        found_requested(&host_calls).is_some()
    });
    let requested = found_requested(&host_calls).expect("question requested event");
    assert_eq!(
        requested["arguments"]["payload"]["session_id"],
        json!(session_id)
    );
    assert_eq!(
        requested["arguments"]["payload"]["interactions"],
        json!(["1:deploy"])
    );
    let state = call_json(
        &mut plugin,
        "state",
        &json!({"session_id": session_id}),
    );
    assert_eq!(state["pending_interactions"].as_array().map(Vec::len), Some(1));

    let accepted = call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": session_id,
            "prompt": "",
            "interaction_responses": [{
                "kind": "question",
                "interactionId": "deploy",
                "sourceMessageIndex": 1,
                "selected": ["remote"]
            }]
        }),
    );
    assert_eq!(accepted["accepted"], json!(true));
    let found_resolved = |calls: &Arc<StdMutex<Vec<Value>>>| {
        calls
            .lock()
            .expect("calls")
            .iter()
            .find(|call| {
                call["capability"] == "events_publish"
                    && call["arguments"]["topic"] == "agent.question.resolved"
            })
            .cloned()
    };
    wait_until("question resolved event after answer turn", || {
        found_resolved(&host_calls).is_some()
    });
    let resolved = found_resolved(&host_calls).expect("question resolved event");
    assert_eq!(
        resolved["arguments"]["payload"]["session_id"],
        json!(session_id)
    );
    assert_eq!(
        resolved["arguments"]["payload"]["interactions"],
        json!(["1:deploy"])
    );
    let state = call_json(
        &mut plugin,
        "state",
        &json!({"session_id": session_id}),
    );
    assert!(
        state["pending_interactions"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );
}

#[test]
fn pending_approvals_and_approve_work_for_a_background_session() {
    let temp = tempfile::tempdir().expect("tempdir");
    let outside = temp.path().join("outside-workspace.txt");
    let target = outside.to_string_lossy().to_string();
    let base_url = start_model(move |index, request, stream| {
        let body = if index == 0 {
            let args = json!({"path": target, "content": "hello"}).to_string();
            format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [{
                    "index": 0, "id": "call_write_1", "type": "function",
                    "function": {"name": "write_file", "arguments": args}
                }]}}]}),
                json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
            )
        } else {
            let _ = request.contains("\"role\":\"tool\"");
            text_sse("done")
        };
        write_response(stream, "200 OK", &body);
    });
    let (mut plugin, _calls) = make_plugin(temp.path(), base_url, false);
    let created = call_json(&mut plugin, "session_new", &json!({"active": false}));
    let session_id = created["session_id"].as_str().expect("session id").to_string();
    call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": session_id, "prompt": "写一个文件"}),
    );
    wait_until("approval pending", || {
        let pending = call_json(
            &mut plugin,
            "pending_approvals",
            &json!({"session_id": session_id}),
        );
        pending["pending_approvals"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    });
    let pending = call_json(
        &mut plugin,
        "pending_approvals",
        &json!({"session_id": session_id}),
    );
    let tool_call_id = pending["pending_approvals"][0]["tool_call_id"]
        .as_str()
        .expect("tool_call_id")
        .to_string();
    assert_eq!(pending["pending_approvals"][0]["session_id"], json!(session_id));

    let approved = call_json(
        &mut plugin,
        "approve",
        &json!({
            "session_id": session_id,
            "tool_call_id": tool_call_id,
            "decision": "approve",
            "remember": true
        }),
    );
    assert_eq!(approved["ok"], json!(true));
    wait_until("background turn finished", || {
        let status = call_json(
            &mut plugin,
            "session_status",
            &json!({"session_id": session_id}),
        );
        status["running"] == json!(false)
    });
    let pending = call_json(
        &mut plugin,
        "pending_approvals",
        &json!({"session_id": session_id}),
    );
    assert!(pending["pending_approvals"]
        .as_array()
        .is_some_and(|rows| rows.is_empty()));
}

#[test]
fn notify_reports_failed_and_cancelled_turns() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(move |_index, _request, stream| {
        write_response(stream, "401 Unauthorized", r#"{"error":{"message":"bad key"}}"#);
    });

    // 失败路径：401 模型错误 → failed 通知。
    let (mut plugin, calls) = make_plugin(temp.path(), base_url.clone(), true);
    let created = call_json(&mut plugin, "session_new", &json!({"active": false}));
    let session_id = created["session_id"].as_str().expect("session id").to_string();
    call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": session_id,
            "prompt": "会失败",
            "notify": {"run_id": "run-fail", "wait_id": "wait-fail", "key": "kf"}
        }),
    );
    wait_until("failed notify", || {
        flow_signal_calls(&calls)
            .iter()
            .any(|call| call["arguments"]["payload"]["status"] == "failed")
    });

    // 取消路径：slow 模型保持连接，按 session_id cancel → cancelled 通知。
    // 换一个总是缓慢响应的模型服务，避免复用上面的 401 模式。
    let cancel_base = start_model(move |_index, _request, stream| {
        let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"working\"}}]}\n\n",
        );
        let _ = stream.flush();
        // 保持流打开，让 cancel 发生在模型流中途；客户端中止连接后核心应产出 Cancelled。
        thread::sleep(Duration::from_secs(3));
        let _ = stream.write_all(b"data: [DONE]\n\n");
        let _ = stream.flush();
    });
    let (mut plugin2, calls2) = make_plugin(temp.path(), cancel_base, true);
    let created = call_json(&mut plugin2, "session_new", &json!({"active": false}));
    let cancel_id = created["session_id"].as_str().expect("session id").to_string();
    call_json(
        &mut plugin2,
        "chat",
        &json!({
            "session_id": cancel_id,
            "prompt": "会被取消",
            "notify": {"run_id": "run-cancel", "wait_id": "wait-cancel", "key": "kc"}
        }),
    );
    wait_until("cancel target running", || {
        let status = call_json(
            &mut plugin2,
            "session_status",
            &json!({"session_id": cancel_id}),
        );
        status["running"] == json!(true)
    });
    let cancelled = call_json(
        &mut plugin2,
        "cancel",
        &json!({"session_id": cancel_id}),
    );
    assert_eq!(cancelled["cancelling"], json!(true));
    wait_until("cancelled notify", || {
        flow_signal_calls(&calls2)
            .iter()
            .any(|call| call["arguments"]["payload"]["status"] == "cancelled")
    });
}

#[test]
fn chat_callbacks_are_parameter_driven_and_get_terminal_event() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("callback reply"));
    });
    let (mut plugin, host_calls) = make_plugin(temp.path(), base_url, true);
    let background = call_json(&mut plugin, "session_new", &json!({"active": false}));
    let background_id = background["session_id"].as_str().expect("bg id").to_string();
    let accepted = call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": background_id,
            "prompt": "带回调",
            "callbacks": [{
                "service": "svcd",
                "capability": "flow_run_signal",
                "arguments": {
                    "id": "run-cb",
                    "signal": "callback.done",
                    "key": "key-cb",
                    "payload": {"keep": true}
                }
            }]
        }),
    );
    assert_eq!(accepted["accepted"], json!(true));
    wait_until("callback call recorded", || !flow_signal_calls(&host_calls).is_empty());
    let call = flow_signal_calls(&host_calls).into_iter().next().expect("callback call");
    assert_eq!(call["service"], json!("svcd"));
    assert_eq!(call["capability"], json!("flow_run_signal"));
    assert_eq!(call["arguments"]["id"], json!("run-cb"));
    assert_eq!(call["arguments"]["signal"], json!("callback.done"));
    assert_eq!(call["arguments"]["key"], json!("key-cb"));
    assert_eq!(call["arguments"]["status"], json!("completed"));
    assert_eq!(call["arguments"]["session_id"], json!(background_id));
    assert!(call["arguments"]["turn_id"].as_str().is_some_and(|value| !value.is_empty()));
    assert_eq!(call["arguments"]["payload"]["keep"], json!(true));
    assert_eq!(call["arguments"]["payload"]["status"], json!("completed"));
    assert_eq!(call["arguments"]["payload"]["session_id"], json!(background_id));

    // 普通 UI 会话不传 callbacks：同一插件上不应产生任何 flow 回调。
    let before = flow_signal_calls(&host_calls).len();
    let ui_session = call_json(&mut plugin, "session_new", &json!({"active": false}));
    let ui_id = ui_session["session_id"].as_str().expect("ui id").to_string();
    let ui_chat = call_json(
        &mut plugin,
        "chat",
        &json!({"session_id": ui_id, "prompt": "普通 UI 回合"}),
    );
    assert_eq!(ui_chat["accepted"], json!(true));
    thread::sleep(Duration::from_millis(100));
    wait_until("ui turn finished", || {
        let status = call_json(
            &mut plugin,
            "session_status",
            &json!({"session_id": ui_id}),
        );
        status["running"] == json!(false)
    });
    thread::sleep(Duration::from_millis(100));
    assert_eq!(flow_signal_calls(&host_calls).len(), before);
}

#[test]
fn chat_max_model_steps_is_opt_in_and_aborts_a_tool_loop() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        let args = json!({"path": "README.md"}).to_string();
        let body = format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [{
                "index": 0, "id": "call_loop", "type": "function",
                "function": {"name": "read_file", "arguments": args}
            }]}}]}),
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
        );
        write_response(stream, "200 OK", &body);
    });
    let (mut plugin, host_calls) = make_plugin(temp.path(), base_url, true);
    let created = call_json(&mut plugin, "session_new", &json!({"active": false}));
    let session_id = created["session_id"].as_str().expect("session id").to_string();
    let accepted = call_json(
        &mut plugin,
        "chat",
        &json!({
            "session_id": session_id,
            "prompt": "循环读取",
            "max_model_steps": 2,
            "callbacks": [{
                "service": "svcd",
                "capability": "flow_run_signal",
                "arguments": {"id": "run-limit", "signal": "limit.done", "key": "key-limit"}
            }]
        }),
    );
    assert_eq!(accepted["accepted"], json!(true));
    wait_until("step-limit turn finished", || {
        let status = call_json(
            &mut plugin,
            "session_status",
            &json!({"session_id": session_id}),
        );
        status["running"] == json!(false)
    });
    wait_until("step-limit failed callback", || {
        flow_signal_calls(&host_calls)
            .iter()
            .any(|call| call["arguments"]["status"] == "failed")
    });
    let call = flow_signal_calls(&host_calls)
        .into_iter()
        .find(|call| call["arguments"]["id"] == json!("run-limit"))
        .expect("limit callback");
    assert_eq!(call["arguments"]["status"], json!("failed"));
    assert_eq!(call["arguments"]["event"]["status"], json!("failed"));
}

#[test]
fn session_view_paginates_user_turns_before_across_offsets() {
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
    use agent_core::{StoredContent, StoredMessage};
    let record = |role: Role, text: &str| SessionRecord::Message {
        turn_id: TurnId::from(1),
        message: StoredMessage {
            role,
            content: StoredContent::Text {
                text: text.to_string(),
            },
            reasoning_content: None,
            reasoning_signature: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            images: Vec::new(),
            tool_references: Vec::new(),
            metadata: None,
        },
    };
    plugin.runtime.block_on(async {
        for (role, text) in [
            (Role::User, "u1"),
            (Role::Assistant, "a1"),
            (Role::User, "u2"),
            (Role::Assistant, "a2"),
            (Role::User, "u3"),
            (Role::Assistant, "a3"),
            (Role::User, "u4"),
            (Role::Assistant, "a4"),
        ] {
            plugin
                .store
                .append(session_id, record(role, text))
                .await
                .expect("append message");
        }
    });
    let page = |plugin: &mut AgentPlugin, offset: usize, limit: usize| {
        call_json(
            plugin,
            "session_view",
            &json!({
                "session_id": session_id.to_string(),
                "offset": offset,
                "limit": limit,
            }),
        )
    };
    let first = page(&mut plugin, 0, 3);
    assert_eq!(first["messages_offset"], json!(0));
    assert_eq!(first["user_turns_before"], json!(0));
    let middle = page(&mut plugin, 3, 3);
    assert_eq!(middle["messages_offset"], json!(3));
    assert_eq!(middle["user_turns_before"], json!(2));
    let later = page(&mut plugin, 4, 2);
    assert_eq!(later["user_turns_before"], json!(2));
    let after_end = page(&mut plugin, 8, 5);
    assert_eq!(after_end["messages_offset"], json!(8));
    assert_eq!(after_end["messages"].as_array().expect("messages").len(), 0);
    assert_eq!(after_end["user_turns_before"], json!(4));
}
