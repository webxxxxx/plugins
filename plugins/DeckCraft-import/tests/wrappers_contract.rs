//! 与上游同名的薄封装（票 7）：每个包装能力就是那个工具的参数，不用再套一层
//! `{tool, arguments}`。
//!
//! Seam: `Plugin::CAPABILITIES` + 每个薄封装的能力调用，加上替身 CLI 的 call 日志、
//! 以及 `package/manifest.json` 的逐项对照。
//!
//! 清单是 headless 实测裁定的：26 个候选中 24 个可用；`screenshot` 与 `call_app`
//! 明确要「打开的 DeckCraft 窗口」，无头不可用，因此不做薄封装，只保留经 `call` 的
//! 可达性（实测报错原文见 README 与 docs/acceptance-0.1.0.md）。

mod common;

use common::{call_of, error_of, json_of, Fixture};
use deckcraft::bridge::{
    is_wrapper, HEADLESS_UNAVAILABLE_TOOLS, LOCAL_CAPABILITIES, WRAPPER_CANDIDATES, WRAPPER_TOOLS,
};
use serde_json::{json, Value};
use webxui_app_runtime::{Plugin, ToolOutcome};

fn manifest() -> Value {
    serde_json::from_str(include_str!("../package/manifest.json")).expect("manifest 是 JSON")
}

fn declared_capability(name: &str) -> Value {
    manifest()["capabilities"]
        .as_array()
        .expect("capabilities 数组")
        .iter()
        .find(|item| item["name"] == json!(name))
        .cloned()
        .unwrap_or_else(|| panic!("manifest 缺能力 {name}"))
}

#[test]
fn every_wrapper_is_declared_as_a_capability_with_its_effect() {
    let declared = <deckcraft::DeckCraft as svcd_plugin::Plugin>::CAPABILITIES;
    for name in WRAPPER_TOOLS {
        assert!(
            declared.contains(name),
            "薄封装 {name} 必须在 Plugin::CAPABILITIES 里（否则宿主不会转发）"
        );
    }
    // spec §1 的 effect 标注
    for read_only in [
        "list_commands",
        "inspect_document",
        "inspect_slide",
        "list_presentations",
        "render_slide",
        "agent_folders",
    ] {
        assert_eq!(
            declared_capability(read_only)["effect"],
            json!("read"),
            "{read_only} 只读，effect 应当标 read"
        );
    }
    for write in [
        "run_command",
        "new_presentation",
        "open_presentation",
        "save_presentation",
        "export",
        "add_slide",
        "go_to_slide",
        "add_shape",
        "add_text_box",
        "set_text",
        "insert_picture",
        "insert_table",
        "insert_chart",
        "select",
        "pointer",
        "select_tool",
        "key",
        "type_text",
    ] {
        assert_eq!(
            declared_capability(write)["effect"],
            json!("write"),
            "{write} 会改文稿，effect 应当标 write"
        );
    }
}

#[test]
fn the_wrapper_set_is_the_measured_candidates_minus_the_window_only_tools() {
    assert_eq!(WRAPPER_CANDIDATES.len(), 26, "候选 26 个（27 个上游工具去掉同名 batch）");
    assert_eq!(WRAPPER_TOOLS.len(), 24);
    for name in WRAPPER_TOOLS {
        assert!(
            WRAPPER_CANDIDATES.contains(name),
            "{name} 必须在候选清单里（薄封装只能来自候选）"
        );
    }
    for name in HEADLESS_UNAVAILABLE_TOOLS {
        assert!(!WRAPPER_TOOLS.contains(name), "{name} 无头不可用，不做薄封装");
    }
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
        "run_command",
        "new_presentation",
        "open_presentation",
        "save_presentation",
        "export",
        "inspect_document",
        "inspect_slide",
        "list_presentations",
        "render_slide",
        "add_slide",
        "go_to_slide",
        "add_shape",
        "add_text_box",
        "set_text",
        "insert_picture",
        "insert_table",
        "insert_chart",
        "select",
        "pointer",
        "select_tool",
        "key",
        "type_text",
        "agent_folders",
    ] {
        assert!(is_wrapper(expected), "{expected} 应当是薄封装");
    }
}

