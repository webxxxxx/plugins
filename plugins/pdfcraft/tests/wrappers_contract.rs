//! 薄封装清单（规格 1.1）：参数即上游同名工具参数，逐个可调，`effect` 与重试语义一致。
//!
//! 写在 `mcp_bridge.rs` 之外的独立文件，方便单独跑：
//! `cargo test --test wrappers_contract`。
//! 这里只用测试替身（离线）；真上游的无头实调记录在票 04 的验收证据里。

mod common;

use common::{blob_of, call_of, error_of, json_of, upstream_payload, Fixture};
use pdfcraft::bridge::{is_read_only, WRAPPER_READ_ONLY, WRAPPER_TOOLS};
use pdfcraft::PdfCraft;
use serde_json::{json, Value};
use webxui_app_runtime::Plugin;

/// 每个薄封装的最小参数，按**实测**的 `tools` 表来（`doc_inspect` 之类吃 `doc` id，
/// `doc_open` 吃文件路径，`doc_combine` 吃 `paths` + `out`，`doc_split` 吃 `doc` + `out_dir`）。
fn sample_arguments(tool: &str) -> Value {
    match tool {
        "command_list" | "render_preview" => json!({}),
        "command_run" => json!({ "id": "file.properties", "params": { "doc": 1 } }),
        "command_batch" => json!({
            "steps": [{ "id": "file.properties", "params": { "doc": 1 } }],
            "stop_on_error": true
        }),
        "doc_open" => json!({ "path": "a.pdf" }),
        "doc_inspect" | "doc_close" => json!({ "doc": 1 }),
        "doc_save" => json!({ "doc": 1, "path": "out.pdf" }),
        "doc_optimize" => json!({ "doc": 1, "path": "optimized.pdf" }),
        "doc_split" => json!({ "doc": 1, "out_dir": "split", "every": 1 }),
        "doc_combine" => json!({ "paths": ["a.pdf", "b.pdf"], "out": "merged.pdf" }),
        "text_extract" => json!({ "doc": 1, "pages": [1] }),
        "text_find" => json!({ "doc": 1, "query": "invoice" }),
        _ => json!({}),
    }
}

fn fixture_for(tool: &str) -> Fixture {
    let fx = Fixture::new(&format!("wrapper-{}", tool.replace('_', "-")));
    if tool == "render_preview" {
        fx.with_env("FAKE_CLI_PNG_TOOL", "render_preview")
    } else {
        fx
    }
}

#[test]
fn every_declared_wrapper_is_callable_with_the_upstream_tool_arguments() {
    for tool in WRAPPER_TOOLS {
        let fx = fixture_for(tool);
        let mut app = fx.plugin();

        // 薄封装：参数直接就是上游同名工具的参数（不套 {tool, arguments}）。
        let outcome = app.call(tool, &sample_arguments(tool));

        if *tool == "render_preview" {
            let (path, name, mime_type) = blob_of(outcome);
            assert!(
                path.is_file(),
                "{tool} 的 PNG 要落成 blob：{}",
                path.display()
            );
            assert_eq!(mime_type, "image/png");
            assert_eq!(name, "render_preview.png");
        } else {
            let payload = json_of(outcome);
            assert_eq!(payload["ok"], json!(true), "{tool}: {payload}");
            assert_eq!(payload["tool"], json!(*tool), "{tool}: {payload}");
            let upstream = upstream_payload(&payload);
            assert_eq!(
                upstream["tool"],
                json!(*tool),
                "{tool} 的薄封装要转发给上游同名工具"
            );
        }
        assert_eq!(
            fx.upstream_calls(),
            vec![*tool],
            "{tool} 只发一次同名 tools/call（薄封装不走 call 的 tool/arguments 外形）"
        );
    }
}

#[test]
fn a_wrapper_forwards_its_arguments_verbatim_not_wrapped_in_tool_and_arguments() {
    let fx = Fixture::new("wrapper-args");
    let mut app = fx.plugin();

    let payload = json_of(app.call(
        "text_find",
        &json!({ "doc": 1, "query": "invoice", "limit": 5 }),
    ));

    let upstream = upstream_payload(&payload);
    assert_eq!(upstream["arguments"]["query"], json!("invoice"));
    assert_eq!(upstream["arguments"]["limit"], json!(5));
    assert!(
        upstream["arguments"].get("tool").is_none(),
        "薄封装的参数不该被再套一层 tool/arguments：{upstream}"
    );
    assert_eq!(fx.upstream_calls(), vec!["text_find"]);
}

#[test]
fn a_wrapper_rejects_non_object_arguments_with_a_readable_message() {
    let fx = Fixture::new("wrapper-bad-args");
    let mut app = fx.plugin();

    let error = error_of(app.call("doc_inspect", &json!("a.pdf")));

    assert!(error.contains("doc_inspect"), "{error}");
    assert!(error.contains("必须是 JSON 对象"), "{error}");
    assert!(
        fx.upstream_calls().is_empty(),
        "参数不是对象时不该发给上游：{:?}",
        fx.upstream_calls()
    );

    // null 当成空对象处理（上游自己去抱怨缺参数）
    let payload = json_of(app.call("command_list", &Value::Null));
    assert_eq!(payload["ok"], json!(true), "{payload}");
}

