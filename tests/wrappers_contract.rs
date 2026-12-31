//! 与上游同名的薄封装：每个包装能力就是那个工具的参数，不用再套一层 `{tool, arguments}`。
//!
//! Seam: `Plugin::CAPABILITIES` + 每个薄封装的能力调用，加上替身 CLI 的 call 日志。
//! WordCraft 上游 v0.22.0 的 19 个 MCP 工具里，`batch` 与插件的 `batch` 能力同名，
//! 所以薄封装是 18 个：上游的 `batch` 仍然能通过 `call {tool:"batch"}` 调。

mod common;

use common::{call, error_of, json_of, text_of, Fixture};
use serde_json::{json, Value};
use webxui_app_runtime::{Plugin, ToolOutcome};
use wordcraft::bridge::{is_wrapper, LOCAL_CAPABILITIES, WRAPPER_TOOLS};

#[test]
fn every_wrapper_is_declared_as_a_capability() {
    let declared = <wordcraft::WordCraft as svcd_plugin::Plugin>::CAPABILITIES;
    for name in WRAPPER_TOOLS {
        assert!(
            declared.contains(name),
            "薄封装 {name} 必须在 Plugin::CAPABILITIES 里（否则宿主不会转发）"
        );
    }
}

#[test]
fn the_wrapper_set_is_wordcrafts_mcp_tools_minus_the_colliding_batch() {
    // 上游 v0.22.0 的 19 个工具：batch 与插件自己的 batch 能力同名。
    assert_eq!(WRAPPER_TOOLS.len(), 18, "{:?}", WRAPPER_TOOLS);
    assert!(
        !WRAPPER_TOOLS.contains(&"batch"),
        "上游的 batch 不当薄封装（否则会遮掉插件自己的多步 batch）；它仍能用 call 调"
    );
    for name in LOCAL_CAPABILITIES {
        assert!(
            !WRAPPER_TOOLS.contains(name),
            "插件侧能力 {name} 不能同时是上游薄封装"
        );
    }
    for expected in [
        "list_commands",
        "execute",
        "insert_table",
        "new_document",
        "open_document",
        "save_document",
        "type_text",
        "select_text",
        "get_text",
        "inspect_document",
        "render_page",
        "list_documents",
        "parity",
        "agent_folders",
        "screenshot",
        "click",
        "key",
        "ui_inspect",
    ] {
        assert!(is_wrapper(expected), "{expected} 应当是薄封装");
    }
}

#[test]
fn each_wrapper_forwards_to_the_upstream_tool_of_the_same_name() {
    let fx = Fixture::new("wrappers");
    let mut app = fx.plugin();

    for name in WRAPPER_TOOLS {
        if matches!(*name, "agent_folders" | "screenshot") {
            continue; // agent_folders 由插件自己回答；screenshot 回的是 PNG 内容块，下面单测
        }
        let payload = json_of(app.call(name, &json!({ "probe": name })));
        assert_eq!(payload["ok"], json!(true), "{name}: {payload}");
        let inner = common::upstream_payload(&payload);
        assert_eq!(inner["tool"], json!(name), "{name} 应当转发同名工具");
        assert_eq!(
            inner["arguments"]["probe"],
            json!(name),
            "{name} 的参数要原样转发（不用套 {{tool, arguments}}）"
        );
    }
    let called = fx.upstream_calls();
    assert_eq!(
        called.len(),
        WRAPPER_TOOLS.len() - 2,
        "每个薄封装只发一次上游调用：{called:?}"
    );
}

#[test]
fn the_screenshot_wrapper_forwards_to_the_screenshot_tool() {
    let fx = Fixture::new("wrapper-screenshot").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    let mut app = fx.plugin();

    let outcome = app.call("screenshot", &json!({}));

    match outcome {
        ToolOutcome::Blob { mime_type, .. } => assert_eq!(mime_type, "image/png"),
        ToolOutcome::Text(text) => panic!("screenshot 应当走 PNG blob，却回文本：{text}"),
        ToolOutcome::Error(text) => panic!("期望 PNG blob，拿到错误：{text}"),
    }
    assert_eq!(fx.upstream_calls(), vec!["screenshot".to_string()]);
}

