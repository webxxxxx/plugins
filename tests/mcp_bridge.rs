//! MCP 桥的行为契约（通过公开能力面观察，不碰内部结构）。
//!
//! Seam: `Plugin::call` 的 `tools` / `call` 能力，加上替身 CLI 落下的 spawn/call 日志。
//! 这几条是票面写明的验收点：只读调用可以重试、写调用不自动重试、超时一律不重试、
//! 越界路径不发给上游、会话旗标要带 automation 读写根。

mod common;

use common::{call, error_of, json_of, text_of, Fixture};
use serde_json::{json, Value};
use webxui_app_runtime::{Plugin, ToolOutcome};

#[test]
fn tools_lists_the_upstream_tool_surface() {
    let fx = Fixture::new("tools");
    let mut app = fx.plugin();

    let payload = json_of(app.call("tools", &json!({})));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["count"], json!(19), "上游 v0.22.0 报 19 个工具：{payload}");
    let names: Vec<&str> = payload["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"get_text"), "{names:?}");
    assert!(names.contains(&"save_document"), "{names:?}");
    assert!(names.contains(&"batch"), "上游自己的 batch 也在工具面里：{names:?}");
}

#[test]
fn call_forwards_the_tool_and_its_arguments_to_the_upstream_session() {
    let fx = Fixture::new("call");
    let mut app = fx.plugin();

    let payload = json_of(call(&mut app, "get_text", json!({ "doc": "main" })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["tool"], json!("get_text"));
    assert_eq!(payload["isError"], json!(false));
    let inner = common::upstream_payload(&payload);
    assert_eq!(inner["tool"], json!("get_text"));
    assert_eq!(inner["arguments"]["doc"], json!("main"));
    assert_eq!(fx.upstream_calls(), vec!["get_text".to_string()]);
}

#[test]
fn the_session_is_started_headless_with_the_configured_automation_roots() {
    // 上游 `wordcraft-cli mcp` 默认就要 `--automation-read-root` 与
    // `--automation-write-root`（不给就直接 exits 2），窗口无关的会话还要 `--headless`。
    let fx = Fixture::new("argv");
    let mut app = fx.plugin();

    json_of(call(&mut app, "get_text", json!({})));

    let spawns = fx.spawns();
    assert_eq!(spawns.len(), 1, "一个会话只起一个子进程：{spawns:?}");
    let argv = &spawns[0];
    assert!(argv.contains("mcp"), "{argv}");
    assert!(argv.contains("--headless"), "要要无窗口会话：{argv}");
    assert!(
        argv.contains(&format!("--automation-read-root {}", fx.read.display())),
        "读根要交给上游把关：{argv}"
    );
    assert!(
        argv.contains(&format!("--automation-write-root {}", fx.write.display())),
        "写根要交给上游把关：{argv}"
    );
}

#[test]
fn an_unknown_tool_name_is_refused_with_suggestions_and_never_sent_upstream() {
    let fx = Fixture::new("unknown");
    let mut app = fx.plugin();

    let error = error_of(call(&mut app, "get_txt", json!({})));

    assert!(error.contains("get_txt"), "回显错名：{error}");
    assert!(error.contains("get_text"), "给近似候选：{error}");
    assert!(error.contains("先用 tools"), "指路怎么发现工具：{error}");
    assert!(
        !fx.upstream_calls().iter().any(|tool| tool == "get_txt"),
        "未知名字不应发给上游：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn a_path_outside_the_write_root_is_refused_before_it_reaches_the_cli() {
    let fx = Fixture::new("boundary");
    let mut app = fx.plugin();
    let outside = fx.root.join("elsewhere").join("leak.docx");

    let error = error_of(call(
        &mut app,
        "save_document",
        json!({ "path": outside.display().to_string() }),
    ));

    assert!(error.contains("write_root"), "报错要点出配置键：{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "越界请求不应发给上游：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn a_read_only_call_is_retried_once_in_a_new_session_after_the_pipe_dies() {
    let fx = Fixture::new("retry-read").with_env("FAKE_CLI_MODE", "crash-once");
    let mut app = fx.plugin();

    let payload = json_of(call(&mut app, "get_text", json!({})));

    assert_eq!(payload["ok"], json!(true), "只读调用应当在新子进程里重试成功：{payload}");
    assert_eq!(fx.spawns().len(), 2, "重试要真的起第二个子进程：{:?}", fx.spawns());
}

#[test]
fn a_write_call_is_never_replayed_after_the_pipe_dies() {
    let fx = Fixture::new("retry-write").with_env("FAKE_CLI_MODE", "crash-once");
    let mut app = fx.plugin();

    let error = error_of(call(&mut app, "type_text", json!({ "text": "hi" })));

    assert!(error.contains("未自动重试"), "要说清没有自动重试：{error}");
    assert!(error.contains("可能已执行"), "要说清它可能已经执行：{error}");
    assert_eq!(fx.spawns().len(), 1, "写调用不该自己重试：{:?}", fx.spawns());
    assert_eq!(
        fx.upstream_calls(),
        vec!["type_text".to_string()],
        "只应发出一次"
    );
}

#[test]
fn a_timeout_is_reported_and_never_retried() {
    let fx = Fixture::new("timeout").with_env("FAKE_CLI_MODE", "hang:get_text");
    let mut settings = fx.settings();
    settings.timeout_ms = 1_500;
    let mut app = fx.plugin_with(settings);

    let error = error_of(call(&mut app, "get_text", json!({})));

    assert!(error.contains("超时"), "要报超时：{error}");
    assert!(error.contains("timeout_ms"), "要指路调大哪个配置：{error}");
    assert_eq!(fx.spawns().len(), 1, "超时不要重试：{:?}", fx.spawns());
}

#[test]
fn an_upstream_jsonrpc_error_keeps_the_session_alive() {
    let fx = Fixture::new("jsonrpc").with_env("FAKE_CLI_MODE", "jsonrpc-error:get_text");
    let mut app = fx.plugin();

    let error = error_of(call(&mut app, "get_text", json!({})));

    assert!(error.contains("JSON-RPC"), "要区分协议层抱怨：{error}");
    assert!(error.contains("未重启"), "要说会话还活着：{error}");

    // 同一个会话还能接着用
    let payload = json_of(call(&mut app, "inspect_document", json!({})));
    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(fx.spawns().len(), 1, "上游抱怨不该重启会话：{:?}", fx.spawns());
}

#[test]
fn an_oversized_result_is_handed_back_as_a_blob_file() {
    let fx = Fixture::new("blob")
        .with_env("FAKE_CLI_PAD_TEXT_BYTES", "1200000")
        .with_env("FAKE_CLI_PAD_TOOL", "get_text");
    let mut app = fx.plugin();

    let outcome = call(&mut app, "get_text", json!({}));

    let path = match outcome {
        ToolOutcome::Blob { path, .. } => path,
        ToolOutcome::Text(text) => panic!("超过上限的结果应当走 blob，却内联回了 {} 字节", text.len()),
        ToolOutcome::Error(text) => panic!("期望 blob，拿到错误：{text}"),
    };
    assert!(path.is_file(), "blob 文件要真的落盘：{}", path.display());
    assert!(
        path.starts_with(fx.temp.join("incoming")),
        "blob 要落在宿主 temp 的 incoming/ 下：{}",
        path.display()
    );
    let payload: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(payload["tool"], json!("get_text"));
}

#[test]
fn a_screenshot_image_block_becomes_a_png_blob() {
    let fx = Fixture::new("screenshot").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    let mut app = fx.plugin();

    let outcome = call(&mut app, "screenshot", json!({}));

    let (path, mime_type) = match outcome {
        ToolOutcome::Blob { path, mime_type, .. } => (path, mime_type),
        ToolOutcome::Text(text) => panic!("screenshot 应当走 blob，却内联回了：{text}"),
        ToolOutcome::Error(text) => panic!("期望 PNG blob，拿到错误：{text}"),
    };
    assert_eq!(mime_type, "image/png");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "写出去的要是真的 PNG");
}

#[test]
fn a_relative_read_path_is_resolved_under_the_first_read_root() {
    let fx = Fixture::new("relative-read");
    let mut app = fx.plugin();

    let payload = json_of(call(&mut app, "open_document", json!({ "path": "specs/a.docx" })));

    let inner = common::upstream_payload(&payload);
    let sent = inner["arguments"]["path"].as_str().expect("发给上游的 path");
    assert_eq!(
        std::path::PathBuf::from(sent),
        fx.read.join("specs").join("a.docx"),
        "相对路径要按读根解成绝对路径再发给上游"
    );
}

#[test]
fn a_missing_cli_error_names_the_config_key_and_the_bundled_path() {
    let fx = Fixture::new("no-cli");
    let mut settings = fx.settings();
    settings.cli_path = String::new();
    let mut app = fx.plugin_with(settings);

    let error = error_of(call(&mut app, "get_text", json!({})));

    assert!(error.contains("wordcraft-cli"), "{error}");
    assert!(error.contains("cli_path"), "{error}");
    assert!(error.contains("WORDCRAFT_SKIP_PREBUILD"), "要指路怎么补回包内 CLI：{error}");
    let _ = text_of;
}
