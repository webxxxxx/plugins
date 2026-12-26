//! Service-mode `serve` must own the protocol channel privately.
//!
//! The fixture's public stdout is used for deliberate stray output and for a
//! child process that inherits stdio. Neither may add a line to the protocol
//! stdout; the host here reads the JSON-RPC frames directly.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Fixture {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Fixture {
    fn start() -> Fixture {
        let mut child = Command::new(env!("CARGO_BIN_EXE_stdio_fixture"))
            .env("SVCD_PLUGIN_TOKEN", "test-token")
            .env("SVCD_PLUGIN_ID", "stdio-fixture")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn fixture plugin");
        let stdin = child.stdin.take().expect("fixture stdin");
        let stdout = BufReader::new(child.stdout.take().expect("fixture stdout"));
        Fixture {
            child,
            stdin,
            stdout,
        }
    }

    fn call(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        });
        writeln!(self.stdin, "{frame}").expect("write call");
        self.stdin.flush().expect("flush call");

        loop {
            let mut line = String::new();
            let read = self
                .stdout
                .read_line(&mut line)
                .expect("read protocol stdout");
            assert!(read > 0, "plugin closed stdout before answering {name}");
            let text = line.trim_end_matches(['\n', '\r']);
            assert!(!text.is_empty(), "empty line on protocol stdout");
            let frame: Value = serde_json::from_str(text).unwrap_or_else(|error| {
                panic!("non-JSON line reached protocol stdout ({error}): {text:?}")
            });
            if frame.get("id").and_then(Value::as_u64) == Some(id) {
                return frame;
            }
            panic!("unexpected frame on protocol stdout: {frame}");
        }
    }

    fn text_result(&mut self, id: u64, name: &str, arguments: Value) -> String {
        let frame = self.call(id, name, arguments);
        assert!(frame.get("error").is_none(), "call failed: {frame}");
        assert_eq!(frame["result"]["isError"], false, "tool error: {frame}");
        frame["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("missing text result: {frame}"))
            .to_string()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn service_serve_keeps_protocol_private_from_children_and_stray_prints() {
    let mut fixture = Fixture::start();
    assert_eq!(
        fixture.text_result(1, "echo", json!({"message": "hello"})),
        "hello"
    );

    // The child writes "child-stdout-noise" through inherited stdio. It must
    // be inert stdio, not the JSON-RPC pipe.
    assert_eq!(
        fixture.text_result(2, "spawn_child", json!({})),
        "child finished"
    );
    assert_eq!(
        fixture.text_result(3, "echo", json!({"message": "after-child"})),
        "after-child"
    );

    // A handler printing to stdout must not corrupt the protocol either.
    assert_eq!(
        fixture.text_result(4, "stray_stdout", json!({})),
        "after-print"
    );
    assert_eq!(
        fixture.text_result(5, "echo", json!({"message": "after-stray"})),
        "after-stray"
    );
}

#[test]
fn context_from_env_removes_the_spawn_token_before_children_exist() {
    let mut fixture = Fixture::start();
    assert_eq!(
        fixture.text_result(1, "token_env", json!({})),
        "absent",
        "the host token must not remain in the environment for child processes"
    );
}
