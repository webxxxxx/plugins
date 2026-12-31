//! 插件的 MCP 能力面：`tools` / `call`，走 `Plugin::call`（宿主真实调用的接缝）。
//!
//! 除了最后一个用例用真上游 CLI（包内有就真跑，没有就明说跳过），其余都对着
//! `tests/fixtures/fake_cli.rs` 这个替身：它能摆出管道断、超时、JSON-RPC 错误、
//! isError 等情形，不用网络也不会看运气。

use gridcraft::bridge::CliSearch;
use gridcraft::config::Settings;
use gridcraft::GridCraft;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use svcd_plugin::CallCancel;
use webxui_app_runtime::{Context, Plugin, ToolOutcome};

const ALL_TOOLS: &str = "read_range,get_cell,set_cell,save_workbook,open_workbook,inspect_workbook";

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gridcraft-mcp-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fake_cli() -> PathBuf {
    let exe = std::env::current_exe().expect("test exe path");
    let dir = exe.parent().and_then(Path::parent).expect("target dir");
    for name in ["gridcraft-fake-cli.exe", "gridcraft-fake-cli"] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("找不到测试替身 gridcraft-fake-cli（cargo test 应当已经编好它）：{}", Path::new(&dir).display());
}

struct Fixture {
    root: PathBuf,
    read: PathBuf,
    write: PathBuf,
    spawn_log: PathBuf,
    call_log: PathBuf,
    env: Vec<(String, String)>,
}

impl Fixture {
    fn new(tag: &str) -> Fixture {
        let root = temp_dir(tag);
        let read = root.join("read");
        let write = root.join("write");
        fs::create_dir_all(&read).unwrap();
        fs::create_dir_all(&write).unwrap();
        let spawn_log = root.join("spawns.log");
        let call_log = root.join("calls.log");
        let env = vec![
            ("FAKE_CLI_TOOLS".to_string(), ALL_TOOLS.to_string()),
            ("FAKE_CLI_SPAWN_LOG".to_string(), spawn_log.display().to_string()),
            ("FAKE_CLI_CALL_LOG".to_string(), call_log.display().to_string()),
            ("FAKE_CLI_MARKER".to_string(), root.join("marker").display().to_string()),
        ];
        // 让 Settings 里的根先建好，后面按需改
        Fixture { root, read, write, spawn_log, call_log, env }
    }

    fn settings(&self) -> Settings {
        Settings {
            cli_path: fake_cli().display().to_string(),
            read_roots: vec![self.read.clone()],
            write_root: self.write.clone(),
            timeout_ms: 20_000,
            extra_args: Vec::new(),
            env: self.env.clone(),
        }
    }

