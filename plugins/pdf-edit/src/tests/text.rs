//! 03 的测试：文字内容改写（lopdf 原地改 Tj/TJ）。
//! 外部行为 = edit 返回 + 输出文件的 extract_text / 内容流操作序列。

use super::*;
use crate::PdfEdit;
use serde_json::json;
use std::fs;

#[test]
fn edit_by_id_rewrites_line_content() {
    let root = tmpdir("byid");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    // 从 inspect 快照里拿「Hello」那一行的 id。
    let snap = inspect_value(&mut app, "a.pdf");
    let lines = snap["pages"][0]["lines"].as_array().expect("lines");
    let hello = lines
        .iter()
        .find(|l| l["text"] == "Hello")
        .expect("inspect 应列出 Hello 行");
    let id = hello["id"].as_str().expect("id").to_string();

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "id": id, "text": "Salut" }],
        }),
    );
    assert!(!is_error(&out), "按 id 改字应成功: {}", show(&out));

    let text = extract_pdf_text(&write_root.join("a.pdf"));
    assert!(text.contains("Salut"), "应写入新文字: {text:?}");
    assert!(!text.contains("Hello"), "旧文字应被替换掉: {text:?}");
}

#[test]
fn edit_by_find_rewrites_line_content() {
    let root = tmpdir("byfind");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_two_line_pdf(&read_root.join("a.pdf"));

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "World", "text": "Monde" }],
        }),
    );
    assert!(!is_error(&out), "按 find 改字应成功: {}", show(&out));

    let text = extract_pdf_text(&write_root.join("a.pdf"));
    assert!(text.contains("Monde"), "应写入新文字: {text:?}");
    assert!(!text.contains("World"), "旧文字应被替换掉: {text:?}");
}

#[test]
fn edit_extract_text_diff_only_at_edited_line() {
    let root = tmpdir("diff");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_two_line_pdf(&read_root.join("a.pdf"));

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    let before = extract_pdf_text(&read_root.join("a.pdf"));
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "text": "Salut" }],
        }),
    );
    assert!(!is_error(&out), "改字应成功: {}", show(&out));
    let after = extract_pdf_text(&write_root.join("a.pdf"));

    // 可复用断言：改前/改后只有被改的那一行不同（第 1 行，0 起索引 0）。
    super::acceptance::assert_only_edited_line_changed(&before, &after, 0, "Salut");
    assert!(after.contains("World"), "没改的那一行保持原样: {after:?}");
}

#[test]
fn edit_unfound_target_writes_nothing_and_returns_errors() {
    let root = tmpdir("notfound");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_two_line_pdf(&read_root.join("a.pdf"));

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [
                { "find": "Hello", "text": "Salut" },
                { "find": "不存在的文字", "text": "X" }
            ],
        }),
    );
    assert!(is_error(&out), "找不到目标应报错: {}", show(&out));
    let message = match &out {
        ToolOutcome::Error(e) => e.clone(),
        _ => panic!("expected Error, got {}", show(&out)),
    };
    let errors = errors_of(&message);
    assert_eq!(errors.len(), 1, "只有第 2 条失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "属于 edits 这一组: {errors:?}");
    assert_eq!(errors[0]["index"], 1, "下标指向 edits[1]: {errors:?}");
    assert!(
        errors[0]["message"]
            .as_str()
            .expect("message 是字符串")
            .contains("找不到目标文本"),
        "message 保留原因说明: {errors:?}"
    );
    assert!(
        !write_root.join("a.pdf").exists(),
        "整批不写盘：输出文件不应存在"
    );
}

#[test]
fn edit_rejects_malformed_edits() {
    let root = tmpdir("badedit");
    let read_root = root.join("in");
    fs::create_dir_all(&read_root).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));
    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "out": root.join("x.pdf").to_string_lossy(),
            "edits": [{ "text": "只有新内容" }],
        }),
    );
    assert!(is_error(&out), "缺 id/find 应报错: {}", show(&out));
}

#[test]
fn edit_keeps_content_stream_operator_structure() {
    let root = tmpdir("ops");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_two_line_pdf(&read_root.join("a.pdf"));

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    fn operators_of(path: &std::path::Path) -> Vec<String> {
        let doc = lopdf::Document::load(path).expect("load");
        let page_id = *doc.get_pages().values().next().expect("page");
        let data = doc.get_page_content(page_id);
        let content = lopdf::content::Content::decode(&data).expect("decode content");
        content
            .operations
            .iter()
            .map(|o| o.operator.clone())
            .collect()
    }
    let before = operators_of(&read_root.join("a.pdf"));
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "text": "Salut" }],
        }),
    );
    assert!(!is_error(&out), "改字应成功: {}", show(&out));
    let after = operators_of(&write_root.join("a.pdf"));
    assert_eq!(before, after, "原地改 Tj 不应改动内容流的操作序列");
}

#[test]
fn edit_rewrites_text_inside_a_tj_array() {
    let root = tmpdir("tj");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_tj_pdf(&read_root.join("a.pdf"));
    let before_ops = operator_names(&read_root.join("a.pdf"));

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "text": "Salut" }],
        }),
    );
    assert!(!is_error(&out), "改 TJ 里的文字应成功: {}", show(&out));

    let out_pdf = write_root.join("a.pdf");
    assert_eq!(
        operator_names(&out_pdf),
        before_ops,
        "改 TJ 不应改动操作序列"
    );
    assert_eq!(
        extract_pdf_text(&out_pdf).trim(),
        "Salut",
        "读回来应是新文本"
    );

    // 整段新文字落进第一个字符串槽，后面的字符串槽清空，字距数字原样留着。
    let ops = content_ops_of(&out_pdf);
    let (_, operands) = ops
        .iter()
        .find(|(operator, _)| operator == "TJ")
        .expect("应还是一个 TJ 操作");
    let items = operands[0].as_array().expect("TJ 的操作数是数组");
    assert_eq!(
        items[0],
        lopdf::Object::string_literal("Salut"),
        "第一槽放整段新文字"
    );
    assert_eq!(items[1], lopdf::Object::Integer(-20), "字距调整要留着");
    assert_eq!(
        items[2],
        lopdf::Object::string_literal(""),
        "其余字符串槽清空"
    );
}
