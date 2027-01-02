//! 大结果与 blob 交回（票 4 验收点）。
//!
//! Seam: `deckcraft::blob`（PNG 解码 / 写 `<temp>/incoming/` / 900 KiB 内联上限）+
//! 替身 CLI 摆出的超大结果与图像内容块。
//!
//! 规则：图像内容块解码成 PNG 写 `<temp>/incoming/`，超过 900 KiB 的 JSON 同样改写成
//! `<temp>/incoming/<tool>-result.json`，两者都按 `$blobPath` 交回（不撞 1 MiB 控制帧）；
//! 解码失败或 temp 不可写要报出目录与原因。

mod common;

use common::{bridge_call, Fixture};
use deckcraft::blob::{png_from_reply, write_blob, MAX_INLINE_RESULT_BYTES};
use deckcraft::temp::incoming_dir;
use serde_json::json;
use webxui_app_runtime::ToolOutcome;

/// 1x1 透明 PNG 的 base64（开头是 PNG 魔数）。
const PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

#[test]
fn an_image_content_block_decodes_to_png_bytes() {
    let reply = json!({
        "content": [{ "type": "image", "data": PNG_BASE64, "mimeType": "image/png" }],
        "isError": false,
    });

    let png = png_from_reply("render_slide", &reply).expect("图像块应当解出来");

    assert_eq!(&png.bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(png.mime_type, "image/png");
    assert_eq!(png.name, "render_slide.png", "文件名跟着工具名走");
}

#[test]
fn the_same_base64_in_a_text_block_is_accepted_too() {
    let reply = json!({
        "content": [{ "type": "text", "text": PNG_BASE64 }],
        "isError": false,
    });

    let png = png_from_reply("screenshot", &reply).expect("文本块里的 PNG base64 也要接住");

    assert_eq!(&png.bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(png.name, "screenshot.png");
}

#[test]
fn a_pointer_to_a_png_on_disk_is_read_back() {
    let fx = Fixture::new("blob-pointer");
    let png_path = fx.write.join("slide.png");
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(PNG_BASE64)
        .unwrap();
    std::fs::write(&png_path, &bytes).unwrap();
    let reply = json!({
        "content": [{
            "type": "text",
            "text": json!({ "path": png_path.display().to_string(), "bytes": bytes.len() }).to_string(),
        }],
        "isError": false,
    });

    let png = png_from_reply("render_slide", &reply).expect("路径指针要读回来");

    assert_eq!(&png.bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(png.name, "slide.png");
}

#[test]
fn a_reply_without_any_decodable_png_says_which_blocks_it_saw() {
    let reply = json!({
        "content": [{ "type": "text", "text": "{\"ok\": true}" }],
        "isError": false,
    });

    let error = png_from_reply("render_slide", &reply).expect_err("没有 PNG 必须报错");

    assert!(error.contains("PNG"), "{error}");
    assert!(error.contains("text"), "要列出看到的内容块类型：{error}");
}

#[test]
fn a_bad_base64_payload_is_reported_not_silently_accepted() {
    let reply = json!({
        "content": [{ "type": "image", "data": "!!!not base64!!!", "mimeType": "image/png" }],
        "isError": false,
    });

    let error = png_from_reply("screenshot", &reply).expect_err("非法 base64 必须报错");

    assert!(error.contains("base64"), "{error}");
}

#[test]
fn bytes_that_are_not_png_are_refused_with_the_leading_hex() {
    use base64::Engine;
    let junk = base64::engine::general_purpose::STANDARD.encode(b"hello world");
    let reply = json!({
        "content": [{ "type": "image", "data": junk, "mimeType": "image/png" }],
        "isError": false,
    });

    let error = png_from_reply("screenshot", &reply).expect_err("不是 PNG 必须报错");

    assert!(error.contains("不是 PNG"), "{error}");
    assert!(error.contains("68 65 6c 6c"), "要给出前几个字节的十六进制：{error}");
}

#[test]
fn writing_a_blob_lands_in_the_host_temp_incoming_directory() {
    let fx = Fixture::new("blob-write");

    let outcome = write_blob(Some(&fx.temp), "slide.png", "image/png", b"\x89PNG\r\n\x1a\n-demo")
        .unwrap_or_else(|error| panic!("temp 可写时应当成功，却报错：{error}"));

    let blob_path = describe_blob(outcome);
    let (path, name, mime_type) = blob_path;
    assert!(path.is_file(), "blob 文件要真的落盘：{}", path.display());
    assert!(
        path.starts_with(fx.temp.join("incoming")),
        "blob 要落在宿主 temp 的 incoming/ 下：{}",
        path.display()
    );
    assert!(name.ends_with(".png"), "{name}");
    assert_eq!(mime_type, "image/png");
    assert_eq!(std::fs::read(&path).unwrap(), b"\x89PNG\r\n\x1a\n-demo");
}

#[test]
fn two_blobs_never_share_a_file_name() {
    let fx = Fixture::new("blob-unique");

    let first = write_blob(Some(&fx.temp), "slide.png", "image/png", b"a")
        .unwrap_or_else(|error| panic!("第一次写 blob 失败：{error}"));
    let second = write_blob(Some(&fx.temp), "slide.png", "image/png", b"b")
        .unwrap_or_else(|error| panic!("第二次写 blob 失败：{error}"));

    let left = describe_blob(first).0;
    let right = describe_blob(second).0;
    assert_ne!(left, right, "连续两次写同名 blob 不能互相覆盖");
}

#[test]
fn a_missing_temp_dir_explains_what_is_missing_and_why_it_matters() {
    let error = match write_blob(None, "slide.png", "image/png", b"x") {
        Err(text) => text,
        Ok(_) => panic!("拿不到 temp 时应当报错"),
    };

    assert!(error.contains("SVCD_TEMP_DIR"), "{error}");
    assert!(error.contains("incoming"), "{error}");
    assert!(error.contains("$blobPath"), "要说清 blob 是为什么服务的：{error}");
}

#[test]
fn an_unwritable_temp_directory_reports_the_directory_and_the_reason() {
    let fx = Fixture::new("blob-unwritable");
    // 把 temp 指向一个「文件」，建不出 incoming/ 也写不进去
    let blocked = fx.root.join("not-a-dir");
    std::fs::write(&blocked, b"x").unwrap();

    let error = write_blob(Some(&blocked), "slide.png", "image/png", b"x")
        .err()
        .expect("temp 不可写必须报错");

    assert!(error.contains("incoming"), "报错要含写入目录：{error}");
    assert!(error.contains(&blocked.display().to_string()), "报错要含那个 temp：{error}");
}

#[test]
fn the_incoming_helper_creates_the_directory_and_names_it_in_errors() {
    let fx = Fixture::new("blob-incoming");

    let dir = incoming_dir(Some(&fx.temp)).expect("incoming/ 应当建出来");

    assert_eq!(dir, fx.temp.join("incoming"));
    assert!(dir.is_dir());
    let missing = incoming_dir(None).expect_err("没有 temp 就是错");
    assert!(missing.contains("SVCD_TEMP_DIR"), "{missing}");
}

#[test]
fn the_inline_limit_stays_below_the_one_mebibyte_control_frame() {
    assert_eq!(MAX_INLINE_RESULT_BYTES, 900 * 1024);
    assert!(
        MAX_INLINE_RESULT_BYTES < 1024 * 1024,
        "内联上限要低于宿主 1 MiB 的控制帧，才留得出 JSON-RPC 信封的余量"
    );
}

#[test]
fn an_oversized_upstream_result_is_detectable_by_size_alone() {
    // 桥把上游结果原样带回；是否走 blob 由内联上限判断（票 6 的 dispatch 用它）。
    let fx = Fixture::new("blob-big")
        .with_env("FAKE_CLI_PAD_TEXT_BYTES", "1200000")
        .with_env("FAKE_CLI_PAD_TOOL", "list_commands");
    let mut bridge = fx.bridge();

    let reply = bridge_call(&mut bridge, "list_commands", json!({})).expect("上游应当回复");

    let text = reply.result["content"][0]["text"].as_str().expect("文本块");
    assert!(
        text.len() > MAX_INLINE_RESULT_BYTES,
        "垫出来的结果 {} 字节应当超过内联上限 {}",
        text.len(),
        MAX_INLINE_RESULT_BYTES
    );

    // 超过上限时的落盘路径：写 <temp>/incoming/<tool>-result.json
    let outcome = write_blob(
        Some(&fx.temp),
        "list_commands-result.json",
        "application/json",
        text.as_bytes(),
    )
    .unwrap_or_else(|error| panic!("大结果应当能写成 blob，却报错：{error}"));
    let (path, name, _) = describe_blob(outcome);
    assert!(path.starts_with(fx.temp.join("incoming")));
    assert!(path.is_file());
    assert!(
        name.starts_with("list_commands-result.json"),
        "文件名要带工具名：{name}"
    );
}

/// `ToolOutcome` 不带 `Debug`，把 blob 分支拆成元组方便断言。
fn describe_blob(outcome: ToolOutcome) -> (std::path::PathBuf, String, String) {
    match outcome {
        ToolOutcome::Blob { path, name, mime_type } => (path, name, mime_type),
        ToolOutcome::Text(text) => panic!("期望 blob 交回，却拿到文本（{} 字节）", text.len()),
        ToolOutcome::Error(text) => panic!("期望 blob 交回，却拿到错误：{text}"),
    }
}
