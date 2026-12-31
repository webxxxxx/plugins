#![cfg(test)]
//! 协议级 pump 测试：通过 `serve_on` + 真实 JSON-RPC 通知流验证普通 chat
//! 在 TurnStarted 时推送 transcript，而不是只在 turn_done 才让外部消息出现。

use super::session_addressing_tests::{call_json, make_plugin, start_model, text_sse, write_response};
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

#[test]
fn ordinary_chat_pushes_turn_started_transcript_before_turn_done() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base_url = start_model(|_index, _request, stream| {
        write_response(stream, "200 OK", &text_sse("reply"));
    });
    let (mut plugin, _host_calls) = make_plugin(temp.path(), base_url, true);
    let session = call_json(&mut plugin, "session_new", &json!({}));
    let session_id = session["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind protocol test");
    let address = listener.local_addr().expect("protocol test address");
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept protocol test");
        let reader = stream.try_clone().expect("reader clone");
        let writer = stream.try_clone().expect("writer clone");
        let _ = svcd_plugin::serve_on(
            reader,
            writer,
            svcd_plugin::Context::from_env(),
            plugin,
        );
    });
    let client = TcpStream::connect(address).expect("connect protocol test");
    client
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("read timeout");
    let mut client_writer = client.try_clone().expect("client writer");
    let mut frames = BufReader::new(client);
    let prompt = "external-serial-ticket-prompt-123";
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "chat",
            "arguments": {
                "session_id": session_id,
                "prompt": prompt,
                "max_model_steps": 4
            }
        }
    });
    client_writer
        .write_all(format!("{request}\n").as_bytes())
        .expect("write chat request");
    client_writer.flush().expect("flush chat request");

    let mut transcript_seen = false;
    let mut turn_done_seen = false;
    for _ in 0..500 {
        let mut line = String::new();
        match frames.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(frame) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if frame["method"] != "notifications/message" {
            continue;
        }
        let params = &frame["params"];
        if params["session_id"].as_str() != Some(session_id.as_str()) {
            continue;
        }
        match params["type"].as_str() {
            Some("transcript") if params["running"] == json!(true) && !turn_done_seen => {
                let has_prompt = params["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|message| {
                        message["role"] == json!("user")
                            && message["content"]
                                .as_str()
                                .is_some_and(|content| content.contains(prompt))
                    });
                if has_prompt {
                    transcript_seen = true;
                }
            }
            Some("turn_done") => {
                turn_done_seen = true;
                if transcript_seen {
                    break;
                }
            }
            _ => {}
        }
    }
    drop(frames);
    drop(client_writer);
    server.join().expect("protocol server thread");
    assert!(
        transcript_seen,
        "普通 chat 必须在 TurnStarted 推送包含新 user 消息的 running transcript"
    );
    assert!(
        turn_done_seen,
        "测试回合应正常完成并收到 turn_done"
    );
}