#[test]
fn agent_folders_is_answered_by_the_plugin_without_starting_a_session() {
    // 答案本来就是插件配置里的根；插件也在把请求交给上游之前按它们守住边界。
    let fx = Fixture::new("folders");
    let mut app = fx.plugin();

    let payload = json_of(app.call("agent_folders", &json!({})));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["source"], json!("plugin"));
    assert_eq!(payload["read_roots"], json!([fx.read.display().to_string()]));
    assert_eq!(payload["write_root"], json!(fx.write.display().to_string()));
    assert!(
        fx.spawns().is_empty(),
        "agent_folders 不该起上游会话：{:?}",
        fx.spawns()
    );
}

#[test]
fn the_upstream_batch_is_still_reachable_through_call() {
    let fx = Fixture::new("upstream-batch");
    let mut app = fx.plugin();

    let payload = json_of(call(
        &mut app,
        "batch",
        json!({ "calls": [{ "path": "a.docx" }] }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let inner = common::upstream_payload(&payload);
    assert_eq!(inner["tool"], json!("batch"));
    assert_eq!(fx.upstream_calls(), vec!["batch".to_string()]);
}

#[test]
fn the_plugin_batch_runs_steps_in_order_and_reports_each_one() {
    let fx = Fixture::new("batch-run");
    let mut app = fx.plugin();

    let payload = json_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "new_document", "arguments": {} },
                { "tool": "type_text", "arguments": { "text": "hello" } },
                { "tool": "save_document", "arguments": { "path": "out.docx" } },
            ]
        }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["atomic"], json!(false), "必须说清非原子：{payload}");
    assert_eq!(payload["total"], json!(3));
    assert_eq!(payload["succeeded"], json!(3));
    assert_eq!(payload["failed"], json!(0));
    assert_eq!(payload["stoppedAt"], Value::Null);
    assert_eq!(
        fx.upstream_calls(),
        vec![
            "new_document".to_string(),
            "type_text".to_string(),
            "save_document".to_string()
        ],
        "按顺序串行执行同一个会话"
    );
    assert_eq!(fx.spawns().len(), 1, "所有步骤共用一个 MCP 会话");
}

#[test]
fn batch_refuses_more_than_256_steps_without_truncating() {
    let fx = Fixture::new("batch-cap");
    let mut app = fx.plugin();
    let calls: Vec<Value> = (0..257).map(|_| json!({ "tool": "get_text" })).collect();

    let error = error_of(app.call("batch", &json!({ "calls": calls })));

    assert!(error.contains("256"), "要说清上限：{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "超限时一项都不该执行：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn batch_rejects_plugin_side_capabilities_before_running_anything() {
    let fx = Fixture::new("batch-local");
    let mut app = fx.plugin();

    let error = error_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "get_text" },
                { "tool": "batch", "arguments": {} },
            ]
        }),
    ));

    assert!(error.contains("batch"), "{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "请求本身不合法就不该开跑：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn batch_with_continue_on_error_false_stops_at_the_first_failure() {
    let fx = Fixture::new("batch-stop").with_env("FAKE_CLI_ISERROR_TOOL", "type_text");
    let mut app = fx.plugin();

    let outcome = app.call(
        "batch",
        &json!({
            "continueOnError": false,
            "calls": [
                { "tool": "new_document", "arguments": {} },
                { "tool": "type_text", "arguments": { "text": "boom" } },
                { "tool": "save_document", "arguments": { "path": "out.docx" } },
            ]
        }),
    );
    // 有失败项时 batch 本身也交回错误形状的 JSON
    let payload: Value = serde_json::from_str(&error_of(outcome)).unwrap();

    assert_eq!(payload["ok"], json!(false), "{payload}");
    assert_eq!(payload["executed"], json!(2), "剩下的不该再跑：{payload}");
    assert_eq!(payload["succeeded"], json!(1));
    assert_eq!(payload["failed"], json!(1));
    assert_eq!(payload["stoppedAt"]["index"], json!(1), "{payload}");
    assert_eq!(payload["stoppedAt"]["tool"], json!("type_text"));
    assert_eq!(
        fx.upstream_calls(),
        vec!["new_document".to_string(), "type_text".to_string()],
        "短路后不再转发"
    );
}

#[test]
fn a_wrapper_batch_capability_still_answers_with_json_text() {
    let fx = Fixture::new("batch-json");
    let mut app = fx.plugin();

    let text = text_of(app.call("batch", &json!({ "calls": [{ "tool": "get_text" }] })));

    assert!(text.contains("\"atomic\":false"), "{text}");
}