#[test]
fn the_capability_count_stays_within_the_thirty_two_ceiling() {
    let declared = <deckcraft::DeckCraft as svcd_plugin::Plugin>::CAPABILITIES;
    assert_eq!(declared.len(), 30, "3 模板 + 3 桥 + 24 薄封装");
    assert!(declared.len() <= 32, "spec 的上限是 32 项：{}", declared.len());
}

#[test]
fn each_wrapper_forwards_to_the_upstream_tool_of_the_same_name() {
    let fx = Fixture::new("wrappers");
    let mut app = fx.plugin();

    // 用上游确实接受的参数（`add_shape` 认 rect/ellipse 这类预设名，不认 "rectangle"）
    let arguments = json!({
        "x": 40, "y": 40, "w": 200, "h": 80, "text": "probe", "preset": "rect", "path": "a.pptx"
    });

    for name in WRAPPER_TOOLS {
        if *name == "render_slide" {
            continue; // 图像工具回 PNG 内容块，走 blob（下面单测）
        }
        let payload = json_of(app.call(name, &arguments));
        assert_eq!(payload["ok"], json!(true), "{name}: {payload}");
        let inner = common::upstream_payload(&payload);
        assert_eq!(inner["tool"], json!(name), "{name} 应当转发同名工具");
        assert_eq!(
            inner["arguments"]["text"],
            json!("probe"),
            "{name} 的参数要原样转发（不用套 {{tool, arguments}}）"
        );
    }
    let called = fx.upstream_calls();
    assert_eq!(
        called.len(),
        WRAPPER_TOOLS.len() - 1,
        "每个薄封装只发一次上游调用（render_slide 单独测）：{called:?}"
    );
    assert_eq!(
        fx.spawns().len(),
        1,
        "所有薄封装共用一个 MCP 会话：{:?}",
        fx.spawns()
    );
}

#[test]
fn a_wrapper_argument_object_is_passed_through_untouched() {
    let fx = Fixture::new("wrapper-args");
    let mut app = fx.plugin();
    let arguments = json!({ "rows": 2, "cols": 3, "data": [["a", "b", "c"], ["1", "2", "3"]] });

    let payload = json_of(app.call("insert_table", &arguments));

    let inner = common::upstream_payload(&payload);
    assert_eq!(inner["arguments"], arguments, "参数原样转发");
}

#[test]
fn a_wrapper_refuses_a_non_object_argument() {
    let fx = Fixture::new("wrapper-shape");
    let mut app = fx.plugin();

    let error = error_of(app.call("add_slide", &json!("please add a slide")));

    assert!(error.contains("add_slide"), "{error}");
    assert!(error.contains("JSON 对象"), "{error}");
    assert!(fx.upstream_calls().is_empty(), "参数形状不对就不该转发");
}

#[test]
fn a_wrapper_accepts_an_empty_argument_object() {
    let fx = Fixture::new("wrapper-empty");
    let mut app = fx.plugin();

    let payload = json_of(app.call("inspect_document", &json!({})));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(fx.upstream_calls(), vec!["inspect_document".to_string()]);
}

#[test]
fn the_image_wrapper_hands_back_a_png_blob() {
    let fx = Fixture::new("wrapper-render").with_env("FAKE_CLI_PNG_TOOL", "render_slide");
    let mut app = fx.plugin();

    let outcome = app.call("render_slide", &json!({ "slide": 0 }));

    match outcome {
        ToolOutcome::Blob { path, mime_type, .. } => {
            assert_eq!(mime_type, "image/png");
            assert!(path.starts_with(fx.temp.join("incoming")), "{}", path.display());
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "写出去的要是真的 PNG");
        }
        ToolOutcome::Text(text) => panic!("render_slide 应当走 PNG blob，却回文本：{text}"),
        ToolOutcome::Error(text) => panic!("期望 PNG blob，拿到错误：{text}"),
    }
    assert_eq!(fx.upstream_calls(), vec!["render_slide".to_string()]);
}

