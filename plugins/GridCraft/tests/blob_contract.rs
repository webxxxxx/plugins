//! `screenshot` 的 PNG 与超大 JSON 结果都走 `$blobPath`（宿主 temp 的 `incoming/`）。
//!
//! 接缝：`Plugin::call` 返回的 `ToolOutcome`。宿主拿到 `ToolOutcome::Blob` 会把文件
//! 收进内容寻址存储并换成 `resource_link`，所以这里断言的 blob 三要素是
//! path（在 `<temp>/incoming/` 下）、name、mimeType，以及文件内容正是那份字节。

mod common;

use base64::Engine;
use common::{error_of, json_of, text_of, Fixture};
use gridcraft::GridCraft;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use webxui_app_runtime::{Plugin, ToolOutcome};

/// 1x1 透明 PNG（70 字节，PNG 魔数开头）。与替身里的常量同一份。
const ONE_PIXEL_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn one_pixel_png() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(ONE_PIXEL_PNG_BASE64)
        .expect("测试常量必须是合法 base64")
}

fn png_fixture(tag: &str) -> Fixture {
    Fixture::new(tag).with_env("FAKE_CLI_TOOLS", "screenshot,get_cell,set_cell,read_range")
}

fn blob_of(outcome: ToolOutcome) -> (PathBuf, String, String) {
    match outcome {
        ToolOutcome::Blob { path, name, mime_type } => (path, name, mime_type),
        ToolOutcome::Text(text) => panic!("期望 blob，拿到文本：{}", preview(&text)),
        ToolOutcome::Error(text) => panic!("期望 blob，拿到错误：{}", preview(&text)),
    }
}

fn preview(text: &str) -> String {
    text.chars().take(400).collect()
}

fn assert_inside_incoming(path: &Path, temp: &Path) {
    let incoming = temp.join("incoming");
    assert!(
        path.starts_with(&incoming),
        "blob 必须落在宿主 temp 的 incoming/ 下：{} 不在 {} 里",
        path.display(),
        incoming.display()
    );
}

#[test]
fn screenshot_delivers_the_png_as_a_blob_instead_of_inline_bytes() {
    let fx = png_fixture("shot-blob").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    let mut app = fx.plugin_with_temp();

    let (path, name, mime) = blob_of(app.call("screenshot", &json!({ "path": "shot.png" })));

    assert_inside_incoming(&path, &fx.temp);
    assert_eq!(mime, "image/png", "mimeType 要报成 image/png");
    assert!(name.contains("png"), "name 要能看出是 PNG：{name}");
    let bytes = fs::read(&path).expect("blob 文件要真的写出来");
    assert_eq!(bytes, one_pixel_png(), "写出的字节要正好是解码后的 PNG");
    assert_eq!(bytes[..4].to_vec(), vec![0x89, b'P', b'N', b'G'], "PNG 魔数");
}

#[test]
fn screenshot_through_call_returns_the_same_blob() {
    let fx = png_fixture("shot-via-call").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    let mut app = fx.plugin_with_temp();

    let outcome = app.call("call", &json!({ "tool": "screenshot", "arguments": { "path": "shot.png" } }));
    let (path, _, mime) = blob_of(outcome);

    assert_eq!(mime, "image/png");
    assert_inside_incoming(&path, &fx.temp);
    assert_eq!(fs::read(&path).unwrap(), one_pixel_png());
}

#[test]
fn a_text_block_carrying_base64_png_is_decoded_too() {
    let fx = png_fixture("shot-text")
        .with_env("FAKE_CLI_PNG_TOOL", "screenshot")
        .with_env("FAKE_CLI_PNG_AS_TEXT", "1");
    let mut app = fx.plugin_with_temp();

    let (path, _, mime) = blob_of(app.call("screenshot", &json!({ "path": "shot.png" })));

    assert_eq!(mime, "image/png");
    assert_eq!(fs::read(&path).unwrap(), one_pixel_png());
}

