//! 协议层测试：经 `serve_on_parallel` 走宿主帧，验证并发串行化、取消、硬超时、
//! 插件停止关 stdin，以及插件 stdout 只有协议帧。

mod common;

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::{serve_on_parallel, Context};
use zword::ZwordApp;

use common::TestEnv;

/// SDK 的协议输出 sink 是进程全局的；同一测试二进制的多个场景必须串行，避免
/// stdout 帧落到别的测试的捕获里。
fn protocol_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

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
    fn lines(&self) -> Vec<String> {
        let text = String::from_utf8(self.0.lock().expect("capture").clone()).expect("utf-8");
        text.lines().map(str::to_string).collect()
    }

    /// 把捕获到的每行都按协议帧解析；非 JSON 行会在这里 panic（stdout 无日志）。
    fn replies(&self) -> Vec<Value> {
        self.lines()
            .into_iter()
            .map(|line| serde_json::from_str::<Value>(&line).expect("protocol line is JSON"))
            .collect()
    }

    fn reply(&self, id: u64) -> Option<Value> {
        self.replies()
            .into_iter()
            .find(|reply| reply["id"] == json!(id))
    }
}

struct Harness {
    host: io::PipeWriter,
    capture: Capture,
    served: Option<JoinHandle<()>>,
}

impl Harness {
    fn start(env: &TestEnv, timeout_ms: u64) -> Harness {
        let mut config = env.config.clone();
        config.timeout_ms = timeout_ms;
        let context = Context::from_env();
        let app = ZwordApp::with_config(&context, config);
        let (plugin, host) = io::pipe().expect("pipe");
        let capture = Capture::default();
        let writer = capture.clone();
        let served = std::thread::spawn(move || {
            serve_on_parallel(plugin, writer, Context::from_env(), app);
        });
        Harness {
            host,
            capture,
            served: Some(served),
        }
    }

    fn send(&mut self, frame: Value) {
        self.host
            .write_all(format!("{}\n", frame).as_bytes())
            .expect("write frame");
        self.host.flush().expect("flush");
    }

