//! 能力层测试：宿主调用 `zword_call` → 桥接层拉起 stub 引擎 → 结果原样回传。

mod common;

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use svcd_plugin::{Context, ToolOutcome};
use zword::ZwordApp;

use common::{
    assert_capabilities_match_manifest, error_of, import_roots, manifest_capability, text_of,
    zword_call as call, TestEnv,
};

#[test]
fn manifest_declares_every_capability_with_zword_call_schema() {
    assert_capabilities_match_manifest();

    let entry = manifest_capability("zword_call");
    assert_eq!(entry["inputSchema"]["required"], json!(["tool"]));
    assert_eq!(
        entry["inputSchema"]["properties"]["tool"]["type"],
        json!("string")
    );
    assert_eq!(
        entry["inputSchema"]["properties"]["arguments"]["type"],
        json!("object")
    );
    assert_eq!(entry["inputSchema"]["additionalProperties"], json!(false));
}

#[test]
fn standard_runtime_capabilities_still_work() {
    let env = TestEnv::new("runtime", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());
    let pong = common::call_named(&app, "ping", json!({"message": "hello"}));
    let payload: Value = serde_json::from_str(&text_of(pong)).expect("ping json");
    assert_eq!(payload["ok"], json!(true));
    assert_eq!(payload["message"], json!("hello"));
    // runtime 能力不应拉起引擎。
    assert!(env.start_pids().is_empty());
}

