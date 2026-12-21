//! 04 的测试：文字样式（字号 / 颜色 / 字重）。
//! 外部行为 = edit 返回 + 输出文件的 Tf / rg / 字体 BaseFont + inspect 读回的新值。

use super::*;
use crate::PdfEdit;
use serde_json::json;
use std::fs;

#[test]
fn edit_font_size_changes_tf_and_inspect_reads_new_size() {
    let root = tmpdir("fontsize");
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

    let before_text = extract_pdf_text(&read_root.join("a.pdf"));
    let before_ops = operator_names(&read_root.join("a.pdf"));
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "font_size": 18 }],
        }),
    );
    assert!(!is_error(&out), "改字号应成功: {}", show(&out));

    let out_pdf = write_root.join("a.pdf");
    assert_eq!(
        extract_pdf_text(&out_pdf),
        before_text,
        "extract_text 应不变"
    );
    assert_eq!(
        operator_names(&out_pdf),
        before_ops,
        "改字号不应改动操作序列"
    );

    // 内容流里的 Tf 字号是 18
    let tf = content_ops_of(&out_pdf)
        .into_iter()
        .find(|(op, _)| op == "Tf")
        .expect("Tf");
    assert_eq!(tf.1[1].as_float_f64().unwrap(), 18.0, "Tf 字号应为 18");

    // inspect 读到的 font_size 是新值
    let snap = inspect_any(&out_pdf);
    let lines = snap["pages"][0]["lines"].as_array().expect("lines");
    let hello = lines
        .iter()
        .find(|l| l["text"] == "Hello")
        .expect("Hello 行");
    assert_eq!(
        hello["font_size"].as_f64(),
        Some(18.0),
        "inspect 的 font_size 应为 18"
    );
}

#[test]
fn edit_color_wraps_target_line_with_rg() {
    let root = tmpdir("color");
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

    // `#ff8000` → (1, 128/255, 0)
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "color": "#ff8000" }],
        }),
    );
    assert!(!is_error(&out), "改颜色（#rrggbb）应成功: {}", show(&out));

    let out_pdf = write_root.join("a.pdf");
    assert_eq!(extract_pdf_text(&out_pdf), "Hello\n", "extract_text 应不变");

    let ops = content_ops_of(&out_pdf);
    let names: Vec<&str> = ops.iter().map(|(op, _)| op.as_str()).collect();
    // 目标 Tj 前是 q + rg，后是 Q
    let tj = names.iter().position(|n| *n == "Tj").expect("Tj");
    assert_eq!(
        &names[tj - 2..tj],
        &["q", "rg"],
        "Tj 前应是 q + rg: {names:?}"
    );
    assert_eq!(names[tj + 1], "Q", "Tj 后应是 Q: {names:?}");
    let rg = &ops[tj - 1].1;
    assert_eq!(rg.len(), 3);
    assert!((rg[0].as_float_f64().unwrap() - 1.0).abs() < 1e-6);
    assert!((rg[1].as_float_f64().unwrap() - 128.0 / 255.0).abs() < 1e-4);
    assert!((rg[2].as_float_f64().unwrap() - 0.0).abs() < 1e-6);

    // 再用 [r,g,b] 数组形式来一次（覆盖写）
    let out2 = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "out": write_root.join("b.pdf").to_string_lossy(),
            "edits": [{ "find": "Hello", "color": [0.0, 0.5, 1.0] }],
        }),
    );
    assert!(!is_error(&out2), "改颜色（[r,g,b]）应成功: {}", show(&out2));
    let ops_b = content_ops_of(&write_root.join("b.pdf"));
    let rg_b = ops_b.iter().find(|(op, _)| op == "rg").expect("rg");
    assert!((rg_b.1[0].as_float_f64().unwrap() - 0.0).abs() < 1e-6);
    assert!((rg_b.1[1].as_float_f64().unwrap() - 0.5).abs() < 1e-6);
    assert!((rg_b.1[2].as_float_f64().unwrap() - 1.0).abs() < 1e-6);
}

