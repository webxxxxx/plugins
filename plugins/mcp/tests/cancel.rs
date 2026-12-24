//! Explicit cancellation through the SDK's `notifications/cancelled`: the
//! upstream request must hear it, the late reply is discarded, and the session
//! (HTTP session id / stdio child) survives for the next call.

mod support;

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use mcp::app::App;
use mcp::loopback::SelfBind;
use serde_json::{json, Value};
use svcd_plugin::{serve_on_parallel, Context};

use support::{Reply, Request, StubServer};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("capture").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Capture {
    fn replies(&self) -> Vec<Value> {
        let text = String::from_utf8(self.0.lock().expect("capture").clone()).expect("utf-8");
        text.lines()
            .map(|line| serde_json::from_str(line).expect("reply is JSON"))
            .collect()
    }
}

fn wait_until(timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if check() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn call_frame(id: u64, capability: &str, arguments: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": capability, "arguments": arguments}
    })
    .to_string()
}

fn cancel_frame(id: u64) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": {"requestId": id, "reason": "cancelled"}
    })
    .to_string()
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mcp-cancel-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn initialize() -> Reply {
    Reply::json_with_session(
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "stub", "version": "1"}
        }),
        "sess-cancel",
    )
}

fn http_cancel() {
    let cancelled = Arc::new((Mutex::new(false), Condvar::new()));
    let state = Arc::clone(&cancelled);
    let handler = Arc::new(move |request: &Request| {
        if request.http_method == "DELETE" {
            return Reply::status(204, "");
        }
        match request.method() {
            "initialize" => initialize(),
            "notifications/initialized" => Reply::status(202, ""),
            "notifications/cancelled" => {
                let (lock, ready) = &*state;
                *lock.lock().expect("cancel flag") = true;
                ready.notify_all();
                Reply::status(202, "")
            }
            "tools/call" => match request.body["params"]["name"].as_str() {
                Some("slow") => {
                    let (lock, ready) = &*state;
                    let guard = lock.lock().expect("cancel flag");
                    let _ = ready
                        .wait_timeout_while(guard, Duration::from_secs(3), |flag| !*flag)
                        .expect("wait for cancel");
                    Reply::json(json!({
                        "content": [{"type": "text", "text": "late"}]
                    }))
                }
                Some("echo") => Reply::json(json!({
                    "content": [{"type": "text", "text": "{\"echo\":{\"ok\":true}}"}]
                })),
                _ => Reply::status(400, "unexpected tool"),
            },
            _ => Reply::status(400, "unexpected method"),
        }
    });
    let server = StubServer::start(handler);
    let dir = temp_dir("http");
    let path = dir.join("config.json");
    let document = json!({
        "servers": [
            {"name": "gh", "transport": "http", "url": server.url, "timeout_ms": 5000}
        ]
    });
    std::fs::write(&path, serde_json::to_string(&document).expect("config")).expect("write");
    let app = App::new(Some(path), Some(dir.clone()), SelfBind::empty());

    let (plugin, mut host) = io::pipe().expect("pipe");
    let writer = Capture::default();
    let served = {
        let writer = writer.clone();
        std::thread::spawn(move || serve_on_parallel(plugin, writer, Context::from_env(), app))
    };

    host.write_all(
        format!(
            "{}\n",
            call_frame(
                1,
                "call",
                json!({"server": "gh", "tool": "slow", "arguments": {}})
            )
        )
        .as_bytes(),
    )
    .expect("call frame");
    host.flush().expect("flush");
    assert!(
        wait_until(Duration::from_secs(2), || {
            server
                .requests()
                .iter()
                .any(|request| request.method() == "tools/call")
        }),
        "the slow call never reached the server"
    );

    host.write_all(format!("{}\n", cancel_frame(1)).as_bytes())
        .expect("cancel frame");
    host.flush().expect("flush");
    assert!(
        wait_until(Duration::from_secs(2), || {
            server
                .requests()
                .iter()
                .any(|request| request.method() == "notifications/cancelled")
        }),
        "the cancelled call must notify the HTTP server"
    );
    let requests = server.requests();
    let slow_upstream_id = requests
        .iter()
        .find(|request| {
            request.method() == "tools/call" && request.body["params"]["name"] == "slow"
        })
        .and_then(|request| request.body["id"].as_u64())
        .expect("slow upstream request id");
    let notify = requests
        .iter()
        .find(|request| request.method() == "notifications/cancelled")
        .expect("cancel notification");
    assert_eq!(notify.body["params"]["requestId"], json!(slow_upstream_id));
    assert_eq!(notify.headers["mcp-session-id"], "sess-cancel");
    assert!(
        wait_until(Duration::from_secs(2), || {
            writer.replies().iter().any(|reply| reply["id"] == json!(1))
        }),
        "the cancelled call must still finish its worker"
    );
    let reply = writer
        .replies()
        .into_iter()
        .find(|reply| reply["id"] == json!(1))
        .expect("reply 1");
    assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains("cancel"), "{text}");
    assert!(
        !text.contains("late"),
        "the late reply must be discarded: {text}"
    );

    host.write_all(
        format!(
            "{}\n",
            call_frame(
                2,
                "call",
                json!({"server": "gh", "tool": "echo", "arguments": {}})
            )
        )
        .as_bytes(),
    )
    .expect("second call");
    host.flush().expect("flush");
    assert!(
        wait_until(Duration::from_secs(2), || {
            writer.replies().iter().any(|reply| reply["id"] == json!(2))
        }),
        "the session must serve the next call after a cancel"
    );
    let reply = writer
        .replies()
        .into_iter()
        .find(|reply| reply["id"] == json!(2))
        .expect("reply 2");
    assert_eq!(reply["result"]["isError"], json!(false), "{reply}");
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains("echo"), "{text}");
    assert_eq!(
        server
            .requests()
            .iter()
            .filter(|request| request.method() == "initialize")
            .count(),
        1,
        "cancelling must not re-initialize the HTTP session"
    );
    drop(host);
    served.join().expect("serve thread");
    let _ = std::fs::remove_dir_all(&dir);
}

