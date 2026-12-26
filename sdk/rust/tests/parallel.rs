//! Parallel serving: real overlap, panic isolation, per-call cancellation.
//!
//! The runtime installs one process-wide output sink, so all three scenarios
//! live in one `#[test]` and run sequentially — the same constraint
//! `outbound.rs` documents.

use serde_json::{json, Value};
use std::io::{self, Write};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use svcd_plugin::{
    serve_on_parallel, CallCancel, Context, ParallelPlugin, ToolOutcome, MAX_FRAME_BYTES,
};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Capture {
    fn replies(&self) -> Vec<Value> {
        let text = String::from_utf8(self.0.lock().unwrap().clone()).expect("utf-8 replies");
        text.lines()
            .map(|line| serde_json::from_str(line).expect("reply is JSON"))
            .collect()
    }
}

fn call_frame(id: u64, name: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}","arguments":{{}}}}}}"#
    )
}

fn serve_frames(plugin: impl ParallelPlugin, frames: &[String]) -> Vec<Value> {
    let writer = Capture::default();
    let body = frames.join("\n") + "\n";
    serve_on_parallel(
        io::Cursor::new(body.into_bytes()),
        writer.clone(),
        Context::from_env(),
        plugin,
    );
    writer.replies()
}

/// Two calls that both wait for the other: only a runtime that runs them at the
/// same time lets both get past the gate. A serialised one times out on the
/// first call and answers it with an error.
fn overlap() {
    struct Gate {
        entered: Mutex<usize>,
        ready: Condvar,
    }
    struct Overlap {
        gate: Arc<Gate>,
    }
    impl ParallelPlugin for Overlap {
        const CAPABILITIES: &'static [&'static str] = &["probe"];

        fn call(&self, _name: &str, _arguments: &Value) -> ToolOutcome {
            let mut entered = self.gate.entered.lock().unwrap();
            *entered += 1;
            self.gate.ready.notify_all();
            let (entered, _) = self
                .gate
                .ready
                .wait_timeout_while(entered, Duration::from_secs(3), |count| *count < 2)
                .unwrap();
            if *entered >= 2 {
                ToolOutcome::text("overlapped")
            } else {
                ToolOutcome::error("the second call never started while the first was running")
            }
        }
    }

    let replies = serve_frames(
        Overlap {
            gate: Arc::new(Gate {
                entered: Mutex::new(0),
                ready: Condvar::new(),
            }),
        },
        &[call_frame(1, "probe"), call_frame(2, "probe")],
    );
    assert_eq!(replies.len(), 2, "both calls must be answered");
    for reply in replies {
        assert_eq!(reply["result"]["isError"], json!(false), "{reply}");
    }
}

/// One panicking capability answers an error and leaves the pool usable: the
/// next call still succeeds.
fn panic_isolation() {
    struct Panicky;
    impl ParallelPlugin for Panicky {
        const CAPABILITIES: &'static [&'static str] = &["boom", "ok"];

        fn call(&self, name: &str, _arguments: &Value) -> ToolOutcome {
            if name == "boom" {
                panic!("deliberate test panic");
            }
            ToolOutcome::text("alive")
        }
    }

    let replies = serve_frames(Panicky, &[call_frame(1, "boom"), call_frame(2, "ok")]);
    assert_eq!(replies.len(), 2, "both calls must be answered");
    let by_id: std::collections::HashMap<String, Value> = replies
        .into_iter()
        .map(|reply| (reply["id"].to_string(), reply))
        .collect();
    assert_eq!(by_id["1"]["result"]["isError"], json!(true));
    assert!(by_id["1"]["result"]["content"][0]["text"]
        .as_str()
        .expect("text")
        .contains("panicked"));
    assert_eq!(by_id["2"]["result"]["isError"], json!(false));
}

/// `notifications/cancelled` must fire the in-flight call's token: the
/// capability returns early instead of burning the worker for 5 s.
fn cancellation() {
    struct Slow {
        started: mpsc::Sender<()>,
    }
    impl ParallelPlugin for Slow {
        const CAPABILITIES: &'static [&'static str] = &["slow"];

        fn call(&self, _name: &str, _arguments: &Value) -> ToolOutcome {
            ToolOutcome::error("this capability needs cancellation")
        }

        fn call_cancellable(
            &self,
            cancel: &CallCancel,
            _name: &str,
            _arguments: &Value,
        ) -> ToolOutcome {
            let _ = self.started.send(());
            if cancel.sleep(Duration::from_secs(5)) {
                ToolOutcome::error("cancelled")
            } else {
                ToolOutcome::text("finished")
            }
        }
    }

    let (plugin, mut host) = io::pipe().expect("pipe");
    let writer = Capture::default();
    let (started_tx, started_rx) = mpsc::channel();
    let served = {
        let writer = writer.clone();
        thread::spawn(move || {
            serve_on_parallel(
                plugin,
                writer,
                Context::from_env(),
                Slow {
                    started: started_tx,
                },
            )
        })
    };

    host.write_all(format!("{}\n", call_frame(7, "slow")).as_bytes())
        .expect("call frame");
    host.flush().expect("flush");
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the call must start");

    let cancel = r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":7,"reason":"timeout"}}"#;
    let began = Instant::now();
    host.write_all(format!("{cancel}\n").as_bytes())
        .expect("cancel frame");
    host.flush().expect("flush");
    drop(host);
    served.join().expect("serve thread");

    assert!(
        began.elapsed() < Duration::from_secs(3),
        "the cancellation token did not reach the running call"
    );
    let replies = writer.replies();
    let reply = replies.last().expect("one reply");
    assert_eq!(reply["id"], json!(7));
    assert_eq!(reply["result"]["isError"], json!(true));
    assert_eq!(reply["result"]["content"][0]["text"], json!("cancelled"));
}

/// 一帧超过 1 MiB 时回协议错误但继续服务；下一帧仍被正常应答。
fn oversized_frame_keeps_loop_alive() {
    struct Echo;
    impl ParallelPlugin for Echo {
        const CAPABILITIES: &'static [&'static str] = &["ping"];

        fn call(&self, _name: &str, _arguments: &Value) -> ToolOutcome {
            ToolOutcome::text("pong")
        }
    }

    let huge = "x".repeat(MAX_FRAME_BYTES + 64);
    let replies = serve_frames(Echo, &[huge, call_frame(9, "ping")]);
    assert_eq!(replies.len(), 2, "oversized frame must not stop the loop: {replies:?}");
    assert_eq!(replies[0]["error"]["code"], json!(-32700));
    assert_eq!(replies[1]["id"], json!(9));
    assert_eq!(replies[1]["result"]["isError"], json!(false));
}

#[test]
fn parallel_serve_overlaps_isolates_and_cancels() {
    overlap();
    panic_isolation();
    cancellation();
    oversized_frame_keeps_loop_alive();
}
