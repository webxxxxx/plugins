//! 06 票的测试：新文字里字体「编不出来的字」→ 报错并**逐字列出缺的字**
//! （不许静默替换成 `?` 或直接丢掉），整批不写盘。
//!
//! 判定口径是「编码往返」：目标 `Tj`/`TJ` 当前生效字体的编码能把每个字编成字节、
//! 且那些字节解得回同一个字。所以这里的缺字都取**该编码根本没有的码位**：
//! `α` 只在 SymbolEncoding 里，`世` / `界` 连 Adobe 字形名都没有 ——
//! StandardEncoding 与 WinAnsiEncoding 都编不出它们。

use super::*;
use crate::PdfEdit;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

/// 建一对 in/out 目录并返回 (app, read_root, write_root)。
fn setup(tag: &str) -> (PdfEdit, PathBuf, PathBuf) {
    let root = tmpdir(tag);
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    let app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");
    (app, read_root, write_root)
}

fn error_message(out: &ToolOutcome) -> String {
    match out {
        ToolOutcome::Error(e) => e.clone(),
        _ => String::new(),
    }
}

// ---------- 1. 标准 14 字体（Helvetica，无 /Encoding → StandardEncoding） ----------

#[test]
fn edit_rejects_text_the_standard14_font_cannot_encode() {
    let (mut app, read_root, write_root) = setup("glyph-std14");
    write_min_pdf(&read_root.join("a.pdf"));

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "text": "Hello α" }],
        }),
    );
    assert!(is_error(&out), "编不出来的字应报错: {}", show(&out));
    let message = error_message(&out);
    let errors = errors_of(&message);
    assert_eq!(errors.len(), 1, "只有这一条 edit 失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "属于 edits 这一组: {errors:?}");
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    let message = errors[0]["message"].as_str().expect("message").to_string();
    assert!(
        message.contains("edits[0]"),
        "message 里保留原有措辞（点名是哪一条）: {message}"
    );
    assert!(message.contains("Helvetica"), "消息应点出字体名: {message}");
    assert!(message.contains('α'), "消息应逐字列出缺的字: {message}");
    assert!(!write_root.join("a.pdf").exists(), "整批不写盘");
}

#[test]
fn edit_lists_every_missing_glyph_in_one_message() {
    let (mut app, read_root, write_root) = setup("glyph-multi");
    write_min_pdf(&read_root.join("a.pdf"));

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "text": "Hello α+世" }],
        }),
    );
    assert!(is_error(&out), "编不出来的字应报错: {}", show(&out));
    let message = error_message(&out);
    assert!(
        message.contains("α、世"),
        "两个缺字应一起列出（按出现顺序、用「、」连接）: {message}"
    );
    assert!(!write_root.join("a.pdf").exists(), "整批不写盘");
}

// ---------- 2. 窄子集字体（Differences 只登记 9 个字形） ----------

#[test]
fn edit_rejects_glyphs_missing_from_the_subset_font() {
    let (mut app, read_root, write_root) = setup("glyph-subset");
    if !corpus::write_narrow_subset_font_pdf(&read_root.join("a.pdf")) {
        eprintln!("skip edit_rejects_glyphs_missing_from_the_subset_font: 无可用系统 TrueType");
        return;
    }
    // 子集只登记了码 1..9 的九个小写字母；新文本要写 '世'/'界'，
    // 它们既不在 Differences 里、也没有哪个标准编码能给（往返校验编不出字节）。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "subset font test", "text": "subset 世界 test" }],
        }),
    );
    assert!(is_error(&out), "子集缺字应报错: {}", show(&out));
    let message = error_message(&out);
    let errors = errors_of(&message);
    assert_eq!(errors.len(), 1, "只有这一条 edit 失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "属于 edits 这一组: {errors:?}");
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    let message = errors[0]["message"].as_str().expect("message").to_string();
    assert!(
        message.contains("edits[0]"),
        "message 里保留原有措辞（点名是哪一条）: {message}"
    );
    assert!(
        message.contains("AAAAAA+Arial"),
        "消息应点出字体名（/BaseFont）: {message}"
    );
    assert!(
        message.contains("世、界"),
        "消息应逐字列出缺的字: {message}"
    );
    assert!(!write_root.join("a.pdf").exists(), "整批不写盘");
}

#[test]
fn edit_writes_subset_font_text_using_the_differences_encoding() {
    let (mut app, read_root, write_root) = setup("glyph-subset-ok");
    if !corpus::write_narrow_subset_font_pdf(&read_root.join("a.pdf")) {
        eprintln!(
            "skip edit_writes_subset_font_text_using_the_differences_encoding: 无可用系统 TrueType"
        );
        return;
    }
    // 反面对照：只用子集里登记过的字形改字，应该成功且文字真的换了
    // （说明写回走的是该字体的 Differences 编码，不是硬塞 UTF-8 或 `?`）。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "subset font test", "text": "subset test" }],
        }),
    );
    assert!(!is_error(&out), "子集里有的字形应能改: {}", show(&out));
    assert_eq!(
        extract_pdf_text(&write_root.join("a.pdf")).trim(),
        "subset test",
        "改完应能读回新文字"
    );
}