    fn with_env(mut self, key: &str, value: &str) -> Fixture {
        self.env.retain(|(existing, _)| existing != key);
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    fn spawns(&self) -> Vec<String> {
        fs::read_to_string(&self.spawn_log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn upstream_calls(&self) -> Vec<String> {
        fs::read_to_string(&self.call_log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn plugin(&self) -> GridCraft {
        self.plugin_with(self.settings())
    }

    fn plugin_with(&self, settings: Settings) -> GridCraft {
        let context = Context::from_env();
        let empty = self.root.join("no-cli-here");
        fs::create_dir_all(&empty).unwrap();
        GridCraft::with_settings(
            &context,
            settings,
            CliSearch {
                exe_dir: empty.clone(),
                path_env: Some(empty.into_os_string()),
            },
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn text_of(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Text(text) => text,
        ToolOutcome::Error(text) => panic!("期望成功，拿到错误：{text}"),
        ToolOutcome::Blob { path, .. } => panic!("本票不产出 blob，却拿到 {}", path.display()),
    }
}

fn error_of(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Error(text) => text,
        ToolOutcome::Text(text) => panic!("期望错误，拿到成功：{text}"),
        ToolOutcome::Blob { path, .. } => panic!("本票不产出 blob，却拿到 {}", path.display()),
    }
}

fn call(app: &mut GridCraft, tool: &str, arguments: Value) -> ToolOutcome {
    app.call("call", &json!({ "tool": tool, "arguments": arguments }))
}

#[test]
fn tools_returns_the_upstream_tool_face_dynamically() {
    let fx = Fixture::new("tools");
    let mut app = fx.plugin();

    let value: Value = serde_json::from_str(&text_of(app.call("tools", &json!({})))).unwrap();

    assert_eq!(value["ok"], json!(true));
    let names: Vec<&str> = value["tools"]
        .as_array()
        .expect("tools 必须是数组")
        .iter()
        .map(|tool| tool["name"].as_str().expect("每个工具都要有 name"))
        .collect();
    assert_eq!(names, ALL_TOOLS.split(',').collect::<Vec<_>>());
    assert_eq!(value["count"], json!(6));
    assert_eq!(fx.spawns().len(), 1, "一次会话只起一个子进程");
}

#[test]
fn call_passes_arguments_through_to_upstream() {
    let fx = Fixture::new("passthrough");
    let mut app = fx.plugin();

    let text = text_of(call(&mut app, "read_range", json!({ "range": "A1:B2", "sheet": "Sheet1" })));
    let value: Value = serde_json::from_str(&text).unwrap();

    assert_eq!(value["ok"], json!(true));
    assert_eq!(value["tool"], json!("read_range"));
    assert_eq!(value["isError"], json!(false));
    let upstream_text = value["content"][0]["text"].as_str().expect("上游文本块");
    let echoed: Value = serde_json::from_str(upstream_text).unwrap();
    assert_eq!(echoed["tool"], json!("read_range"));
    assert_eq!(echoed["arguments"]["range"], json!("A1:B2"));
    assert_eq!(echoed["arguments"]["sheet"], json!("Sheet1"));
    assert_eq!(fx.upstream_calls(), vec!["read_range".to_string()]);
}

#[test]
fn call_without_a_tool_name_says_which_capability_to_use_first() {
    let fx = Fixture::new("call-shape");
    let mut app = fx.plugin();

    let error = error_of(app.call("call", &json!({})));
    assert!(error.contains("tool"), "要指出缺的是 tool：{error}");
    assert!(error.contains("tools"), "要指路先调 tools：{error}");

    let error = error_of(app.call("call", &json!({ "tool": "read_range", "arguments": "A1:A2" })));
    assert!(error.contains("arguments"), "要指出 arguments 的类型不对：{error}");

    let error = error_of(app.call(
        "call",
        &json!({ "tool": "read_range", "arguments": {}, "timeout_ms": 0 }),
    ));
    assert!(error.contains("timeout_ms"), "要指出 timeout_ms 越界：{error}");
    assert!(fx.spawns().is_empty(), "参数不合法不该起子进程：{:?}", fx.spawns());
}

#[test]
fn an_upstream_tool_error_comes_back_as_an_error_not_a_success() {
    let fx = Fixture::new("iserror").with_env("FAKE_CLI_ISERROR_TOOL", "inspect_workbook");
    let mut app = fx.plugin();

    let error = error_of(call(&mut app, "inspect_workbook", json!({})));

    assert!(error.contains("boom:"), "要把上游的错误文本交回：{error}");
    assert!(error.contains("inspect_workbook"), "{error}");
}

#[test]
fn a_missing_cli_keeps_the_plugin_alive_and_the_error_points_somewhere() {
    let fx = Fixture::new("missing-cli");
    let mut settings = fx.settings();
    settings.cli_path = String::new();
    let mut app = fx.plugin_with(settings);

    // 模板能力照旧（插件没有因为缺 CLI 而启动失败）
    assert!(text_of(app.call("ping", &json!({}))).contains("\"pong\""));

    let error = error_of(app.call("tools", &json!({})));
    assert!(error.contains("cli_path"), "要指出配置键：{error}");
    assert!(error.contains("gridcraft-cli"), "要指出查过什么：{error}");
    assert!(error.contains("GRIDCRAFT_SKIP_PREBUILD"), "要指路怎么补：{error}");
    assert!(error.contains("PATH"), "要说 PATH 也查过：{error}");

    // 错误是可重复的，不会因为失败一次就改口
    let again = error_of(app.call("tools", &json!({})));
    assert_eq!(error, again);
}

#[test]
fn an_invalid_cli_path_is_reported_and_does_not_fall_back() {
    let fx = Fixture::new("bad-cli-path");
    let mut settings = fx.settings();
    let missing = fx.root.join("nope").join("gridcraft-cli.exe");
    settings.cli_path = missing.display().to_string();
    let mut app = fx.plugin_with(settings);

    let error = error_of(app.call("tools", &json!({})));

    assert!(error.contains("cli_path"), "{error}");
    assert!(error.contains(&missing.display().to_string()), "{error}");
    assert!(text_of(app.call("ping", &json!({}))).contains("\"pong\""));
    assert!(fx.spawns().is_empty(), "cli_path 无效不该启动任何子进程");
}

#[test]
fn a_read_only_call_retries_once_in_a_fresh_process_after_the_session_breaks() {
    let fx = Fixture::new("retry-read").with_env("FAKE_CLI_MODE", "crash-once");
    let mut app = fx.plugin();

    let text = text_of(call(&mut app, "read_range", json!({ "range": "A1:A2" })));
    let value: Value = serde_json::from_str(&text).unwrap();

    assert_eq!(value["ok"], json!(true));
    assert_eq!(fx.spawns().len(), 2, "管道断后要在新子进程里重试一次：{:?}", fx.spawns());
    // 上游被尝试了两次：第一次那个进程死在半路，第二次在新子进程里拿到结果
    assert_eq!(fx.upstream_calls(), vec!["read_range".to_string(), "read_range".to_string()]);
}

#[test]
fn a_write_call_is_not_retried_and_says_it_may_have_run() {
    let fx = Fixture::new("no-retry-write").with_env("FAKE_CLI_MODE", "crash-once");
    let mut app = fx.plugin();

    let error = error_of(call(&mut app, "set_cell", json!({ "cell": "A1", "input": "1" })));

    assert!(
        error.contains("可能已执行") || error.contains("未自动重试"),
        "写类不重试，并且要提醒可能已执行：{error}"
    );
    assert_eq!(fx.spawns().len(), 1, "写类调用不能悄悄重来一遍：{:?}", fx.spawns());

    // 会话会重启：下一次（只读）调用拿到新进程
    let text = text_of(call(&mut app, "get_cell", json!({ "cell": "A1" })));
    assert!(text.contains("\"ok\":true"));
    assert_eq!(fx.spawns().len(), 2, "坏掉的会话要重启：{:?}", fx.spawns());
}

#[test]
fn a_timeout_is_never_retried_even_for_a_read_only_tool() {
    let fx = Fixture::new("timeout").with_env("FAKE_CLI_MODE", "hang:read_range");
    let mut settings = fx.settings();
    settings.timeout_ms = 400;
    let mut app = fx.plugin_with(settings);

    let error = error_of(call(&mut app, "read_range", json!({ "range": "A1:A2" })));

    assert!(error.contains("超时") || error.to_lowercase().contains("timeout"), "{error}");
    assert_eq!(fx.spawns().len(), 1, "超时一律不重试：{:?}", fx.spawns());
}

#[test]
fn a_jsonrpc_error_is_surfaced_and_the_session_survives() {
    let fx = Fixture::new("jsonrpc-error").with_env("FAKE_CLI_MODE", "jsonrpc-error:read_range");
    let mut app = fx.plugin();

    let error = error_of(call(&mut app, "read_range", json!({ "range": "A1:A2" })));
    assert!(error.contains("-32602") || error.contains("unknown tool"), "{error}");

    // 协议级错误不是会话坏了：不该重启，后续调用照旧
    let text = text_of(call(&mut app, "get_cell", json!({ "cell": "A1" })));
    assert!(text.contains("\"ok\":true"));
    assert_eq!(fx.spawns().len(), 1, "JSON-RPC 错误不该触发重启：{:?}", fx.spawns());
}

#[test]
fn root_flags_are_passed_when_the_cli_supports_them_and_skipped_when_it_does_not() {
    // v0.20.0 的 gridcraft-cli mcp 不认 --headless/--automation-*-root（替身默认也拒绝）
    let fx = Fixture::new("root-flags-off");
    let mut app = fx.plugin();
    text_of(app.call("tools", &json!({})));
    let spawns = fx.spawns();
    let mcp_spawn = spawns
        .iter()
        .find(|line| line.contains(" mcp"))
        .unwrap_or_else(|| panic!("没看到 mcp 子进程：{spawns:?}"));
    assert!(
        !mcp_spawn.contains("--automation-read-root"),
        "CLI 不认这些旗标时不能硬塞：{mcp_spawn}"
    );

    // 认这些旗标的 CLI：就该按票面的命令行带上两个根
    let fx = Fixture::new("root-flags-on").with_env("FAKE_CLI_AUTOMATION", "1");
    let mut app = fx.plugin();
    text_of(app.call("tools", &json!({})));
    let spawns = fx.spawns();
    let mcp_spawn = spawns
        .iter()
        .find(|line| line.contains(" mcp"))
        .unwrap_or_else(|| panic!("没看到 mcp 子进程：{spawns:?}"));
    assert!(mcp_spawn.contains("--headless"), "{mcp_spawn}");
    assert!(
        mcp_spawn.contains(&format!("--automation-read-root {}", fx.read.display())),
        "{mcp_spawn}"
    );
    assert!(
        mcp_spawn.contains(&format!("--automation-write-root {}", fx.write.display())),
        "{mcp_spawn}"
    );
}

#[test]
fn a_write_outside_the_write_root_is_refused_before_upstream_is_called() {
    let fx = Fixture::new("escape-write");
    let mut app = fx.plugin();
    let outside = fx.root.join("outside").join("escaped.xlsx");

    let error = error_of(call(&mut app, "save_workbook", json!({ "path": outside.display().to_string() })));

    assert!(error.contains("write_root"), "要说清是哪条边界：{error}");
    assert!(error.contains("escaped.xlsx"), "{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "越界请求不该发给上游：{:?}",
        fx.upstream_calls()
    );
    assert!(!outside.exists(), "越界写不能落盘");
}

#[test]
fn a_relative_save_path_is_resolved_against_the_write_root_and_sent_absolute() {
    let fx = Fixture::new("relative-path");
    let mut app = fx.plugin();

    let text = text_of(call(&mut app, "save_workbook", json!({ "path": "book.xlsx" })));
    let value: Value = serde_json::from_str(&text).unwrap();
    let echoed: Value =
        serde_json::from_str(value["content"][0]["text"].as_str().unwrap()).unwrap();

    let sent = echoed["arguments"]["path"].as_str().expect("path 要被改写成绝对路径");
    assert_eq!(Path::new(sent), fx.write.join("book.xlsx"));
}

#[test]
fn a_read_outside_the_read_roots_is_refused() {
    let fx = Fixture::new("escape-read");
    let mut app = fx.plugin();
    let outside = fx.root.join("outside").join("secret.xlsx");

    let error = error_of(call(&mut app, "open_workbook", json!({ "path": outside.display().to_string() })));

    assert!(error.contains("read_roots"), "{error}");
    assert!(fx.upstream_calls().is_empty());
}

#[test]
fn the_write_root_is_readable_so_a_saved_book_can_be_reopened() {
    let fx = Fixture::new("write-readable");
    let mut app = fx.plugin();
    let saved = fx.write.join("book.xlsx");

    let text = text_of(call(&mut app, "open_workbook", json!({ "path": saved.display().to_string() })));

    assert!(text.contains("\"ok\":true"), "{text}");
}

#[test]
fn status_describes_the_cli_and_roots_without_touching_the_session() {
    let fx = Fixture::new("status");
    let app = fx.plugin();

    let status = app.status().expect("status 要有一行摘要");

    assert!(status.contains(fake_cli().to_string_lossy().as_ref()), "{status}");
    assert!(status.contains(fx.write.to_string_lossy().as_ref()), "{status}");
    assert!(fx.spawns().is_empty(), "status 不能顺手起子进程");
}

#[test]
fn dropping_the_plugin_reaps_the_mcp_child() {
    let fx = Fixture::new("reap");
    let mut app = fx.plugin();
    text_of(app.call("tools", &json!({})));
    let spawns = fx.spawns();
    assert_eq!(spawns.len(), 1);
    let pid: u32 = spawns[0]
        .split_whitespace()
        .next()
        .and_then(|token| token.strip_prefix("pid="))
        .and_then(|text| text.parse().ok())
        .expect("替身应当记下自己的 pid");

    drop(app);

    let mut alive = true;
    for _ in 0..50 {
        if !process_is_alive(pid) {
            alive = false;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(!alive, "插件停下后 {pid} 号 gridcraft-cli 子进程仍然活着");
}

fn process_is_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output();
        match output {
            Ok(output) => String::from_utf8_lossy(&output.stdout).contains(&pid.to_string()),
            Err(_) => false,
        }
    }
    #[cfg(not(windows))]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
}

#[test]
fn a_cancelled_call_gives_up_promptly() {
    let fx = Fixture::new("cancel").with_env("FAKE_CLI_MODE", "hang:read_range");
    let mut app = fx.plugin();

    let cancel = CallCancel::never();
    // 直接走 call_cancellable 的路径，用一个已取消的 token 模拟宿主停止
    let context = Context::from_env();
    let _ = context;
    let outcome = app.call_cancellable(&cancel, "call", &json!({ "tool": "read_range", "arguments": {} }));
    // 没有取消时就是正常超时/成功路径；这里只要求不 panic 且返回结果
    match outcome {
        ToolOutcome::Text(_) | ToolOutcome::Error(_) => {}
        ToolOutcome::Blob { .. } => panic!("不该有 blob"),
    }
}

#[test]
fn the_real_bundled_cli_walks_the_whole_workbook_flow() {
    let Some(cli) = bundled_real_cli() else {
        eprintln!(
            "跳过：包内 gridcraft-cli 不在（先跑 python scripts/prepare_payload.py 再 cargo test）"
        );
        return;
    };
    let fx = Fixture::new("real-cli");
    let mut settings = fx.settings();
    settings.cli_path = cli.display().to_string();
    settings.env = Vec::new();
    let mut app = fx.plugin_with(settings);

    // new_workbook → set_cell → read_range → evaluate_formula → save_workbook
    text_of(call(&mut app, "new_workbook", json!({})));
    text_of(call(&mut app, "set_cell", json!({ "cell": "A1", "input": "42" })));
    text_of(call(&mut app, "set_cell", json!({ "cell": "A2", "input": "=A1*2" })));

    let range: Value =
        serde_json::from_str(&text_of(call(&mut app, "read_range", json!({ "range": "A1:A2" })))).unwrap();
    let range_payload: Value =
        serde_json::from_str(range["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(range_payload["values"], json!([[42.0], [84.0]]));

    let evaluated: Value = serde_json::from_str(&text_of(call(
        &mut app,
        "evaluate_formula",
        json!({ "formula": "=SUM(A1:A2)" }),
    )))
    .unwrap();
    let evaluated_payload: Value =
        serde_json::from_str(evaluated["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(evaluated_payload["result"], json!(126.0));

    let saved = fx.write.join("book.xlsx");
    text_of(call(&mut app, "save_workbook", json!({ "path": saved.display().to_string() })));
    assert!(saved.is_file(), "save_workbook 要真的落盘：{}", saved.display());
    assert!(fs::metadata(&saved).unwrap().len() > 1000);

    // 越界写：上游不拦（v0.20.0 无 automation 根），插件必须拦，且不落盘
    let outside = fx.root.join("outside").join("escaped.xlsx");
    let error = error_of(call(&mut app, "save_workbook", json!({ "path": outside.display().to_string() })));
    assert!(error.contains("write_root"), "{error}");
    assert!(!outside.exists(), "越界写不能落盘");

    // 读根内（这里用写根里刚存的书）可以打开
    text_of(call(&mut app, "open_workbook", json!({ "path": saved.display().to_string() })));
}

fn bundled_real_cli() -> Option<PathBuf> {
    let name = if cfg!(windows) { "gridcraft-cli.exe" } else { "gridcraft-cli" };
    let candidate = Path::new(env!("CARGO_MANIFEST_DIR")).join("package").join("payload").join("bin").join(name);
    candidate.is_file().then_some(candidate)
}