fn stdio_cancel() {
    let dir = temp_dir("stdio");
    let log = dir.join("stub.log");
    let path = dir.join("config.json");
    let document = json!({
        "servers": [
            {
                "name": "local",
                "transport": "stdio",
                "command": env!("CARGO_BIN_EXE_mcp-stub-stdio"),
                "timeout_ms": 5000,
                "env": {"MCP_STUB_LOG": log.to_string_lossy()}
            }
        ]
    });
    std::fs::write(&path, serde_json::to_string(&document).expect("config")).expect("write");
    let app = App::new(Some(path), Some(dir.clone()), SelfBind::empty());

    let (plugin, mut host) = io::pipe().expect("pipe");
    let writer = Capture::default();
    let served = {
        let writer = writer.clone();
        std::thread::spawn(move || serve_on_parallel(plugin, writer, Context::from_env(), app))
    };

    host.write_all(
        format!(
            "{}\n",
            call_frame(
                1,
                "call",
                json!({"server": "local", "tool": "slow", "arguments": {}})
            )
        )
        .as_bytes(),
    )
    .expect("call frame");
    host.flush().expect("flush");
    assert!(
        wait_until(Duration::from_secs(2), || {
            std::fs::read_to_string(&log)
                .map(|text| text.contains("\"slow\""))
                .unwrap_or(false)
        }),
        "the slow call never reached the stdio server"
    );

    let cancel_began = Instant::now();
    host.write_all(format!("{}\n", cancel_frame(1)).as_bytes())
        .expect("cancel frame");
    host.flush().expect("flush");
    assert!(
        wait_until(Duration::from_secs(2), || {
            writer.replies().iter().any(|reply| reply["id"] == json!(1))
        }),
        "the cancelled stdio call must return promptly"
    );
    assert!(
        cancel_began.elapsed() < Duration::from_secs(1),
        "the stdio cancel path must not wait for the slow tool"
    );
    let reply = writer
        .replies()
        .into_iter()
        .find(|reply| reply["id"] == json!(1))
        .expect("reply 1");
    assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains("cancel"), "{text}");

    host.write_all(
        format!(
            "{}\n",
            call_frame(
                2,
                "call",
                json!({"server": "local", "tool": "echo", "arguments": {"x": 1}, "timeout_ms": 5000})
            )
        )
        .as_bytes(),
    )
    .expect("second call");
    host.flush().expect("flush");
    assert!(
        wait_until(Duration::from_secs(4), || {
            writer.replies().iter().any(|reply| reply["id"] == json!(2))
        }),
        "the stdio child must serve the next call after a cancel"
    );
    let reply = writer
        .replies()
        .into_iter()
        .find(|reply| reply["id"] == json!(2))
        .expect("reply 2");
    assert_eq!(reply["result"]["isError"], json!(false), "{reply}");
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert_eq!(text, "{\"echo\":{\"x\":1}}");

    let text = std::fs::read_to_string(&log).expect("stub log");
    let entries: Vec<Value> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("log line"))
        .collect();
    let pid = entries[0]["pid"].as_u64().expect("pid");
    assert!(
        entries
            .iter()
            .all(|entry| entry["pid"].as_u64() == Some(pid)),
        "the stdio child must not be respawned"
    );
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry["message"]["method"] == "initialize")
            .count(),
        1,
        "one child means one initialize handshake"
    );
    let slow_id = entries
        .iter()
        .find(|entry| {
            entry["message"]["method"] == "tools/call"
                && entry["message"]["params"]["name"] == "slow"
        })
        .and_then(|entry| entry["message"]["id"].as_u64())
        .expect("slow request id");
    let cancel_index = entries
        .iter()
        .position(|entry| entry["message"]["method"] == "notifications/cancelled")
        .expect("the cancelled call must notify the stdio server");
    assert_eq!(
        entries[cancel_index]["message"]["params"]["requestId"],
        json!(slow_id)
    );
    let echo_index = entries
        .iter()
        .position(|entry| {
            entry["message"]["method"] == "tools/call"
                && entry["message"]["params"]["name"] == "echo"
        })
        .expect("echo request");
    assert!(
        cancel_index < echo_index,
        "the cancellation notice must be sent before the next call"
    );
    drop(host);
    served.join().expect("serve thread");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explicit_cancel_notifies_both_transports_and_reuses_their_sessions() {
    // The SDK installs one process-wide output sink, so the two runtime
    // scenarios run sequentially inside one test.
    http_cancel();
    stdio_cancel();
}
