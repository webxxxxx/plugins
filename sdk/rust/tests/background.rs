//! 后台任务 + 并行能力：真实管道、协议 1 运行时、假宿主（S2 前置 spike）。
//!
//! 覆盖：
//! - 长工作放后台线程：`start` 立即 accepted，同插件 `ping` 仍被应答；
//! - 后台任务用 `Peer` 调 `svcd.flow_run_signal`（宿主收到 `svcd.call`）；
//! - 任务完成后宿主收到 `background/task` 完成通知（UI 订阅者由宿主镜像）；
//! - `ParallelPlugin` 下，长能力阻塞时 `on_pause` 回调仍被应答。
//!
//! 进程级输出 sink 让本二进制里的测试串行执行。

use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use svcd_plugin::{
    serve_on_parallel, BackgroundRuntime, Context, ParallelPlugin, Peer, TaskCancel, ToolOutcome,
    BACKGROUND_TASKS_EVENT,
};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    match SERIAL.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

struct Gate {
    open: Mutex<bool>,
    ready: Condvar,
}

impl Gate {
    fn new(open: bool) -> Gate {
        Gate {
            open: Mutex::new(open),
            ready: Condvar::new(),
        }
    }

    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.ready.notify_all();
    }

    fn wait_plain(&self) {
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.ready.wait(open).unwrap();
        }
    }

    fn wait_cancel(&self, cancel: &TaskCancel) {
        let mut open = self.open.lock().unwrap();
        while !*open && !cancel.is_cancelled() {
            let (next, _) = self.ready.wait_timeout(open, Duration::from_millis(20)).unwrap();
            open = next;
        }
    }
}

struct Service {
    runtime: BackgroundRuntime,
    peer: Peer,
    task_gate: Arc<Gate>,
    slow_gate: Arc<Gate>,
}

impl ParallelPlugin for Service {
    const CAPABILITIES: &'static [&'static str] = &["start", "ping", "callback", "slow"];

    fn call(&self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "start" => {
                let peer = self.peer.clone();
                let gate = Arc::clone(&self.task_gate);
                let key = arguments.get("key").and_then(Value::as_str);
                match self.runtime.spawn("demo", key, move |context| {
                    // 后台线程经插件桥唤醒 flow（S1 已授权 webxui 的 flow 控制面）。
                    peer.call(
                        "svcd",
                        "flow_run_signal",
                        json!({
                            "flow": "webxui.workbench_flow",
                            "run": "run-1",
                            "wait_id": "wait-1",
                            "payload": {"from": "background"}
                        }),
                    )
                    .map_err(|error| format!("flow signal failed: {error}"))?;
                    gate.wait_cancel(&context.cancel);
                    if context.cancel.is_cancelled() {
                        return Err("cancelled".to_string());
                    }
                    Ok(json!({ "done": true, "kind": context.kind }))
                }) {
                    Ok(task) => ToolOutcome::text(
                        json!({ "accepted": true, "task_id": task.id, "state": task.state })
                            .to_string(),
                    ),
                    Err(error) => ToolOutcome::error(error),
                }
            }
            "ping" => ToolOutcome::text("pong"),
            "callback" => ToolOutcome::text("callback answered"),
            "slow" => {
                self.slow_gate.wait_plain();
                ToolOutcome::text("slow done")
            }
            other => ToolOutcome::error(format!("unknown capability {other}")),
        }
    }
}

struct Host {
    writer: Option<io::PipeWriter>,
    frames: Receiver<Value>,
    serve: Option<thread::JoinHandle<()>>,
    reader: Option<thread::JoinHandle<()>>,
    task_gate: Arc<Gate>,
    slow_gate: Arc<Gate>,
    plugin_dir: PathBuf,
}

