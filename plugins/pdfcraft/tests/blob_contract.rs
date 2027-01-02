//! 大结果与图像：`render_preview` 的 PNG 与超过内联上限的 JSON 都走 `$blobPath`
//! （写到 `<temp>/incoming/`，不撞 1 MiB 控制帧）——验收 5。

mod common;

use common::{blob_of, call_of, error_of, json_of, text_of, Fixture};
use pdfcraft::blob::MAX_INLINE_RESULT_BYTES;
use pdfcraft::config::Settings;
use serde_json::json;
use webxui_app_runtime::Plugin;

#[test]
fn render_preview_comes_back_as_a_blob_under_incoming() {
    let fixture = Fixture::new("png-blob").with_env("FAKE_CLI_PNG_TOOL", "render_preview");
    let mut app = fixture.plugin();

    let (path, name, mime_type) = blob_of(call_of(&mut app, "render_preview", json!({})));

    assert!(
        path.display().to_string().contains("incoming"),
        "blob 必须落在 <temp>/incoming/ 下：{}",
        path.display()
    );
    assert!(
        path.is_file(),
        "blob 文件要真的写出来了：{}",
        path.display()
    );
    assert_eq!(name, "render_preview.png");
    assert_eq!(mime_type, "image/png");
    let bytes = std::fs::read(&path).unwrap();
    assert!(
        bytes.starts_with(&[0x89, b'P', b'N', b'G']),
        "写出来的应当是 PNG 字节（{} 字节）",
        bytes.len()
    );
}

#[test]
fn a_png_sent_as_base64_text_is_recognised_too() {
    let fixture = Fixture::new("png-text")
        .with_env("FAKE_CLI_PNG_TOOL", "render_preview")
        .with_env("FAKE_CLI_PNG_AS_TEXT", "1");
    let mut app = fixture.plugin();

    let (path, _, mime_type) = blob_of(call_of(&mut app, "render_preview", json!({})));

    assert!(path.is_file());
    assert_eq!(mime_type, "image/png");
}

#[test]
fn render_preview_takes_the_measured_arguments_and_writes_no_file_of_its_own() {
    // 实测 v0.23.2：`render_preview{doc,page,max_side}` 直接把 PNG 放在图像内容块里，
    // 既不写文件也不收 `path`（`{"path": ...}` 指针那种形状本插件也容错认，见 src/blob.rs
    // 的单测；但 pdfcraft 的 render_preview 用的是内容块）。
    let fixture = Fixture::new("png-measured-args").with_env("FAKE_CLI_PNG_TOOL", "render_preview");
    let mut app = fixture.plugin();

    let (path, name, mime_type) = blob_of(call_of(
        &mut app,
        "render_preview",
        json!({ "doc": 1, "page": 1, "max_side": 512 }),
    ));

    assert!(path.is_file());
    assert_eq!(name, "render_preview.png");
    assert_eq!(mime_type, "image/png");
    assert_eq!(fixture.upstream_calls(), vec!["render_preview"]);
    assert!(
        !fixture.write.join("preview.png").exists(),
        "render_preview 不该往写根落文件"
    );
}

#[test]
fn an_undecodable_png_reports_the_target_directory_and_the_reason() {
    let fixture = Fixture::new("png-bad")
        .with_env("FAKE_CLI_PNG_TOOL", "render_preview")
        .with_env("FAKE_CLI_PNG_BASE64", "aGVsbG8=");
    let mut app = fixture.plugin();

    let error = error_of(call_of(&mut app, "render_preview", json!({})));

    assert!(error.contains("解码失败"), "{error}");
    assert!(error.contains("不是 PNG"), "要说清为什么解不出来：{error}");
    assert!(error.contains("incoming"), "要带上本该写入的目录：{error}");
}

#[test]
fn a_non_image_reply_for_an_image_tool_says_what_it_saw() {
    let fixture = Fixture::new("png-none");
    let mut app = fixture.plugin();

    let error = error_of(call_of(&mut app, "render_preview", json!({})));

    assert!(error.contains("没有可解码的 PNG"), "{error}");
    assert!(error.contains("text"), "要点出看到的内容块类型：{error}");
}

#[test]
fn an_unwritable_temp_gives_a_readable_error_instead_of_a_silent_failure() {
    // temp 不可写（这里拿一个「文件」当 temp 目录用）：错误要含目录与原因。
    let fixture = Fixture::new("png-no-temp").with_env("FAKE_CLI_PNG_TOOL", "render_preview");
    let blocked = fixture.root.join("not-a-dir");
    std::fs::write(&blocked, b"x").unwrap();
    let mut app = fixture
        .plugin_with(fixture.settings())
        .with_temp_dir(Some(blocked.clone()));

    let error = error_of(call_of(&mut app, "render_preview", json!({})));

    assert!(
        error.contains("不可写") || error.contains("写不进"),
        "要说清是 temp 写不进去：{error}"
    );
    assert!(
        error.contains("not-a-dir"),
        "要带出那个不可写的目录：{error}"
    );
}

#[test]
fn a_json_result_over_the_inline_limit_goes_to_a_blob() {
    // 垫一个超过内联上限的文本块：只垫 text_extract 的回复。
    let fixture = Fixture::new("big-json");
    let settings = Settings {
        env: {
            let mut env = fixture.settings().env;
            env.push((
                "FAKE_CLI_PAD_TEXT_BYTES".to_string(),
                (MAX_INLINE_RESULT_BYTES + 4096).to_string(),
            ));
            env.push(("FAKE_CLI_PAD_TOOL".to_string(), "text_extract".to_string()));
            env
        },
        ..fixture.settings()
    };
    let mut app = fixture.plugin_with(settings);

    let (path, name, mime_type) = blob_of(call_of(
        &mut app,
        "text_extract",
        json!({ "path": "a.pdf" }),
    ));

    assert!(
        path.display().to_string().contains("incoming"),
        "超过内联上限的 JSON 也要写 incoming/：{}",
        path.display()
    );
    assert_eq!(name, "text_extract-result.json");
    assert_eq!(mime_type, "application/json");
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        written.len() > MAX_INLINE_RESULT_BYTES,
        "落下来的 JSON 有 {} 字节",
        written.len()
    );
    let parsed: serde_json::Value = serde_json::from_str(&written).expect("blob 里是合法 JSON");
    assert_eq!(parsed["ok"], json!(true));
    assert_eq!(parsed["tool"], json!("text_extract"));
}

#[test]
fn a_small_result_stays_inline_and_is_plain_json() {
    let fixture = Fixture::new("small-json");
    let mut app = fixture.plugin();

    let text = text_of(call_of(&mut app, "doc_inspect", json!({ "path": "a.pdf" })));
    let parsed: serde_json::Value = serde_json::from_str(&text).expect("内联结果是 JSON 文本");

    assert!(text.len() < MAX_INLINE_RESULT_BYTES);
    assert_eq!(parsed["ok"], json!(true));
}

#[test]
fn the_tools_listing_itself_stays_inline_for_a_normal_size_table() {
    let fixture = Fixture::new("tools-inline").with_env("FAKE_CLI_PAGE_SIZE", "2");
    let mut app = fixture.plugin();

    let payload = json_of(app.call("tools", &json!({})));
    assert_eq!(payload["ok"], json!(true));
    assert!(payload["count"].as_u64().unwrap() >= 16);
}