    fn call(&mut self, id: u64, arguments: Value) {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": "zword_call", "arguments": arguments}
        }));
    }

    fn cancel(&mut self, id: u64) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": {"requestId": id, "reason": "cancelled"}
        }));
    }

    fn wait_reply(&self, id: u64, timeout: Duration) -> Option<Value> {
        wait_until(timeout, || self.capture.reply(id).is_some());
        self.capture.reply(id)
    }

    /// 发 svcd.shutdown 等 serve 线程退出（插件停止）。
    fn stop(mut self) -> Capture {
        self.send(json!({"jsonrpc": "2.0", "id": 900, "method": "svcd.shutdown"}));
        let served = self.served.take().expect("served");
        served.join().expect("serve thread");
        self.capture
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

fn text_of_reply(reply: &Value) -> String {
    assert_eq!(
        reply["result"]["isError"],
        json!(false),
        "unexpected error: {reply}"
    );
    reply["result"]["content"][0]["text"]
        .as_str()
        .expect("text block")
        .to_string()
}

fn error_text(reply: &Value) -> String {
    assert_eq!(
        reply["result"]["isError"],
        json!(true),
        "expected error: {reply}"
    );
    reply["result"]["content"][0]["text"]
        .as_str()
        .expect("text block")
        .to_string()
}

fn tool_calls(env: &TestEnv) -> Vec<(Value, String)> {
    env.messages()
        .into_iter()
        .filter(|message| message["method"] == json!("tools/call"))
        .map(|message| {
            (
                message["id"].clone(),
                message["params"]["name"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

#[test]
fn concurrent_calls_are_serialized_and_correlated_by_id() {
    let _guard = protocol_lock();
    let env = TestEnv::new("serialize", 120_000);
    let mut harness = Harness::start(&env, 120_000);

    harness.call(
        1,
        json!({"tool": "slow", "arguments": {"ms": 400, "tag": "first"}}),
    );
    assert!(
        env.wait_for(Duration::from_secs(2), |entries| {
            entries.iter().any(|entry| {
                entry["event"] == "message" && entry["message"]["method"] == "tools/call"
            })
        }),
        "slow 请求应已到达引擎并占住 in-flight 槽位"
    );
    harness.call(2, json!({"tool": "echo", "arguments": {"tag": "second"}}));

    let reply1 = harness
        .wait_reply(1, Duration::from_secs(5))
        .expect("reply 1");
    let reply2 = harness
        .wait_reply(2, Duration::from_secs(5))
        .expect("reply 2");

    let first = text_of_reply(&reply1);
    let second = text_of_reply(&reply2);
    assert!(
        first.contains("\"first\""),
        "id 1 拿到 slow 的结果：{first}"
    );
    assert!(!first.contains("\"second\""), "id 关联不得串线：{first}");
    assert!(
        second.contains("\"second\""),
        "id 2 拿到 echo 的结果：{second}"
    );

    let replies = harness.capture.replies();
    let index1 = replies
        .iter()
        .position(|r| r["id"] == json!(1))
        .expect("reply 1");
    let index2 = replies
        .iter()
        .position(|r| r["id"] == json!(2))
        .expect("reply 2");
    assert!(
        index1 < index2,
        "同一子进程一条 in-flight：echo 必须排在 slow 之后：{replies:?}"
    );

    let calls = tool_calls(&env);
    let names: Vec<&str> = calls.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, vec!["slow", "echo"], "串行转发，不并发写子进程");
    assert_ne!(calls[0].0, calls[1].0, "每条请求有独立 id");
    assert_eq!(env.start_pids().len(), 1, "常驻复用，不重启");

    let capture = harness.stop();
    assert!(
        capture
            .lines()
            .iter()
            .all(|line| serde_json::from_str::<Value>(line).is_ok()),
        "stdout 只有协议帧：{:?}",
        capture.lines()
    );
}

#[test]
fn cancelling_a_queued_request_returns_cancel_error_and_skips_upstream_call() {
    let _guard = protocol_lock();
    let env = TestEnv::new("cancel-queued", 120_000);
    let mut harness = Harness::start(&env, 120_000);

    harness.call(
        1,
        json!({"tool": "slow", "arguments": {"ms": 1200, "tag": "long"}}),
    );
    assert!(
        env.wait_for(Duration::from_secs(2), |entries| {
            entries.iter().any(|entry| {
                entry["event"] == "message"
                    && entry["message"]["method"] == "tools/call"
                    && entry["message"]["params"]["name"] == "slow"
            })
        }),
        "slow 请求应已到达引擎"
    );
    harness.call(2, json!({"tool": "echo", "arguments": {"tag": "queued"}}));
    let cancelled_at = Instant::now();
    harness.cancel(2);

    let reply2 = harness
        .wait_reply(2, Duration::from_secs(2))
        .expect("cancelled queued request must finish");
    assert!(
        cancelled_at.elapsed() < Duration::from_millis(700),
        "排队的取消请求要立刻得到取消错误，不能等 slow 返回"
    );
    let text = error_text(&reply2);
    assert!(
        text.contains("取消") && text.contains("cancelled"),
        "{text}"
    );

    let reply1 = harness
        .wait_reply(1, Duration::from_secs(4))
        .expect("in-flight request still completes");
    let first = text_of_reply(&reply1);
    assert!(first.contains("\"long\""), "{first}");

    let names: Vec<String> = tool_calls(&env).into_iter().map(|(_, name)| name).collect();
    assert_eq!(
        names,
        vec!["slow".to_string()],
        "排队中被取消的请求不得发出上游 tools/call：{names:?}"
    );

    let capture = harness.stop();
    assert!(capture
        .lines()
        .iter()
        .all(|line| serde_json::from_str::<Value>(line).is_ok()));
}

#[test]
fn cancelling_an_in_flight_request_notifies_engine_and_reuses_child() {
    let _guard = protocol_lock();
    let env = TestEnv::new("cancel-inflight", 120_000);
    let mut harness = Harness::start(&env, 120_000);

    harness.call(
        1,
        json!({"tool": "slow", "arguments": {"ms": 1200, "tag": "inflight"}}),
    );
    assert!(
        env.wait_for(Duration::from_secs(2), |entries| {
            entries.iter().any(|entry| {
                entry["event"] == "message" && entry["message"]["method"] == "tools/call"
            })
        }),
        "slow 请求应已到达引擎"
    );
    let slow_id = tool_calls(&env)[0].0.clone();
    let cancelled_at = Instant::now();
    harness.cancel(1);

    let reply1 = harness
        .wait_reply(1, Duration::from_secs(2))
        .expect("cancelled in-flight request must finish");
    assert!(
        cancelled_at.elapsed() < Duration::from_millis(700),
        "在途取消要立刻返回"
    );
    let text = error_text(&reply1);
    assert!(
        text.contains("取消") && text.contains("cancelled"),
        "{text}"
    );

    assert!(
        env.wait_for(Duration::from_secs(2), |entries| {
            entries.iter().any(|entry| {
                entry["event"] == "message"
                    && entry["message"]["method"] == "notifications/cancelled"
                    && entry["message"]["params"]["requestId"] == slow_id
            })
        }),
        "在途取消应向引擎发 notifications/cancelled，携带上游请求 id"
    );

    // 取消后同一子进程继续服务下一次调用。
    harness.call(2, json!({"tool": "echo", "arguments": {"tag": "next"}}));
    let reply2 = harness
        .wait_reply(2, Duration::from_secs(3))
        .expect("next call after cancel");
    let second = text_of_reply(&reply2);
    assert!(second.contains("\"next\""), "{second}");
    assert_eq!(env.start_pids().len(), 1, "取消不重启子进程");
    let initializes = env
        .messages()
        .iter()
        .filter(|message| message["method"] == json!("initialize"))
        .count();
    assert_eq!(initializes, 1, "取消不重新握手");

    let capture = harness.stop();
    assert!(capture
        .lines()
        .iter()
        .all(|line| serde_json::from_str::<Value>(line).is_ok()));
}

#[test]
fn hard_timeout_returns_error_and_counts_queue_time_against_each_call() {
    let _guard = protocol_lock();
    let env = TestEnv::new("timeout", 120_000);
    let mut harness = Harness::start(&env, 400);

    let began = Instant::now();
    harness.call(
        1,
        json!({"tool": "slow", "arguments": {"ms": 1200, "tag": "first"}}),
    );
    std::thread::sleep(Duration::from_millis(30));
    harness.call(
        2,
        json!({"tool": "slow", "arguments": {"ms": 1200, "tag": "second"}}),
    );

    let reply1 = harness
        .wait_reply(1, Duration::from_secs(2))
        .expect("call 1 must time out");
    let reply2 = harness
        .wait_reply(2, Duration::from_secs(2))
        .expect("call 2 must time out");
    let elapsed = began.elapsed();
    assert!(
        elapsed < Duration::from_millis(1100),
        "两条请求都要在各自硬超时内返回（排队时间也计入），实际 {elapsed:?}"
    );

    for reply in [&reply1, &reply2] {
        let text = error_text(reply);
        assert!(
            text.contains("超时") && text.contains("timeout"),
            "明确的超时错误：{text}"
        );
    }

    assert!(
        env.wait_for(Duration::from_secs(2), |entries| {
            entries.iter().any(|entry| {
                entry["event"] == "message"
                    && entry["message"]["method"] == "notifications/cancelled"
                    && entry["message"]["params"]["reason"] == "timeout"
            })
        }),
        "在途超时要尽力通知引擎取消"
    );

    let capture = harness.stop();
    assert!(capture
        .lines()
        .iter()
        .all(|line| serde_json::from_str::<Value>(line).is_ok()));
}

#[test]
fn hard_timeout_marks_child_untrusted_and_next_call_restarts() {
    let _guard = protocol_lock();
    let env = TestEnv::new("timeout-restart", 120_000);
    let mut harness = Harness::start(&env, 400);

    harness.call(
        1,
        json!({"tool": "slow", "arguments": {"ms": 1200, "tag": "stuck"}}),
    );
    let reply1 = harness
        .wait_reply(1, Duration::from_secs(2))
        .expect("slow call must time out");
    let text = error_text(&reply1);
    assert!(text.contains("超时"), "{text}");

    // 硬超时后子进程状态不可信：下一次调用自动重启并正常返回。
    harness.call(2, json!({"tool": "echo", "arguments": {"tag": "fresh"}}));
    let reply2 = harness
        .wait_reply(2, Duration::from_secs(3))
        .expect("next call must recover after the timeout");
    let recovered = text_of_reply(&reply2);
    assert!(recovered.contains("\"fresh\""), "{recovered}");

    let pids = env.start_pids();
    assert_eq!(pids.len(), 2, "硬超时后下次调用重启子进程：{pids:?}");
    assert_ne!(pids[0], pids[1]);
    let initializes = env
        .messages()
        .iter()
        .filter(|message| message["method"] == json!("initialize"))
        .count();
    assert_eq!(initializes, 2, "新子进程重新握手");

    let capture = harness.stop();
    assert!(capture
        .lines()
        .iter()
        .all(|line| serde_json::from_str::<Value>(line).is_ok()));
}

#[test]
fn plugin_stop_closes_child_stdin_stdout_is_protocol_only_and_large_result_uses_blob_path() {
    let _guard = protocol_lock();
    let env = TestEnv::new("stop", 120_000);
    let mut harness = Harness::start(&env, 120_000);

    harness.call(1, json!({"tool": "echo", "arguments": {"tag": "hi"}}));
    let reply1 = harness
        .wait_reply(1, Duration::from_secs(3))
        .expect("echo reply");
    assert!(text_of_reply(&reply1).contains("\"hi\""));

    // 大结果走宿主 blob 约定：线上结果带 $blobPath，不截断。
    let bytes = 1024 * 1024 + 100;
    harness.call(2, json!({"tool": "big", "arguments": {"bytes": bytes}}));
    let reply2 = harness
        .wait_reply(2, Duration::from_secs(5))
        .expect("big result reply");
    let blob_path = reply2["result"]["$blobPath"]
        .as_str()
        .unwrap_or_else(|| panic!("大结果必须以 $blobPath 交回：{reply2}"));
    assert_eq!(reply2["result"]["mimeType"], json!("application/json"));
    let content = std::fs::read_to_string(blob_path).expect("blob content");
    let parsed: Value = serde_json::from_str(&content).expect("blob is upstream JSON text");
    assert_eq!(parsed["blob"].as_str().expect("blob string").len(), bytes);

    let pids = env.start_pids();
    assert_eq!(pids.len(), 1, "全程一个常驻子进程");

    let stopped_at = Instant::now();
    let capture = harness.stop();
    assert!(
        stopped_at.elapsed() < Duration::from_secs(3),
        "停止时关 stdin 让子进程干净退出，不拖到 kill 超时"
    );
    assert!(
        env.wait_for(Duration::from_secs(2), |_| env.has_exit_event(pids[0])),
        "子进程看到 stdin 关闭后自行退出（无残留子进程）"
    );
    assert_eq!(env.start_pids().len(), 1, "停止不触发额外启动");

    let lines = capture.lines();
    assert!(!lines.is_empty());
    for line in &lines {
        let value: Value =
            serde_json::from_str(line).unwrap_or_else(|_| panic!("stdout 混入非协议内容：{line}"));
        assert_eq!(value["jsonrpc"], json!("2.0"), "stdout 只有协议帧：{line}");
    }
}