impl Host {
    fn start() -> Host {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let plugin_dir = std::env::temp_dir().join(format!(
            "svcd-bg-host-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&plugin_dir).expect("plugin dir");
        // 运行时在 serve 线程里读 env；测试串行，不能和同二进制的其它用例竞争。
        std::env::set_var("SVCD_PLUGIN_TOKEN", "test-token");
        std::env::set_var("SVCD_PLUGIN_DIR", &plugin_dir);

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

        let task_gate = Arc::new(Gate::new(false));
        let slow_gate = Arc::new(Gate::new(false));
        let spawned_task_gate = Arc::clone(&task_gate);
        let spawned_slow_gate = Arc::clone(&slow_gate);
        let serve = thread::spawn(move || {
            let context = Context::from_env();
            let peer = context.peer();
            let runtime = BackgroundRuntime::with_limit(&context, 4);
            serve_on_parallel(
                plugin_read,
                from_plugin,
                context,
                Service {
                    runtime,
                    peer,
                    task_gate: spawned_task_gate,
                    slow_gate: spawned_slow_gate,
                },
            );
        });

        Host {
            writer: Some(to_plugin),
            frames,
            serve: Some(serve),
            reader: Some(reader),
            task_gate,
            slow_gate,
            plugin_dir,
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

    /// 回答后台线程发出的 `svcd.call`；其它帧原样返回给调用方。
    fn answer_bridge(&mut self, frame: Value, flow_calls: &mut Vec<Value>) -> Option<Value> {
        if frame["method"] == "svcd.call" {
            let call_id = frame["id"].clone();
            flow_calls.push(frame);
            self.send(json!({
                "jsonrpc": "2.0",
                "id": call_id,
                "result": { "ok": true }
            }));
            None
        } else {
            Some(frame)
        }
    }

    fn reply_to(&mut self, id: u64, flow_calls: &mut Vec<Value>) -> Value {
        loop {
            let frame = self.recv();
            if let Some(frame) = self.answer_bridge(frame, flow_calls) {
                if frame.get("id") == Some(&json!(id)) {
                    return frame;
                }
            }
        }
    }

    fn data_dir(&self) -> PathBuf {
        self.plugin_dir.join("data")
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        drop(self.writer.take());
        if let Some(handle) = self.serve.take() {
            let _ = handle.join();
        }
        let _ = self.reader.take();
        let _ = std::fs::remove_dir_all(&self.plugin_dir);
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
fn a_background_task_keeps_serving_signals_flow_and_emits_completion() {
    let _guard = serial();
    let mut host = Host::start();
    let mut flow_calls = Vec::new();

    // start 在任务仍被 gate 挡住时就该返回 accepted；任务在后台线程执行。
    let started = Instant::now();
    host.send(tools_call(1, "start", json!({"key": "k1"})));
    let reply = host.reply_to(1, &mut flow_calls);
    assert!(reply["result"]["isError"] == json!(false), "{reply}");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "start must return before the background task completes"
    );
    let accepted: Value = serde_json::from_str(&content_text(&reply)).expect("accepted JSON");
    assert_eq!(accepted["accepted"], json!(true));
    let task_id = accepted["task_id"].as_str().expect("task id").to_string();
    assert_eq!(accepted["state"], "running");

    // 后台任务阻塞时，同插件别的能力仍被应答。
    host.send(tools_call(2, "ping", json!({})));
    let ping = host.reply_to(2, &mut flow_calls);
    assert_eq!(content_text(&ping), "pong");

    // 放行后台任务：它先经桥调 flow_run_signal，再完成并发出完成通知。
    host.task_gate.open();
    let mut completion = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && completion.is_none() {
        let frame = host.recv();
        if let Some(frame) = host.answer_bridge(frame, &mut flow_calls) {
            if frame["method"] == BACKGROUND_TASKS_EVENT
                && frame["params"]["id"] == json!(task_id)
            {
                completion = Some(frame);
            }
        }
    }
    let completion = completion.expect("background completion notification");
    assert_eq!(completion["params"]["state"], "completed", "{completion}");
    assert_eq!(completion["params"]["result"]["done"], json!(true));

    // 后台任务确实调用了宿主 flow 控制面（帧由假宿主应答）。
    assert!(
        flow_calls.iter().any(|call| {
            call["params"]["service"] == "svcd"
                && call["params"]["capability"] == "flow_run_signal"
                && call["params"]["arguments"]["wait_id"] == "wait-1"
        }),
        "expected a flow_run_signal call, got {flow_calls:?}"
    );

    // 任务记录持久化到插件 data（重启后可按 interrupted/completed 恢复）。
    let file = host.data_dir().join("background-tasks.json");
    let persisted: Value =
        serde_json::from_slice(&std::fs::read(&file).expect("task file")).expect("task JSON");
    let rows = persisted.as_array().expect("task array");
    assert!(rows.iter().any(|row| {
        row["id"] == json!(task_id) && row["state"] == "completed" && row["result"]["done"] == true
    }));
}

#[test]
fn a_long_call_does_not_block_the_on_pause_callback() {
    let _guard = serial();
    let mut host = Host::start();
    let mut flow_calls = Vec::new();

    // slow 能力挂在慢 gate 上，占住一个 worker。
    host.send(tools_call(1, "slow", json!({})));
    // on_pause 回调必须能在慢调用未结束时被答。
    host.send(tools_call(2, "callback", json!({})));
    let mut callback = None;
    let mut slow_done = false;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && callback.is_none() {
        let frame = host.recv();
        if let Some(frame) = host.answer_bridge(frame, &mut flow_calls) {
            if frame.get("id") == Some(&json!(1)) {
                slow_done = true;
            }
            if frame.get("id") == Some(&json!(2)) {
                callback = Some(frame);
            }
        }
    }
    let callback = callback.expect("callback answered while slow is blocked");
    assert!(
        !slow_done,
        "the callback should be answered before the long call finishes"
    );
    assert_eq!(content_text(&callback), "callback answered");

    host.slow_gate.open();
    let slow = host.reply_to(1, &mut flow_calls);
    assert_eq!(content_text(&slow), "slow done");
}