#[test]
fn a_wrapper_keeps_the_read_side_retry_semantics() {
    // read 侧薄封装：会话崩了在新子进程里重试一次。
    let fx = Fixture::new("wrapper-retry-read").with_env("FAKE_CLI_MODE", "crash-once");
    let mut app = fx.plugin();

    let payload = json_of(app.call("doc_inspect", &json!({ "path": "a.pdf" })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(fx.spawns().len(), 2, "read 侧薄封装要重试一次");
}

#[test]
fn a_wrapper_on_the_write_side_is_never_retried() {
    // write 侧薄封装（doc_open / doc_save / …）：写类不重试，并说清「可能已执行」。
    let fx = Fixture::new("wrapper-retry-write").with_env("FAKE_CLI_MODE", "crash-once");
    let mut app = fx.plugin();

    let error = error_of(app.call("doc_open", &json!({ "path": "a.pdf" })));

    assert!(error.contains("可能已执行"), "{error}");
    assert_eq!(fx.spawns().len(), 1, "写类薄封装不该在新子进程里重发");
}

#[test]
fn the_read_side_wrappers_are_exactly_the_ones_the_measurement_confirms() {
    // 实测：上游每个工具带 read_only 布尔；薄封装里 read 的是
    // command_list / render_preview / doc_inspect / text_extract / text_find，
    // 其余（doc_open / doc_save / doc_close / doc_combine / doc_split / doc_optimize /
    // command_run / command_batch）是 write。
    let mut expected: Vec<&str> = vec![
        "command_list",
        "render_preview",
        "doc_inspect",
        "text_extract",
        "text_find",
    ];
    expected.sort();
    let mut actual: Vec<&str> = WRAPPER_READ_ONLY.to_vec();
    actual.sort();
    assert_eq!(actual, expected);

    for tool in WRAPPER_TOOLS {
        assert_eq!(
            is_read_only(tool),
            WRAPPER_READ_ONLY.contains(tool),
            "{tool} 的重试语义与 read/write 分类不一致"
        );
    }
    for tool in [
        "doc_open",
        "doc_save",
        "doc_close",
        "doc_combine",
        "doc_split",
        "doc_optimize",
        "command_run",
        "command_batch",
    ] {
        assert!(
            !is_read_only(tool),
            "{tool} 应当按 write 处理（不自动重试）"
        );
    }
}

#[test]
fn the_call_passthrough_still_reaches_every_upstream_tool_including_the_wrappers() {
    // 薄封装是便捷路径；`call` 的可达性不能因为加了薄封装而缩水。
    let fx = Fixture::new("wrapper-call-still-works");
    let mut app = fx.plugin();

    let payload = json_of(call_of(&mut app, "doc_open", json!({ "path": "a.pdf" })));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    assert_eq!(payload["tool"], json!("doc_open"));
    assert_eq!(fx.upstream_calls(), vec!["doc_open"]);
}

#[test]
fn a_wrapper_whose_tool_the_upstream_no_longer_reports_is_not_pre_checked_away() {
    // 薄封装的工具名来自实测定稿的工具面，所以不走 `call` 的未知名预检；
    // 上游若真回 -32602，错误照样可读（不静默失败）。
    let fx =
        Fixture::new("wrapper-unknown-upstream").with_env("FAKE_CLI_TOOLS", "doc_open,doc_save");
    let mut app = fx.plugin();

    let error = error_of(app.call("doc_split", &json!({ "path": "a.pdf" })));

    assert!(
        error.contains("JSON-RPC") || error.contains("unknown tool"),
        "上游的 -32602 要原样透传：{error}"
    );
    assert_eq!(fx.upstream_calls(), vec!["doc_split"]);
}

#[test]
fn render_preview_as_a_wrapper_hands_the_png_back_as_a_blob() {
    // 票面验证方式点名：`render_preview` 走 `$blobPath`。
    let fx = Fixture::new("wrapper-preview-blob").with_env("FAKE_CLI_PNG_TOOL", "render_preview");
    let mut app = fx.plugin();

    let (path, name, mime_type) = blob_of(app.call("render_preview", &json!({ "page": 1 })));

    assert!(
        path.display().to_string().contains("incoming"),
        "{}",
        path.display()
    );
    assert_eq!(name, "render_preview.png");
    assert_eq!(mime_type, "image/png");
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
}

#[test]
fn an_upstream_error_inside_a_wrapper_is_reported_as_an_error_not_a_success() {
    let fx = Fixture::new("wrapper-iserror").with_env("FAKE_CLI_ISERROR_TOOL", "doc_save");
    let mut app = fx.plugin();

    let error = error_of(app.call("doc_save", &json!({ "path": "out.pdf" })));

    assert!(error.contains("boom"), "{error}");
}

#[test]
fn every_wrapper_sits_under_the_read_or_write_effect_of_the_manifest() {
    // 这里只锁「薄封装集合 == manifest 里的 16 项」；effect 逐项一致由 manifest_contract 盯。
    let manifest: Value = serde_json::from_str(include_str!("../package/manifest.json")).unwrap();
    let declared: Vec<&str> = manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|capability| capability["name"].as_str().unwrap())
        .collect();
    for tool in WRAPPER_TOOLS {
        assert!(declared.contains(tool), "manifest 缺薄封装 {tool}");
    }
    let local = ["ping", "state", "bootstrap", "tools", "call", "batch"];
    assert_eq!(declared.len(), local.len() + WRAPPER_TOOLS.len());
}

#[test]
fn the_wrapper_list_is_deduplicated() {
    let mut names: Vec<&str> = WRAPPER_TOOLS.to_vec();
    let before = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), before, "薄封装清单里不能有重名");
    assert_eq!(
        <PdfCraft as Plugin>::CAPABILITIES.len(),
        before + 6,
        "能力总数 = 模板 3 + 桥 3 + 薄封装"
    );
}