#[test]
fn the_window_only_tools_stay_reachable_through_call_and_pass_errors_through() {
    // 无头实测里 `call_app` 报的是「要打开的 DeckCraft 窗口」——上游报什么就透传什么。
    let fx = Fixture::new("window-only");
    let mut app = fx.plugin();

    assert!(!is_wrapper("call_app"));
    let payload = json_of(call_of(&mut app, "call_app", json!({ "method": "app.info" })));
    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["tool"], json!("call_app"));
    assert_eq!(fx.upstream_calls(), vec!["call_app".to_string()]);

    // `screenshot` 同样不经薄封装；成功时它回 PNG 内容块，走 $blobPath。
    assert!(!is_wrapper("screenshot"));
    let fx = Fixture::new("window-only-shot").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    let mut app = fx.plugin();
    match call_of(&mut app, "screenshot", json!({})) {
        ToolOutcome::Blob { mime_type, .. } => assert_eq!(mime_type, "image/png"),
        ToolOutcome::Text(text) => panic!("screenshot 应当走 PNG blob：{text}"),
        ToolOutcome::Error(text) => panic!("期望 PNG blob，拿到错误：{text}"),
    }
    assert_eq!(fx.upstream_calls(), vec!["screenshot".to_string()]);
}

#[test]
fn an_upstream_window_only_error_text_is_handed_back_verbatim() {
    // 实测原文（ticket 7）：`screenshot: it needs the open DeckCraft window: ...`；
    // 替身的 isError 模拟同形状的拒绝，插件不做改写。
    let fx = Fixture::new("window-only-error").with_env("FAKE_CLI_ISERROR_TOOL", "call_app");
    let mut app = fx.plugin();

    let error = error_of(call_of(&mut app, "call_app", json!({ "method": "app.info" })));

    assert!(error.contains("boom"), "上游错误文本要原样带回：{error}");
    assert!(error.contains("isError"), "{error}");
    assert_eq!(fx.upstream_calls(), vec!["call_app".to_string()]);
}

#[test]
fn a_window_only_tool_called_through_a_wrapper_name_is_an_unknown_capability() {
    let fx = Fixture::new("window-wrapper");
    let mut app = fx.plugin();

    let error = error_of(app.call("screenshot", &json!({})));

    assert!(error.contains("unknown tool"), "{error}");
    assert!(error.contains("screenshot"), "{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "没声明的能力宿主不会转发，插件也不该偷偷发出去：{:?}",
        fx.upstream_calls()
    );
}

#[test]
fn the_upstream_batch_is_still_reachable_through_call() {
    let fx = Fixture::new("upstream-batch-wrapper");
    let mut app = fx.plugin();

    let payload = json_of(call_of(
        &mut app,
        "batch",
        json!({ "calls": [{ "tool": "list_commands" }] }),
    ));

    let inner = common::upstream_payload(&payload);
    assert_eq!(inner["tool"], json!("batch"));
    assert_eq!(fx.upstream_calls(), vec!["batch".to_string()]);
}

#[test]
fn manifest_schemas_are_the_upstream_schemas_for_every_wrapper() {
    // 静态镜像是给「agent 不用先调 tools 就知道参数」用的；键必须与上游 inputSchema 对得上。
    for name in WRAPPER_TOOLS {
        let capability = declared_capability(name);
        let schema = capability["inputSchema"].as_object().unwrap_or_else(|| panic!("{name} 缺 schema"));
        assert_eq!(schema.get("type").and_then(Value::as_str), Some("object"), "{name}: {schema:?}");
        assert!(schema.contains_key("properties"), "{name} 的 schema 要有 properties");
        assert!(
            capability["desc"].as_str().map(|text| !text.is_empty()).unwrap_or(false),
            "{name} 缺 desc"
        );
    }
    // 几个关键工具的必填项要与上游一致
    assert_eq!(
        declared_capability("add_shape")["inputSchema"]["required"],
        json!(["preset", "x", "y", "w", "h"])
    );
    assert_eq!(
        declared_capability("set_text")["inputSchema"]["required"],
        json!(["id", "text"])
    );
    assert_eq!(
        declared_capability("run_command")["inputSchema"]["required"],
        json!(["command"])
    );
    assert_eq!(
        declared_capability("export")["inputSchema"]["properties"]["format"]["enum"][0],
        json!("png"),
        "export 的 format 枚举是实测的上游 schema"
    );
}
