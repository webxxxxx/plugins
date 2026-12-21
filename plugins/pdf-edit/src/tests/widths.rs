//! 字体度量：`/Widths` 要按**字体编码给出的字符码**查表，不能按 Unicode 码位查。
//!
//! 子集 / `/Differences` 字体（`/FirstChar 1`、码 1..9）是厂商常态：按码位查 `'a'`=97
//! 必然越界，全部落到 500 的兜底宽度，真实字宽就丢了。
//!
//! 外部行为：`line_width` 的「放得下 / 放不下」边界直接暴露量出来的宽度。
//! 这里的 fixture 每个 /Widths 值都是 1000（不是 500 兜底），所以：
//! 6 个字符 × 12pt = 72pt（真值） vs 36pt（500 兜底）—— 行宽 40pt 只有真值会超宽。

use super::*;
use crate::PdfEdit;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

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

/// 1 页 1 行 `abcde` 的 PDF：字体是 `/FirstChar 1` + 自建 `/Differences`（码 1..6 → a..f）、
/// `/Widths` 全是 1000（真实字宽，不是 500 兜底）。没有 `/FontFile2`、没有 `/ToUnicode`，
/// 所以度量来源只可能是 `/Widths` 那一级。
fn write_differences_font_pdf(path: &Path) {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Document, Object, Stream};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let glyphs = ["a", "b", "c", "d", "e", "f"];
    let mut differences: Vec<Object> = vec![1i64.into()];
    differences.extend(
        glyphs
            .iter()
            .map(|name| Object::Name(name.as_bytes().to_vec())),
    );
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "TrueType",
        "BaseFont" => "AAAAAA+Wide1000",
        "FirstChar" => 1,
        "LastChar" => 6,
        "Widths" => vec![Object::Integer(1000); 6],
        "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => differences },
    });
    let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 720.into()]),
            // 码 1..5 = "abcde"（用十六进制串，免得控制字符进 literal 字符串）。
            Operation::new(
                "Tj",
                vec![Object::String(
                    vec![1u8, 2, 3, 4, 5],
                    lopdf::StringFormat::Hexadecimal,
                )],
            ),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save differences-font pdf");
}

#[test]
fn edit_reflow_measures_widths_by_character_code_not_unicode_codepoint() {
    let (mut app, read_root, write_root) = setup("widths-by-code");
    write_differences_font_pdf(&read_root.join("a.pdf"));

    // 新文本 6 个字符：真字宽 1000/1000 em → 6 × 12pt = 72pt；按 500 兜底只有 36pt。
    // 行宽 40pt：只有「量到真值」才会超宽、断不开（"abcdef" 不可断）→ 报错、不写盘。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "abcde", "text": "abcdef", "line_width": 40 }],
        }),
    );
    assert!(
        is_error(&out),
        "真字宽 72pt 超过 40pt 行宽，应报超宽（落到 500 兜底就会误判成 36pt）: {}",
        show(&out)
    );
    let message = error_message(&out);
    let errors = errors_of(&message);
    assert_eq!(errors.len(), 1, "只有这一条 edit 失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "属于 edits 这一组: {errors:?}");
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    let message = errors[0]["message"].as_str().expect("message").to_string();
    assert!(message.contains("超宽"), "消息应说明超宽: {message}");
    assert!(message.contains("40"), "消息应写清行宽上限 40pt: {message}");
    assert!(
        !write_root.join("a.pdf").exists(),
        "整批不写盘：输出文件不应存在"
    );
}

#[test]
fn edit_keeps_single_line_when_real_widths_fit() {
    let (mut app, read_root, write_root) = setup("widths-fit");
    write_differences_font_pdf(&read_root.join("a.pdf"));
    let before_ops = operator_names(&read_root.join("a.pdf"));

    // 同样的 72pt 真字宽，行宽给 80pt 就放得下 → 原地改（不改操作序列）、一行。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "abcde", "text": "abcdef", "line_width": 80 }],
        }),
    );
    assert!(
        !is_error(&out),
        "72pt 放得进 80pt 行宽应成功: {}",
        show(&out)
    );

    let out_pdf = write_root.join("a.pdf");
    assert_eq!(
        extract_pdf_text(&out_pdf).trim(),
        "abcdef",
        "读回来应是新文本（按该字体的 Differences 编码写回）"
    );
    assert_eq!(
        operator_names(&out_pdf),
        before_ops,
        "放得下就不该重排、不改操作序列"
    );
}