#[test]
fn show_in_gui_refusal_uses_the_current_wording_not_the_retired_headerless_one() {
    let env = TestEnv::new("show-in-gui-wording", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let error = error_of(call(&app, json!({"tool": "show_in_gui", "arguments": {}})));
    assert!(
        !error.contains("headerless"),
        "规格复核修订第 2、4 条已弃用 headerless 措辞（标准 spk 工程 ui 段保持 web）：{error}"
    );
    assert!(
        error.contains("不新增页面或前端改动"),
        "改用规格里的措辞说明为什么不做桌面预览：{error}"
    );
    assert!(error.contains("zword-gui"), "点名被拒的能力：{error}");
    assert!(
        !env.log_path().exists(),
        "命中黑名单不得启动引擎或发起 tools/call"
    );
}

#[test]
fn blacklisted_tools_are_refused_without_spawning_the_engine() {
    let env = TestEnv::new("blacklist", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    for tool in [
        "patch_write",
        "debug_attach",
        "debug_memory_read",
        "show_in_gui",
        "set_session_focus",
    ] {
        let error = error_of(call(&app, json!({"tool": tool, "arguments": {}})));
        assert!(error.contains(tool), "说明里点名工具：{error}");
        assert!(
            error.contains("黑名单") && error.contains("没有向 zword 引擎发起任何调用"),
            "明确说明为什么不执行：{error}"
        );
    }
    assert!(
        !env.log_path().exists(),
        "命中黑名单不得启动引擎或发起 tools/call"
    );
    assert!(!env.store.exists(), "命中黑名单不得触碰 store");

    // 黑名单不影响其它工具：随后正常工具能拉起并成功。
    let ok = text_of(call(&app, json!({"tool": "echo", "arguments": {"a": 1}})));
    assert!(ok.contains("echo"), "{ok}");
    assert_eq!(env.start_pids().len(), 1);
    let forwarded: Vec<String> = env
        .messages()
        .iter()
        .filter(|message| message["method"] == json!("tools/call"))
        .filter_map(|message| message["params"]["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(forwarded, vec!["echo".to_string()]);
}

#[test]
fn invalid_arguments_and_missing_engine_return_clear_errors() {
    let env = TestEnv::new("invalid-args", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let missing = error_of(call(&app, json!({"arguments": {}})));
    assert!(missing.contains("tool"), "{missing}");
    let blank = error_of(call(&app, json!({"tool": "   "})));
    assert!(blank.contains("tool"), "{blank}");
    let not_object = error_of(call(&app, json!({"tool": "echo", "arguments": "nope"})));
    assert!(not_object.contains("JSON 对象"), "{not_object}");
    let unknown_key = error_of(call(
        &app,
        json!({"tool": "echo", "arguments": {}, "extra": 1}),
    ));
    assert!(unknown_key.contains("extra"), "{unknown_key}");
    // 黑名单优先于 arguments 类型校验：命中就必须给出"为什么不执行"。
    let blacklisted = error_of(call(
        &app,
        json!({"tool": "patch_write", "arguments": "nope"}),
    ));
    assert!(blacklisted.contains("黑名单"), "{blacklisted}");
    assert!(!env.log_path().exists(), "参数错误不得启动引擎");

    let mut missing_engine = env.config.clone();
    missing_engine.engine = env.root.join("no-such-dir").join("zword-mcp.exe");
    let app = ZwordApp::with_config(&context, missing_engine);
    let error = error_of(call(&app, json!({"tool": "echo"})));
    assert!(error.contains("找不到内置 zword 引擎"), "{error}");
    assert!(error.contains("no-such-dir"), "错误里给出期望路径：{error}");
    assert!(
        error.contains("重新构建或重装插件"),
        "缺引擎要附可操作提示：{error}"
    );
}

#[test]
fn upstream_tool_error_and_jsonrpc_error_become_capability_errors_preserving_raw_text() {
    let env = TestEnv::new("errors", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let raw =
        "{\"status\":\"error\",\"message\":\"未知参数 foo，可接受：path/binary_id/budget_ms\"}";
    let tool_error = error_of(call(
        &app,
        json!({"tool": "fail", "arguments": {"text": raw}}),
    ));
    assert!(tool_error.contains(raw), "保留上游原始文本：{tool_error}");
    assert!(tool_error.contains("fail"), "{tool_error}");
    assert!(tool_error.contains("isError"), "{tool_error}");

    let rpc_error = error_of(call(
        &app,
        json!({"tool": "error", "arguments": {"message": "bad arguments: foo"}}),
    ));
    assert!(rpc_error.contains("bad arguments: foo"), "{rpc_error}");
    assert!(rpc_error.contains("-32602"), "{rpc_error}");

    let unknown = error_of(call(&app, json!({"tool": "no_such_tool"})));
    assert!(unknown.contains("unknown tool: no_such_tool"), "{unknown}");
    assert!(unknown.contains("-32601"), "{unknown}");

    // 错误之后同一常驻子进程仍可用（不重启、不重新握手）。
    let ok = text_of(call(&app, json!({"tool": "echo"})));
    let payload: Value = serde_json::from_str(&ok).expect("echo json");
    assert_eq!(
        payload["arguments"],
        json!({}),
        "缺省 arguments 转发为空对象"
    );
    assert_eq!(env.start_pids().len(), 1, "错误不导致重启");
    let initializes = env
        .messages()
        .iter()
        .filter(|message| message["method"] == json!("initialize"))
        .count();
    assert_eq!(initializes, 1);
}

#[test]
fn engine_crash_returns_error_with_stderr_and_next_call_restarts() {
    let env = TestEnv::new("crash", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let began = Instant::now();
    let error = error_of(call(&app, json!({"tool": "crash"})));
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "崩溃要尽快报错而不是等到硬超时"
    );
    assert!(
        error.contains("simulated crash"),
        "收集 stderr 作为错误上下文：{error}"
    );
    assert!(error.contains("exit code 3"), "带上退出状态：{error}");

    // 下一次调用自动重启成功。
    let ok = text_of(call(
        &app,
        json!({"tool": "echo", "arguments": {"after": "crash"}}),
    ));
    let payload: Value = serde_json::from_str(&ok).expect("echo json");
    assert_eq!(payload["arguments"], json!({"after": "crash"}));

    let pids = env.start_pids();
    assert_eq!(pids.len(), 2, "崩溃后重启恰好一次：{pids:?}");
    assert_ne!(pids[0], pids[1], "确实换了新子进程");
    let initializes = env
        .messages()
        .iter()
        .filter(|message| message["method"] == json!("initialize"))
        .count();
    assert_eq!(initializes, 2, "新子进程重新握手");
}

#[test]
fn stdout_noise_lines_are_skipped_and_repeated_mismatches_restart_on_next_call() {
    let env = TestEnv::new("noise", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    // 1~2 行噪声被跳过，应答照常返回（阈值以下不重启）。
    let noisy = text_of(call(&app, json!({"tool": "noise", "arguments": {"n": 1}})));
    let payload: Value = serde_json::from_str(&noisy).expect("noise json");
    assert_eq!(payload["tool"], json!("noise"));
    let noisy = text_of(call(&app, json!({"tool": "noise", "arguments": {"n": 2}})));
    assert!(noisy.contains("noise"), "{noisy}");
    assert_eq!(env.start_pids().len(), 1, "噪声未达阈值不重启");

    // 连续 3 行失配（错配 id 的应答）→ 本次调用报明确的协议错误并标记下次重启。
    let broken = error_of(call(
        &app,
        json!({"tool": "mismatch", "arguments": {"n": 3}}),
    ));
    assert!(broken.contains("失配"), "{broken}");
    assert!(broken.contains("重启"), "{broken}");

    // 下次调用自动重启并存活。
    let ok = text_of(call(
        &app,
        json!({"tool": "echo", "arguments": {"ok": true}}),
    ));
    assert!(ok.contains("echo"), "{ok}");
    let pids = env.start_pids();
    assert_eq!(pids.len(), 2, "失配后下次调用重启：{pids:?}");
    assert_ne!(pids[0], pids[1]);
}

#[test]
fn idle_stdout_noise_between_calls_does_not_poison_next_call() {
    let env = TestEnv::new("idle-noise", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let first = text_of(call(
        &app,
        json!({"tool": "noise_later", "arguments": {"n": 3, "delay_ms": 30}}),
    ));
    assert!(first.contains("noise_later"), "{first}");
    // 等引擎在两次调用之间往 stdout 打出 3 行噪声。
    std::thread::sleep(Duration::from_millis(200));

    let ok = text_of(call(
        &app,
        json!({"tool": "echo", "arguments": {"after": "noise"}}),
    ));
    let payload: Value = serde_json::from_str(&ok).expect("echo json");
    assert_eq!(payload["arguments"], json!({"after": "noise"}));
    assert_eq!(
        env.start_pids().len(),
        1,
        "空闲噪声不得污染下一次调用或触发重启"
    );
}

#[test]
fn launch_args_switch_between_allow_path_open_and_import_roots() {
    let env = TestEnv::new("args", 120_000);
    let context = Context::from_env();
    let mut config = env.config.clone();
    config.allow_roots = vec![env.root.join("a"), env.root.join("b")];
    config.strict_path_trust = true;
    let app = ZwordApp::with_config(&context, config);

    let ok = text_of(call(
        &app,
        json!({"tool": "echo", "arguments": {"tags": true}}),
    ));
    assert!(ok.contains("echo"), "{ok}");
    let entries = env.log_entries();
    let start = entries
        .iter()
        .find(|entry| entry["event"] == "start")
        .expect("engine started");
    let argv: Vec<String> = start["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .map(|value| value.as_str().unwrap_or("").to_string())
        .collect();
    assert!(!argv.contains(&"--allow-path-open".to_string()), "{argv:?}");
    assert!(!argv.contains(&"--tools".to_string()), "{argv:?}");
    assert_eq!(
        import_roots(&argv),
        vec![
            env.root.join("a").to_string_lossy().into_owned(),
            env.root.join("b").to_string_lossy().into_owned()
        ],
        "每个根一个 --import-root：{argv:?}"
    );
    assert!(
        argv.contains(&"--strict-path-trust".to_string()),
        "{argv:?}"
    );
}

#[test]
fn results_over_one_mib_are_returned_as_blob_without_truncation() {
    let env = TestEnv::new("blob", 120_000);
    let context = Context::from_env();
    let app = ZwordApp::with_config(&context, env.config.clone());

    let small = text_of(call(
        &app,
        json!({"tool": "text", "arguments": {"text": "{\"status\":\"ok\"}"}}),
    ));
    assert_eq!(small, "{\"status\":\"ok\"}", "小结果保持内联文本");

    let bytes = 1024 * 1024 + 100;
    let outcome = call(&app, json!({"tool": "big", "arguments": {"bytes": bytes}}));
    let (path, name, mime_type) = match outcome {
        ToolOutcome::Blob {
            path,
            name,
            mime_type,
        } => (path, name, mime_type),
        ToolOutcome::Text(text) => {
            panic!("超过 1 MiB 不得内联（{} bytes）", text.len())
        }
        ToolOutcome::Error(error) => panic!("大结果不应报错：{error}"),
    };
    assert!(
        path.starts_with(env.temp.join("incoming")),
        "blob 落在宿主临时目录 incoming/ 下：{}",
        path.display()
    );
    assert!(name.contains("big"), "blob 名字带工具名：{name}");
    assert_eq!(mime_type, "application/json");
    let content = std::fs::read_to_string(&path).expect("blob file");
    assert!(content.len() > 1024 * 1024, "blob 内容完整、未被截断");
    let parsed: Value = serde_json::from_str(&content).expect("blob is upstream JSON text");
    assert_eq!(parsed["status"], json!("ok"));
    assert_eq!(
        parsed["blob"].as_str().expect("blob string").len(),
        bytes,
        "1 字节都不少"
    );
}
