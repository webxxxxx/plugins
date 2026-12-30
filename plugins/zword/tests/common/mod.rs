#![allow(dead_code)]

//! 测试夹具：临时目录 + 指向 stub 引擎的桥接配置 + 读取 stub 日志 +
//! 装机形态（`Installed`/`PluginProcess`：07 票的 stub 引擎端到端验收
//! `tests/acceptance.rs` 与 08 票的真机端到端验收 `tests/real_engine.rs` 共用同一套
//! 宿主协议客户端，两边只在「怎么观察随包引擎子进程」上不同）。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::{CallCancel, ParallelPlugin, ToolOutcome};
use zword::config::{ENGINE_FILE, PREBUILD_RECORD};
use zword::{ZwordApp, ZwordConfig};

pub const STUB_ENGINE: &str = env!("CARGO_BIN_EXE_zword-stub-engine");

/// stub 引擎 `tools/list` 给出的目录条目数（`src/bin/stub_engine.rs` 的 `catalog`）。
pub const STUB_TOOL_COUNT: usize = 10;

/// stub 引擎可执行文件路径。
pub fn stub_engine_path() -> PathBuf {
    PathBuf::from(STUB_ENGINE)
}

/// 调一次能力（不带取消）。
pub fn call_named(app: &ZwordApp, name: &str, arguments: Value) -> ToolOutcome {
    ParallelPlugin::call_cancellable(app, &CallCancel::never(), name, &arguments)
}

/// 调一次 `zword_call`（不带取消）。
pub fn zword_call(app: &ZwordApp, arguments: Value) -> ToolOutcome {
    call_named(app, "zword_call", arguments)
}

pub fn text_of(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(error) => panic!("expected text, got capability error: {error}"),
        ToolOutcome::Blob { path, .. } => panic!("expected text, got blob: {}", path.display()),
    }
}

pub fn error_of(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Error(error) => error,
        ToolOutcome::Text(text) => panic!("expected capability error, got text: {text}"),
        ToolOutcome::Blob { path, .. } => {
            panic!("expected capability error, got blob: {}", path.display())
        }
    }
}

/// 启动参数里 `--flag <值>` 的那个值。
pub fn value_after(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
}

/// 启动参数里的全部 `--import-root <根>`。
pub fn import_roots(args: &[String]) -> Vec<String> {
    args.windows(2)
        .filter(|pair| pair[0] == "--import-root")
        .map(|pair| pair[1].clone())
        .collect()
}

/// 随包 manifest 的 JSON 文档。
pub fn manifest_document() -> Value {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/package/manifest.json");
    serde_json::from_str(&std::fs::read_to_string(manifest).expect("manifest")).expect("json")
}

/// manifest 里声明的一项能力（没声明就直接失败）。
pub fn manifest_capability(name: &str) -> Value {
    manifest_document()["capabilities"]
        .as_array()
        .expect("capabilities array")
        .iter()
        .find(|capability| capability["name"] == json!(name))
        .unwrap_or_else(|| panic!("manifest 里缺少能力 {name}"))
        .clone()
}

/// manifest 声明的能力名必须与 Rust 里的 `CAPABILITIES` 一一对应
/// （无"声明了没实现"、无"实现了没声明"）。
pub fn assert_capabilities_match_manifest() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/package/manifest.json");
    let mut declared = svcd_plugin::declared_capabilities(manifest).expect("capabilities");
    let mut implemented: Vec<String> = <ZwordApp as ParallelPlugin>::CAPABILITIES
        .iter()
        .map(|name| name.to_string())
        .collect();
    declared.sort();
    implemented.sort();
    assert_eq!(declared, implemented, "manifest 能力名与 Rust 实现一一对应");
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// 解析能力返回的 JSON 文本。
pub fn parse_json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("not JSON ({error}): {text}"))
}

pub struct TestEnv {
    pub root: PathBuf,
    pub store: PathBuf,
    pub temp: PathBuf,
    pub config: ZwordConfig,
}

