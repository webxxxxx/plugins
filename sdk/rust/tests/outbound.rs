//! Outbound `svcd.call`: a fake host, real pipes, the protocol-1 runtime.
//!
//! These drive [`svcd_plugin::serve_on`] the way the daemon does. The host
//! sends a `tools/call`, reads the `svcd.call` the plugin emits, answers it, and
//! then reads the projected `tools/call` result. The process-wide sink means
//! the tests in this binary run one at a time.

use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};
use svcd_plugin::{Context, Peer, Plugin, ToolOutcome};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    match SERIAL.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

struct Proxy {
    peer: Peer,
}

impl Plugin for Proxy {
    const CAPABILITIES: &'static [&'static str] = &["probe", "slow"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        let outcome = match name {
            "probe" => self.peer.call("store", "search", arguments.clone()),
            "slow" => self.peer.call_with_timeout(
                "store",
                "search",
                arguments.clone(),
                Duration::from_millis(120),
            ),
            other => return ToolOutcome::error(format!("unknown tool: {other}")),
        };
        match outcome {
            Ok(value) => ToolOutcome::text(value.to_string()),
            Err(error) => ToolOutcome::error(error.to_string()),
        }
    }
}

struct Host {
    writer: Option<io::PipeWriter>,
    frames: Receiver<Value>,
    serve: Option<thread::JoinHandle<()>>,
    reader: Option<thread::JoinHandle<()>>,
}

impl Host {
    fn start(token: &str) -> Host {
        // The runtime reads the token from the environment, exactly like the
        // daemon's spawn. The tests are serialized, so this cannot race.
        std::env::set_var("SVCD_PLUGIN_TOKEN", token);

        let (plugin_read, to_plugin) = io::pipe().expect("host to plugin pipe");
        let (host_read, from_plugin) = io::pipe().expect("plugin to host pipe");

        let (sender, frames) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut lines = BufReader::new(host_read);
            let mut line = String::new();
            loop {
                line.clear();
                match lines.read_line(&mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let text = line.trim_end_matches(['\n', '\r']);
                if text.is_empty() {
                    continue;
                }
                let frame: Value = match serde_json::from_str(text) {
                    Ok(frame) => frame,
                    Err(_) => return,
                };
                if sender.send(frame).is_err() {
                    return;
                }
            }
        });

        let serve = thread::spawn(move || {
            let context = Context::from_env();
            let peer = context.peer();
            svcd_plugin::serve_on(plugin_read, from_plugin, context, Proxy { peer });
        });

        Host {
            writer: Some(to_plugin),
            frames,
            serve: Some(serve),
            reader: Some(reader),
        }
    }

    fn send(&mut self, frame: Value) {
        let writer = self.writer.as_mut().expect("host writer");
        writeln!(writer, "{frame}").expect("write a frame");
        writer.flush().expect("flush");
    }

    fn recv(&self) -> Value {
        self.frames
            .recv_timeout(Duration::from_secs(5))
            .expect("a plugin frame")
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // Closing the host side ends the plugin read loop. The reader thread
        // blocks on the other pipe, whose writer lives in the process-wide
        // sink for the rest of the test binary's life; do not join it.
        drop(self.writer.take());
        if let Some(handle) = self.serve.take() {
            let _ = handle.join();
        }
        let _ = self.reader.take();
    }
}

fn tools_call(id: u64, name: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments }
    })
}

fn content_text(frame: &Value) -> String {
    frame["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

#[test]
fn a_core_call_round_trips_through_the_host() {
    let _guard = serial();
    let mut host = Host::start("test-token");
    host.send(tools_call(1, "probe", json!({ "query": "x" })));

    let call = host.recv();
    assert_eq!(call["method"], "svcd.call");
    assert_eq!(call["params"]["token"], "test-token");
    assert_eq!(call["params"]["service"], "store");
    assert_eq!(call["params"]["capability"], "search");
    assert_eq!(call["params"]["arguments"], json!({ "query": "x" }));
    let call_id = call["id"].as_u64().expect("numeric id");

    host.send(json!({
        "jsonrpc": "2.0",
        "id": call_id,
        "result": { "ok": true, "items": [] }
    }));

    let reply = host.recv();
    assert_eq!(reply["id"], 1);
    assert_eq!(reply["result"]["isError"], false);
    let value: Value = serde_json::from_str(&content_text(&reply)).expect("JSON text");
    assert_eq!(value, json!({ "items": [], "ok": true }));
}

#[test]
fn a_refused_core_call_becomes_a_tool_error() {
    let _guard = serial();
    let mut host = Host::start("test-token");
    host.send(tools_call(2, "probe", json!({})));

    let call = host.recv();
    let call_id = call["id"].as_u64().expect("numeric id");
    host.send(json!({
        "jsonrpc": "2.0",
        "id": call_id,
        "error": { "code": -32001, "message": "unauthorized" }
    }));

    let reply = host.recv();
    assert_eq!(reply["id"], 2);
    assert_eq!(reply["result"]["isError"], true);
    assert!(
        content_text(&reply).contains("unauthorized"),
        "{}",
        content_text(&reply)
    );
}

#[test]
fn a_core_call_that_the_host_never_answers_times_out() {
    let _guard = serial();
    let mut host = Host::start("test-token");
    let started = Instant::now();
    host.send(tools_call(3, "slow", json!({})));

    let _call = host.recv();
    let reply = host.recv();
    assert_eq!(reply["id"], 3);
    assert_eq!(reply["result"]["isError"], true);
    assert!(
        content_text(&reply).contains("timed out"),
        "{}",
        content_text(&reply)
    );
    assert!(started.elapsed() >= Duration::from_millis(100));

    // The loop is still serving after one call gave up.
    host.send(tools_call(4, "probe", json!({})));
    let call = host.recv();
    let call_id = call["id"].as_u64().expect("numeric id");
    host.send(json!({ "jsonrpc": "2.0", "id": call_id, "result": { "n": 4 } }));
    let reply = host.recv();
    assert_eq!(reply["id"], 4);
    assert_eq!(reply["result"]["isError"], false);
}

#[test]
fn non_capability_and_missing_bridge_errors_keep_the_host_message() {
    let _guard = serial();
    let mut host = Host::start("test-token");
    for (tool_id, code, message, needle) in [
        (
            5u64,
            -32601i64,
            "target is not a core capability",
            "not a core capability",
        ),
        (
            6,
            -32603,
            "svcd.call is not available on this host",
            "not available on this host",
        ),
    ] {
        host.send(tools_call(tool_id, "probe", json!({})));
        let call = host.recv();
        let call_id = call["id"].as_u64().expect("numeric id");
        host.send(json!({
            "jsonrpc": "2.0",
            "id": call_id,
            "error": { "code": code, "message": message }
        }));
        let reply = host.recv();
        assert_eq!(reply["id"], tool_id);
        assert_eq!(reply["result"]["isError"], true);
        assert!(
            content_text(&reply).contains(needle),
            "{}",
            content_text(&reply)
        );
    }
}