#[test]
fn edit_weight_bold_switches_basefont() {
    let root = tmpdir("weight");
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

    let before_ops = operator_names(&read_root.join("a.pdf"));
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "weight": "bold" }],
        }),
    );
    assert!(!is_error(&out), "改字重应成功: {}", show(&out));

    let out_pdf = write_root.join("a.pdf");
    assert_eq!(
        first_font_basefont(&out_pdf),
        "Helvetica-Bold",
        "BaseFont 应换成 Helvetica-Bold"
    );
    assert_eq!(
        operator_names(&out_pdf),
        before_ops,
        "改字重不应改动操作序列"
    );
    assert_eq!(extract_pdf_text(&out_pdf), "Hello\n", "extract_text 应不变");

    // inspect 的 font 字段反映新字体
    let snap = inspect_any(&out_pdf);
    let lines = snap["pages"][0]["lines"].as_array().expect("lines");
    let hello = lines
        .iter()
        .find(|l| l["text"] == "Hello")
        .expect("Hello 行");
    assert!(
        hello["font"]
            .as_str()
            .unwrap_or_default()
            .contains("Helvetica-Bold"),
        "inspect 的 font 应是 Helvetica-Bold，实际 {}",
        hello["font"]
    );
}

#[test]
fn edit_weight_rejects_non_standard14_font() {
    let root = tmpdir("weightbad");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_pdf_with_basefont(&read_root.join("a.pdf"), "Arial");

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "weight": "bold" }],
        }),
    );
    assert!(is_error(&out), "非标准 14 字体改字重应报错: {}", show(&out));
    let message = match &out {
        ToolOutcome::Error(e) => e.clone(),
        _ => panic!("expected Error, got {}", show(&out)),
    };
    let errors = errors_of(&message);
    assert_eq!(errors.len(), 1, "只有这一条失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "属于 edits 这一组: {errors:?}");
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    assert!(
        errors[0]["message"]
            .as_str()
            .expect("message")
            .contains("字重只支持标准 14 字体"),
        "message 应说清是字重做不了: {errors:?}"
    );
    assert!(!write_root.join("a.pdf").exists(), "整批不写盘");
}

#[test]
fn edit_style_rejects_bad_arguments() {
    let root = tmpdir("styleargs");
    let read_root = root.join("in");
    fs::create_dir_all(&read_root).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));
    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
    })))
    .expect("config");
    let out_path = root.join("x.pdf").to_string_lossy().to_string();

    // 没 text 也没样式字段
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello" }],
        }),
    );
    assert!(is_error(&out), "空 edit 应报错: {}", show(&out));

    // weight 只收 bold
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "weight": "light" }],
        }),
    );
    assert!(is_error(&out), "weight=light 应报错: {}", show(&out));

    // color 非法
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "color": "#zzzzzz" }],
        }),
    );
    assert!(is_error(&out), "非法 color 应报错: {}", show(&out));

    // font_size 非正
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "font_size": -1 }],
        }),
    );
    assert!(is_error(&out), "负 font_size 应报错: {}", show(&out));
}

#[test]
fn edit_style_missing_target_writes_nothing() {
    let root = tmpdir("stylenotfound");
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

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "查无此文", "font_size": 18 }],
        }),
    );
    assert!(is_error(&out), "找不到目标应报错: {}", show(&out));
    assert!(!write_root.join("a.pdf").exists(), "整批不写盘");
}

#[test]
fn edit_text_and_style_in_one_edit() {
    let root = tmpdir("textstyle");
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

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "text": "Salut", "font_size": 18, "color": "#000000" }],
        }),
    );
    assert!(!is_error(&out), "内容+样式应成功: {}", show(&out));

    let out_pdf = write_root.join("a.pdf");
    let text = extract_pdf_text(&out_pdf);
    assert!(
        text.contains("Salut") && !text.contains("Hello"),
        "内容应改写: {text:?}"
    );
    let snap = inspect_any(&out_pdf);
    let lines = snap["pages"][0]["lines"].as_array().expect("lines");
    let line = lines
        .iter()
        .find(|l| l["text"] == "Salut")
        .expect("Salut 行");
    assert_eq!(line["font_size"].as_f64(), Some(18.0), "font_size 应为 18");
}