impl TestEnv {
    pub fn new(tag: &str, timeout_ms: u64) -> Self {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let root =
            std::env::temp_dir().join(format!("zword-test-{}-{tag}-{unique}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("test root");
        let store = root.join("data").join("zs");
        let temp = root.join("tmp");
        let config = ZwordConfig {
            engine: PathBuf::from(STUB_ENGINE),
            store_dir: store.clone(),
            temp_dir: Some(temp.clone()),
            budget_ms: 5000,
            timeout_ms,
            allow_roots: Vec::new(),
            strict_path_trust: false,
        };
        TestEnv {
            root,
            store,
            temp,
            config,
        }
    }

    pub fn log_path(&self) -> PathBuf {
        // stub 把日志写在 store 的父目录（见 src/bin/stub_engine.rs）：`store_clear
        // force` 删掉整个 store 之后日志仍在，测试仍能观察子进程的启动/退出。
        self.root.join("data").join(".stub-log.jsonl")
    }

    pub fn log_entries(&self) -> Vec<Value> {
        let Ok(text) = std::fs::read_to_string(self.log_path()) else {
            return Vec::new();
        };
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect()
    }

    /// stub 收到的 JSON-RPC 消息（按到达顺序）。
    pub fn messages(&self) -> Vec<Value> {
        self.log_entries()
            .into_iter()
            .filter(|entry| entry["event"] == "message")
            .filter_map(|entry| entry.get("message").cloned())
            .collect()
    }

    pub fn start_pids(&self) -> Vec<u64> {
        self.log_entries()
            .into_iter()
            .filter(|entry| entry["event"] == "start")
            .filter_map(|entry| entry["pid"].as_u64())
            .collect()
    }

    /// 第一次启动子进程时收到的 argv。
    pub fn start_argv(&self) -> Vec<String> {
        self.log_entries()
            .iter()
            .find(|entry| entry["event"] == "start")
            .and_then(|entry| entry["argv"].as_array().cloned())
            .map(|argv| {
                argv.iter()
                    .map(|value| value.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn has_exit_event(&self, pid: u64) -> bool {
        self.log_entries()
            .iter()
            .any(|entry| entry["event"] == "exit" && entry["pid"].as_u64() == Some(pid))
    }

    pub fn wait_for<F>(&self, timeout: Duration, mut check: F) -> bool
    where
        F: FnMut(&[Value]) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            let entries = self.log_entries();
            if check(&entries) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// 唯一的进程内后缀（临时目录名用；`Instant::now().elapsed()` 之类没有唯一性）。
pub fn unique_suffix() -> u64 {
    NEXT.fetch_add(1, Ordering::SeqCst)
}

/// 插件可执行文件在 payload/bin 下的名字（随平台带不带 `.exe`）。
pub fn host_bin_name() -> &'static str {
    if cfg!(windows) {
        "zword.exe"
    } else {
        "zword"
    }
}

/// 以宿主方式起子进程时共用的最小环境（`env_clear` 之后只留这几项）。
pub fn host_env(command: &mut Command) {
    command
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env(
            "SystemRoot",
            std::env::var("SystemRoot").unwrap_or_default(),
        );
}

/// 尝试杀掉一个进程（测试失败清理用，进程已不在不算错）。
pub fn try_kill(pid: u32) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// 杀掉一个进程并断言成功（测试主动杀引擎子进程时用）。
pub fn kill_process(pid: u32) {
    #[cfg(windows)]
    {
        let status = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("taskkill");
        assert!(status.success(), "taskkill 杀掉引擎子进程 {pid} 失败");
    }
    #[cfg(not(windows))]
    {
        let status = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .expect("kill");
        assert!(status.success(), "kill 杀掉引擎子进程 {pid} 失败");
    }
}

/// 能力返回的文本（`isError` 为假的那一支）。
pub fn reply_text(reply: &Value) -> String {
    assert_eq!(
        reply["result"]["isError"],
        json!(false),
        "expected text reply: {reply}"
    );
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("text block: {reply}"))
        .to_string()
}

/// 能力返回的错误文本（`isError` 为真的那一支）。
pub fn reply_error(reply: &Value) -> String {
    assert_eq!(
        reply["result"]["isError"],
        json!(true),
        "expected isError reply: {reply}"
    );
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("text block: {reply}"))
        .to_string()
}

/// 按宿主安装形态铺好的一个插件安装点：
/// `<root>/plugin/0.1.0/payload/bin/{zword,zword-mcp}` + `payload/prebuild.json`
/// + 插件根 `config`；`SVCD_PLUGIN_DIR` 指向 `<root>/plugin`。
pub struct Installed {
    /// 持有着临时根目录，drop 时清理（下划线：只为拥有与清理）。
    _env: TestEnv,
    plugin_dir: PathBuf,
    payload: PathBuf,
    data_dir: PathBuf,
    tmp_dir: PathBuf,
    host_bin: PathBuf,
}

impl Installed {
    /// `engine` 是随包引擎（07 票传 stub 替代物，08 票传真机 `zword-mcp`）。
    pub fn lay_down(tag: &str, engine: &Path, config_text: &str) -> Installed {
        // 只借用 TestEnv 的唯一临时根与 Drop 清理（这里不使用 env.config）。
        let env = TestEnv::new(tag, 120_000);
        let plugin_dir = env.root.join("plugin");
        let payload = plugin_dir.join("0.1.0").join("payload");
        let bin = payload.join("bin");
        std::fs::create_dir_all(&bin).expect("payload/bin");
        let host_bin = bin.join(host_bin_name());
        std::fs::copy(env!("CARGO_BIN_EXE_zword"), &host_bin).expect("copy host binary");
        std::fs::copy(engine, bin.join(ENGINE_FILE)).expect("copy engine");
        std::fs::write(
            payload.join(PREBUILD_RECORD),
            json!({"schema": 1, "engine": "zword", "version": "0.2.6", "platform": tag})
                .to_string(),
        )
        .expect("prebuild record");
        std::fs::create_dir_all(&plugin_dir).expect("plugin dir");
        std::fs::write(plugin_dir.join("config"), config_text).expect("plugin config");
        // runtime 的 data 目录 = SVCD_PLUGIN_DIR 下的 data/（见 sdk `Context::from_env`）。
        let data_dir = plugin_dir.join("data");
        let tmp_dir = env.root.join("tmp");
        Installed {
            _env: env,
            plugin_dir,
            payload,
            data_dir,
            tmp_dir,
            host_bin,
        }
    }

    pub fn plugin_dir(&self) -> &Path {
        &self.plugin_dir
    }

    pub fn payload_dir(&self) -> &Path {
        &self.payload
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// 插件自己的 `config`（候选配置可以改它，模拟用户在宿主里保存配置）。
    pub fn write_config(&self, text: &str) {
        std::fs::write(self.plugin_dir.join("config"), text).expect("plugin config");
    }

    /// 07 票的 stub 引擎把启动/退出/收到的消息写在这个文件里（真机没这个文件）。
    pub fn log_path(&self) -> PathBuf {
        self.data_dir.join(".stub-log.jsonl")
    }

    pub fn log_entries(&self) -> Vec<Value> {
        let Ok(text) = std::fs::read_to_string(self.log_path()) else {
            return Vec::new();
        };
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect()
    }

    pub fn start_pids(&self) -> Vec<u32> {
        self.log_entries()
            .into_iter()
            .filter(|entry| entry["event"] == "start")
            .filter_map(|entry| entry["pid"].as_u64().map(|pid| pid as u32))
            .collect()
    }

    pub fn start_argv(&self) -> Vec<String> {
        self.log_entries()
            .iter()
            .find(|entry| entry["event"] == "start")
            .and_then(|entry| entry["argv"].as_array().cloned())
            .map(|argv| {
                argv.iter()
                    .map(|value| value.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn has_exit_event(&self, pid: u32) -> bool {
        self.log_entries()
            .iter()
            .any(|entry| entry["event"] == "exit" && entry["pid"].as_u64() == Some(pid as u64))
    }

    pub fn wait_for<F>(&self, timeout: Duration, mut check: F) -> bool
    where
        F: FnMut() -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            if check() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// 以宿主方式起插件进程：只给 `SVCD_PLUGIN_DIR` / `SVCD_TEMP_DIR` 等宿主环境，
    /// 不导出 `SVCD_CONFIG`（正常运行时宿主不给，用安装目录下的 `config`）。
    pub fn start(&self) -> PluginProcess {
        let mut command = Command::new(&self.host_bin);
        host_env(&mut command);
        command
            .env("SVCD_PLUGIN_DIR", &self.plugin_dir)
            .env("SVCD_DATA_DIR", &self.data_dir)
            .env("SVCD_PLUGIN_ID", "zword")
            .env("SVCD_PLUGIN_VERSION", "0.1.0")
            .env("SVCD_TEMP_DIR", &self.tmp_dir)
            .env("TEMP", &self.tmp_dir)
            .env("TMP", &self.tmp_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().expect("spawn plugin");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let stderr = child.stderr.take().expect("stderr");

        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let stderr_buf = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let stderr_sink = std::sync::Arc::clone(&stderr_buf);
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let mut guard = stderr_sink.lock().unwrap_or_else(|e| e.into_inner());
                guard.push_str(&line);
                guard.push('\n');
            }
        });

        PluginProcess {
            child,
            stdin,
            lines,
            seen: Vec::new(),
            stderr: stderr_buf,
            log_path: self.log_path(),
        }
    }

    /// manifest `configCheck` 的宿主入口：`<bin> --check-config` + `SVCD_CONFIG`。
    pub fn check_config(&self, candidate: &Path) -> Output {
        let mut command = Command::new(&self.host_bin);
        host_env(&mut command);
        command
            .arg("--check-config")
            .env("SVCD_DATA_DIR", &self.data_dir)
            .env("SVCD_CONFIG", candidate)
            .env("TEMP", &self.tmp_dir)
            .env("TMP", &self.tmp_dir)
            .output()
            .expect("run --check-config")
    }
}

/// 一个用宿主协议帧（stdio JSON-RPC）说话的插件进程。
pub struct PluginProcess {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    seen: Vec<String>,
    stderr: std::sync::Arc<std::sync::Mutex<String>>,
    log_path: PathBuf,
}

impl PluginProcess {
    pub fn send(&mut self, frame: Value) {
        let text = frame.to_string();
        self.stdin
            .write_all(format!("{text}\n").as_bytes())
            .expect("write frame");
        self.stdin.flush().expect("flush frame");
    }

    /// 读到一个带指定 id 的应答；中途拿到的每一行都必须是合法 JSON 协议帧。
    pub fn reply(&mut self, id: u64, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let Ok(line) = self.lines.recv_timeout(remaining) else {
                panic!(
                    "等 reply {id} 超时；已看到的 stdout 行：{:?}；插件 stderr：{}",
                    self.seen.clone(),
                    self.stderr.lock().unwrap_or_else(|e| e.into_inner())
                );
            };
            self.seen.push(line.clone());
            let value: Value = serde_json::from_str(&line)
                .unwrap_or_else(|error| panic!("stdout 混入非协议内容（{error}）：{line}"));
            assert_eq!(
                value["jsonrpc"],
                json!("2.0"),
                "stdout 只有 JSON-RPC 协议帧：{line}"
            );
            if value["id"] == json!(id) {
                return value;
            }
        }
    }

    /// 调一次能力（真机走 `find_function`/`decompile` 这类可能要跑几秒，留足超时）。
    pub fn call(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        }));
        self.reply(id, CALL_TIMEOUT)
    }

    pub fn status_summary(&mut self, id: u64) -> String {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": "svcd.status"}));
        let reply = self.reply(id, Duration::from_secs(10));
        reply["result"]["summary"]
            .as_str()
            .unwrap_or_else(|| panic!("status reply: {reply}"))
            .to_string()
    }

    /// 插件停止：发 `svcd.shutdown`，等进程退出，收干 stdout 并确认每行都是协议帧。
    pub fn stop(mut self, timeout: Duration) -> Vec<String> {
        self.send(json!({"jsonrpc": "2.0", "id": 900, "method": "svcd.shutdown"}));
        let reply = self.reply(900, timeout);
        assert!(reply["error"].is_null(), "svcd.shutdown 不该报错：{reply}");
        let deadline = Instant::now() + timeout;
        let status = loop {
            match self.child.try_wait().expect("try_wait plugin") {
                Some(status) => break status,
                None if Instant::now() >= deadline => {
                    let _ = self.child.kill();
                    panic!(
                        "插件没有在 {timeout:?} 内退出；stderr：{}",
                        self.stderr.lock().unwrap_or_else(|e| e.into_inner())
                    );
                }
                None => thread::sleep(Duration::from_millis(20)),
            }
        };
        assert!(status.success(), "插件正常退出：{status:?}");
        while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(300)) {
            self.seen.push(line);
        }
        for line in &self.seen {
            serde_json::from_str::<Value>(line)
                .unwrap_or_else(|error| panic!("stop 后 stdout 出现非协议内容（{error}）：{line}"));
        }
        self.seen.clone()
    }

    pub fn stderr_text(&self) -> String {
        self.stderr
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// 一次能力调用的等待上限（真机分析慢调用也在内；插件的硬超时默认 120 s）。
const CALL_TIMEOUT: Duration = Duration::from_secs(120);

impl Drop for PluginProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // 测试提前失败时也别把 stub 引擎孙进程留在机器上：日志里没有 exit 记录的 pid 收掉。
        let Ok(text) = std::fs::read_to_string(&self.log_path) else {
            return;
        };
        let entries: Vec<Value> = text
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect();
        for entry in entries.iter().filter(|entry| entry["event"] == "start") {
            let Some(pid) = entry["pid"].as_u64() else {
                continue;
            };
            let exited = entries
                .iter()
                .any(|other| other["event"] == "exit" && other["pid"].as_u64() == Some(pid));
            if !exited {
                try_kill(pid as u32);
            }
        }
    }
}