#[test]
fn a_reply_pointing_at_a_png_file_is_read_from_disk_and_delivered_as_blob() {
    // 桌面版的 screenshot 是先把 PNG 写到 path，再回一个指针；插件把它读回来交 blob。
    let fx = png_fixture("shot-file")
        .with_env("FAKE_CLI_PNG_TOOL", "screenshot")
        .with_env("FAKE_CLI_PNG_AS_FILE", "1");
    let mut app = fx.plugin_with_temp();

    let (path, _, mime) = blob_of(app.call("screenshot", &json!({ "path": "shot.png" })));

    assert_eq!(mime, "image/png");
    assert_inside_incoming(&path, &fx.temp);
    assert_eq!(fs::read(&path).unwrap(), one_pixel_png());
    assert!(fx.write.join("shot.png").is_file(), "上游写到写根的文件本身还在");
}

#[test]
fn an_undecodable_png_block_reports_the_reason_and_the_directory() {
    let fx = png_fixture("shot-bad-b64")
        .with_env("FAKE_CLI_PNG_TOOL", "screenshot")
        .with_env("FAKE_CLI_PNG_BASE64", "!!!this is not base64!!!");
    let mut app = fx.plugin_with_temp();

    let error = error_of(app.call("screenshot", &json!({ "path": "shot.png" })));

    assert!(
        error.contains("PNG") || error.to_lowercase().contains("png"),
        "要点出是 PNG 解码没过：{error}"
    );
    assert!(
        error.contains("解码") || error.to_lowercase().contains("decode") || error.contains("base64"),
        "要说清是解码失败：{error}"
    );
    assert!(
        error.contains(&fx.temp.join("incoming").display().to_string()),
        "要给出本来要写的目录：{error}"
    );
    assert!(error.contains("screenshot"), "要点出是哪个能力：{error}");
}

#[test]
fn an_unwritable_temp_is_a_readable_error_naming_the_directory_and_the_reason() {
    let fx = png_fixture("shot-no-temp").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    // temp 指向一个普通文件：建不出 incoming/
    let blocked = fx.root.join("temp-is-a-file");
    fs::write(&blocked, b"not a directory").unwrap();
    let mut app = fx.plugin_with_settings_and_temp(fx.settings(), Some(blocked.clone()));

    let error = error_of(app.call("screenshot", &json!({ "path": "shot.png" })));

    assert!(
        error.contains(&blocked.display().to_string()),
        "要给出那个 temp 路径：{error}"
    );
    assert!(error.contains("incoming"), "要说清要建的是 incoming/：{error}");
    assert!(
        error.contains("不可写") || error.to_lowercase().contains("writable") || error.contains("建不出"),
        "要给出原因：{error}"
    );
}

#[test]
fn without_a_host_temp_dir_the_screenshot_error_says_what_to_fix() {
    let fx = png_fixture("shot-temp-unset").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    // 不给 temp（相当于宿主没设 SVCD_TEMP_DIR）
    let mut app = fx.plugin_with_settings_and_temp(fx.settings(), None);

    let error = error_of(app.call("screenshot", &json!({ "path": "shot.png" })));

    assert!(error.contains("SVCD_TEMP_DIR"), "要点出是哪来的目录：{error}");
    assert!(error.contains("incoming"), "{error}");
    assert!(error.contains("screenshot"), "要点出是哪个能力：{error}");
}

#[test]
fn a_json_result_over_one_mib_is_delivered_as_a_blob_with_the_whole_content() {
    let fx = png_fixture("big-json").with_env("FAKE_CLI_PAD_TEXT_BYTES", "1200000");
    let mut app = fx.plugin_with_temp();

    let (path, name, mime) = blob_of(app.call("call", &json!({ "tool": "read_range", "arguments": {} })));

    assert_inside_incoming(&path, &fx.temp);
    assert_eq!(mime, "application/json", "超大 JSON 结果以 application/json 交回");
    assert!(name.contains("read_range"), "name 要能看出是哪个能力的结果：{name}");

    let text = fs::read_to_string(&path).expect("blob 文件要真的写出来");
    assert!(text.len() > 1_000_000, "文件得是那份大结果（{} 字节）", text.len());
    let payload: Value = serde_json::from_str(&text).expect("blob 里是完整可读的 JSON");
    assert_eq!(payload["ok"], json!(true));
    assert_eq!(payload["tool"], json!("read_range"));
    let inner = payload["content"][0]["text"].as_str().expect("上游文本块");
    assert!(inner.ends_with("xxxxx") || inner.contains("xxxxx"), "内容要完整（含填充尾部）");
    assert_eq!(inner.len(), 1_200_000, "不能截断");
}

#[test]
fn a_result_under_the_limit_stays_inline() {
    let fx = png_fixture("small-json").with_env("FAKE_CLI_PAD_TEXT_BYTES", "200000");
    let mut app = fx.plugin_with_temp();

    let value = json_of(app.call("call", &json!({ "tool": "read_range", "arguments": {} })));

    assert_eq!(value["ok"], json!(true));
    assert!(
        !fx.temp.join("incoming").exists() || fs::read_dir(fx.temp.join("incoming")).unwrap().next().is_none(),
        "20 万字节的结果不该走 blob"
    );
}

#[test]
fn successive_blob_writes_never_overwrite_each_other() {
    let fx = png_fixture("blob-unique").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    let mut app = fx.plugin_with_temp();

    let mut paths = Vec::new();
    for _ in 0..3 {
        let (path, _, _) = blob_of(app.call("screenshot", &json!({ "path": "shot.png" })));
        paths.push(path);
    }

    let unique: std::collections::BTreeSet<_> = paths.iter().collect();
    assert_eq!(unique.len(), 3, "每次调用一个独立文件：{paths:?}");
    for path in &paths {
        assert_eq!(fs::read(path).unwrap(), one_pixel_png(), "{} 的内容被覆盖了", path.display());
    }
}

#[test]
fn an_oversized_result_without_a_temp_dir_explains_what_is_missing() {
    let fx = png_fixture("big-json-no-temp").with_env("FAKE_CLI_PAD_TEXT_BYTES", "1200000");
    let mut app = fx.plugin_with_settings_and_temp(fx.settings(), None);

    let error = error_of(app.call("call", &json!({ "tool": "read_range", "arguments": {} })));

    assert!(error.contains("read_range"), "要点出能力名：{error}");
    assert!(error.contains("SVCD_TEMP_DIR"), "要点出缺的是什么：{error}");
    assert!(error.contains("1200"), "要给出结果大小：{error}");
}

#[test]
fn a_batch_item_that_produced_a_blob_carries_its_path() {
    let fx = png_fixture("batch-blob").with_env("FAKE_CLI_PNG_TOOL", "screenshot");
    let mut app = fx.plugin_with_temp();

    let payload = json_of(app.call(
        "batch",
        &json!({
            "calls": [
                { "tool": "screenshot", "arguments": { "path": "shot.png" } },
                { "tool": "get_cell", "arguments": { "cell": "A1" } },
            ]
        }),
    ));

    assert_eq!(payload["ok"], json!(true), "{payload}");
    let blob = &payload["results"][0]["blob"];
    let path = blob["$blobPath"].as_str().expect("批里的 blob 要给出路径");
    assert_inside_incoming(Path::new(path), &fx.temp);
    assert_eq!(blob["mimeType"], json!("image/png"));
    assert_eq!(fs::read(path).unwrap(), one_pixel_png());
    assert_eq!(payload["results"][1]["ok"], json!(true));
}

#[test]
fn the_real_cli_screenshot_in_headless_mode_is_a_readable_error_not_a_crash() {
    let Some(cli) = common::bundled_real_cli() else {
        eprintln!("跳过：包内 gridcraft-cli 不在（先跑 python scripts/prepare_payload.py）");
        return;
    };
    let fx = Fixture::new("real-screenshot");
    let mut app = fx
        .plugin_with(fx.settings_for_real_cli(&cli))
        .with_temp_dir(Some(fx.temp.clone()));

    let error = error_of(app.call("screenshot", &json!({ "path": "shot.png" })));

    assert!(
        error.contains("headless") || error.contains("no UI"),
        "上游 headless 没有窗口，要把它的话原样交回：{error}"
    );
    assert!(text_of(app.call("ping", &json!({}))).contains("pong"));
    let _ = GridCraft::status;
}
