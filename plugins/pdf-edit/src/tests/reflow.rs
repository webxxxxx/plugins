//! 05 票的测试：文字增删（`insert` / `delete`）+ 行内重排（按 `line_width` 断行）。
//! 外部行为 = edit 返回 + 输出文件的 `extract_text` 行 + 内容流操作序列。
//!
//! 行宽期望值来自 Adobe AFM：Helvetica 12pt 的 "Hello world" = 59.34pt、
//! "Hello" = 27.336pt、"world" = 28.668pt；Courier 一律 600（"Hello world" = 79.2pt）；
//! Times-Roman 12pt 的 "Hello world" = 57.66pt。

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

/// `extract_text` 的非空行（去掉首尾空白）。
fn lines_of(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
}

/// 去掉全部空白，用来比对「断行处空格差异不算」的内容。
fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn error_message(out: &ToolOutcome) -> String {
    match out {
        ToolOutcome::Error(e) => e.clone(),
        _ => String::new(),
    }
}

// ---------- 1. 插入短文本：不超宽，仍是原地改 Tj ----------

#[test]
fn edit_insert_short_text_keeps_operator_structure() {
    let (mut app, read_root, write_root) = setup("insert-short");
    write_min_pdf(&read_root.join("a.pdf"));
    let before_ops = operator_names(&read_root.join("a.pdf"));

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "insert": { "at": 5, "text": " world" } }],
        }),
    );
    assert!(!is_error(&out), "插入短文本应成功: {}", show(&out));

    let out_pdf = write_root.join("a.pdf");
    assert_eq!(
        extract_pdf_text(&out_pdf),
        "Hello world\n",
        "内容应是插入后的整行"
    );
    assert_eq!(
        operator_names(&out_pdf),
        before_ops,
        "不超宽时不应改动操作序列"
    );

    // 输出里 warnings 字段在（本票恒为空数组）。
    let v: Value = serde_json::from_str(&text_of(&out)).expect("edit JSON");
    assert_eq!(v["warnings"], json!([]), "warnings 应是空数组: {v}");
}

// ---------- 2. 删除字符 ----------

#[test]
fn edit_delete_removes_characters() {
    let (mut app, read_root, write_root) = setup("delete");
    write_min_pdf(&read_root.join("a.pdf"));
    let before_ops = operator_names(&read_root.join("a.pdf"));

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "delete": { "from": 1, "len": 3 } }],
        }),
    );
    assert!(!is_error(&out), "删除字符应成功: {}", show(&out));

    let out_pdf = write_root.join("a.pdf");
    assert_eq!(extract_pdf_text(&out_pdf), "Ho\n", "删掉 ell 后应剩 Ho");
    assert_eq!(
        operator_names(&out_pdf),
        before_ops,
        "删除不超宽也不改动操作序列"
    );
}

// ---------- 3. 插入长文本：按显式 line_width 断成多行 ----------

#[test]
fn edit_reflow_wraps_overflowing_text_at_line_width() {
    let (mut app, read_root, write_root) = setup("reflow-wrap");
    write_min_pdf(&read_root.join("a.pdf"));

    // line_width = 32pt：Helvetica 12pt 下 "Hello" = 27.336 ≤ 32，
    // 加上 " world" 后 = 59.34 > 32 → 断成 ["Hello", "world"]。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 32
            }],
        }),
    );
    assert!(!is_error(&out), "超宽应断行而不是报错: {}", show(&out));

    let text = extract_pdf_text(&write_root.join("a.pdf"));
    let lines = lines_of(&text);
    assert_eq!(lines, vec!["Hello", "world"], "应断成两行: {text:?}");
    assert_eq!(
        squash(&lines.concat()),
        squash("Hello world"),
        "按顺序拼回去应是新文本（忽略断行处空格差异）"
    );
}

// ---------- 4. 超宽且不可断的长词：报错、不写盘 ----------

#[test]
fn edit_reflow_rejects_unbreakable_overwide_word() {
    let (mut app, read_root, write_root) = setup("reflow-overwide");
    write_min_pdf(&read_root.join("a.pdf"));

    // line_width = 20pt：连 "Hello"（27.336pt）都放不下，且它不可断。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 20
            }],
        }),
    );
    assert!(is_error(&out), "断行后仍超宽应报错: {}", show(&out));
    let message = error_message(&out);
    let errors = errors_of(&message);
    assert_eq!(errors.len(), 1, "只有这一条 edit 失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "属于 edits 这一组: {errors:?}");
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    let message = errors[0]["message"].as_str().expect("message").to_string();
    assert!(message.contains("超宽"), "消息应说明超宽: {message}");
    assert!(message.contains("20"), "消息应写清行宽上限: {message}");
    assert!(
        !write_root.join("a.pdf").exists(),
        "整批不写盘：输出文件不应存在"
    );
}

// ---------- 5. 相邻行 / 相邻段落不受影响 ----------

#[test]
fn edit_reflow_leaves_adjacent_lines_untouched() {
    let (mut app, read_root, write_root) = setup("reflow-adjacent");
    write_two_line_pdf(&read_root.join("a.pdf"));

    let before = extract_pdf_text(&read_root.join("a.pdf"));

    // 默认行宽（页宽 612 − 2×72 = 468pt）下 "Hello world" 不超宽 → 只改这一行。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "insert": { "at": 5, "text": " world" } }],
        }),
    );
    assert!(!is_error(&out), "改第 1 行应成功: {}", show(&out));
    let after = extract_pdf_text(&write_root.join("a.pdf"));
    super::acceptance::assert_only_edited_line_changed(&before, &after, 0, "Hello world");
    assert!(after.contains("World"), "第 2 行保持原样: {after:?}");

    // 同一行强行断成两行时，第 2 行（另一段）仍然不动、不被拉去重排。
    let out2 = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "out": write_root.join("b.pdf").to_string_lossy(),
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 32
            }],
        }),
    );
    assert!(!is_error(&out2), "断行改第 1 行应成功: {}", show(&out2));
    let text2 = extract_pdf_text(&write_root.join("b.pdf"));
    assert_eq!(
        lines_of(&text2),
        vec!["Hello", "world", "World"],
        "只有被改的那行变两行，下一段照旧: {text2:?}"
    );
}

// ---------- 6. line_width 显式给出时按它断行（默认推导不会断） ----------

#[test]
fn edit_reflow_uses_explicit_line_width_and_default_from_page_width() {
    let (mut app, read_root, write_root) = setup("reflow-width");
    write_min_pdf(&read_root.join("a.pdf"));

    // AFM：Helvetica 12pt 的 "Hello world" = 59.34pt。
    // 59.3 → 超宽要断；59.4 → 刚好放得下，一行。
    let out_wrap = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 59.3
            }],
        }),
    );
    assert!(!is_error(&out_wrap), "59.3pt 应能断行: {}", show(&out_wrap));
    assert_eq!(
        lines_of(&extract_pdf_text(&write_root.join("a.pdf"))),
        vec!["Hello", "world"],
        "59.3pt 比 59.34pt 小，应断成两行"
    );

    let out_fit = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "out": write_root.join("b.pdf").to_string_lossy(),
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 59.4
            }],
        }),
    );
    assert!(!is_error(&out_fit), "59.4pt 应放得下: {}", show(&out_fit));
    assert_eq!(
        lines_of(&extract_pdf_text(&write_root.join("b.pdf"))),
        vec!["Hello world"],
        "59.4pt 比 59.34pt 大，应保持一行"
    );

    // 默认 line_width = 页宽 612 − 2×72 = 468：一长串词远超 468pt 时必须断行。
    let long = "word ".repeat(40);
    let out_default = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "out": write_root.join("c.pdf").to_string_lossy(),
            "edits": [{ "find": "Hello", "insert": { "at": 5, "text": long } }],
        }),
    );
    assert!(
        !is_error(&out_default),
        "默认行宽下应能断行: {}",
        show(&out_default)
    );
    let text = extract_pdf_text(&write_root.join("c.pdf"));
    let lines = lines_of(&text);
    assert!(lines.len() > 1, "默认行宽 468pt 下长文本必须断行: {text:?}");
    assert_eq!(
        squash(&lines.concat()),
        squash(&format!("Hello{long}")),
        "断行后拼回去应是新文本"
    );
}

// ---------- 7. 入参校验：三选一 / 越界 ----------

#[test]
fn edit_rejects_conflicting_and_out_of_range_insert_delete() {
    let (mut app, read_root, write_root) = setup("insert-delete-args");
    write_min_pdf(&read_root.join("a.pdf"));
    let out_path = write_root.join("x.pdf").to_string_lossy().to_string();

    // text + insert 同时给
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "text": "A", "insert": { "text": "B" } }],
        }),
    );
    assert!(is_error(&out), "text + insert 应报错: {}", show(&out));

    // text + delete 同时给
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "text": "A", "delete": { "from": 0, "len": 1 } }],
        }),
    );
    assert!(is_error(&out), "text + delete 应报错: {}", show(&out));

    // insert.at 越界（"Hello" 只有 5 个字符）
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "insert": { "at": 99, "text": "!" } }],
        }),
    );
    assert!(is_error(&out), "insert.at 越界应报错: {}", show(&out));
    let errors = errors_of(&error_message(&out));
    assert_eq!(errors[0]["kind"], "edits", "越界也进 errors[]: {errors:?}");
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    assert!(
        errors[0]["message"]
            .as_str()
            .expect("message")
            .contains("insert.at=99 越界"),
        "message 应说明越界（越界说明是原有语义）: {errors:?}"
    );

    // delete.from 越界
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "delete": { "from": 99, "len": 1 } }],
        }),
    );
    assert!(is_error(&out), "delete.from 越界应报错: {}", show(&out));

    // delete 长度越界
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "delete": { "from": 3, "len": 99 } }],
        }),
    );
    assert!(is_error(&out), "delete 长度越界应报错: {}", show(&out));

    // delete len = 0
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf", "out": out_path,
            "edits": [{ "find": "Hello", "delete": { "from": 0, "len": 0 } }],
        }),
    );
    assert!(is_error(&out), "delete.len=0 应报错: {}", show(&out));

    assert!(
        !write_root.join("x.pdf").exists(),
        "参数不合法时不应写出文件"
    );
}

// ---------- 9. reflow: false 只改内容不重排 ----------

#[test]
fn edit_reflow_false_keeps_single_line() {
    let (mut app, read_root, write_root) = setup("reflow-off");
    write_min_pdf(&read_root.join("a.pdf"));
    let before_ops = operator_names(&read_root.join("a.pdf"));

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 32,
                "reflow": false
            }],
        }),
    );
    assert!(!is_error(&out), "reflow:false 应成功: {}", show(&out));

    let out_pdf = write_root.join("a.pdf");
    assert_eq!(
        lines_of(&extract_pdf_text(&out_pdf)),
        vec!["Hello world"],
        "reflow:false 时即使超宽也不断行"
    );
    assert_eq!(operator_names(&out_pdf), before_ops, "不重排就不改操作序列");
}

// ---------- 10. CJK 字之间可以断行 ----------

#[test]
fn edit_reflow_breaks_between_cjk_characters() {
    let (mut app, read_root, write_root) = setup("reflow-cjk");
    // 简单字体只有靠自定义 /ToUnicode 才编得出 CJK 码位（corpus 里的码 1→世、2→界）；
    // 用 Helvetica 插 CJK 现在会因缺字报错（见 tests::glyph）。
    corpus::write_cjk_mapped_font_pdf(&read_root.join("a.pdf"));

    // 度量：/Widths 只给了码 1/2 的宽度，CJK 码位查不到 → 按 500/1000 em（12pt → 6pt）兜底：
    // 行宽 40pt 一行只放得下 6 个，16 个 CJK 字必须在字间断开。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "世界世界世界",
                "text": "世界世界世界世界世界世界世界世界",
                "line_width": 40
            }],
        }),
    );
    assert!(!is_error(&out), "CJK 插入应能断行: {}", show(&out));

    // 断成多行 = 多个 Tj + 换行 T*。
    let ops = operator_names(&write_root.join("a.pdf"));
    let tj = ops.iter().filter(|o| *o == "Tj").count();
    assert!(
        tj >= 3,
        "16 个 CJK 字在 40pt 行宽下应断成多行（当前 {tj} 个 Tj）: {ops:?}"
    );
    assert!(ops.iter().any(|o| o == "T*"), "换行应写成 T*: {ops:?}");
    assert_eq!(
        squash(&extract_pdf_text(&write_root.join("a.pdf"))),
        squash("世界世界世界世界世界世界世界世界"),
        "断行后拼回去应是新文本"
    );
}

// ---------- 11. 字体没有可用度量 → 降级「只改内容不重排」+ warnings ----------

#[test]
fn edit_reflow_degrades_when_font_has_no_metrics() {
    let (mut app, read_root, write_root) = setup("reflow-nometrics");
    // /BaseFont /Arial：既不是标准 14、也没有 /Widths、也没有嵌入字体程序。
    write_pdf_with_basefont(&read_root.join("a.pdf"), "Arial");

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "insert": { "at": 5, "text": " world" } }],
        }),
    );
    assert!(!is_error(&out), "没有度量不该报错，应降级: {}", show(&out));

    let v: serde_json::Value = serde_json::from_str(&text_of(&out)).expect("edit JSON");
    let warnings = v["warnings"].as_array().expect("warnings 应是数组");
    assert!(!warnings.is_empty(), "降级应给一条警告: {v}");
    let warning = warnings[0].as_str().unwrap_or_default();
    assert!(warning.contains("Arial"), "警告应点出字体名: {warning}");
    assert!(
        warning.contains("降级") && warning.contains("不重排"),
        "警告应说明已降级为只改内容不重排: {warning}"
    );

    // 内容照改：输出文件存在，文字已换成新文本（不重排 → 仍是一行）。
    let out_pdf = write_root.join("a.pdf");
    assert!(out_pdf.exists(), "降级路径仍应写出文件");
    assert_eq!(
        lines_of(&extract_pdf_text(&out_pdf)),
        vec!["Hello world"],
        "内容应已改写，且不重排"
    );
}

// ---------- 8. 度量来源：标准 14（无 /Widths）与嵌入字体 ----------

#[test]
fn edit_reflow_measures_standard14_and_embedded_fonts() {
    // 标准 14：Courier 一律 600 → "Hello world" = 11 字符 × 7.2pt = 79.2pt。
    let (mut app, read_root, write_root) = setup("reflow-courier");
    write_pdf_with_basefont(&read_root.join("a.pdf"), "Courier");
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 79.1
            }],
        }),
    );
    assert!(!is_error(&out), "Courier 应能重排: {}", show(&out));
    assert_eq!(
        lines_of(&extract_pdf_text(&write_root.join("a.pdf"))),
        vec!["Hello", "world"],
        "Courier 79.2pt > 79.1pt，应断成两行"
    );
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "out": write_root.join("b.pdf").to_string_lossy(),
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 79.3
            }],
        }),
    );
    assert!(!is_error(&out), "Courier 放得下应成功: {}", show(&out));
    assert_eq!(
        lines_of(&extract_pdf_text(&write_root.join("b.pdf"))),
        vec!["Hello world"],
        "Courier 79.2pt < 79.3pt，应保持一行"
    );

    // 标准 14 的另一支：Times-Roman 12pt 的 "Hello world" = 57.66pt。
    let (mut app, read_root, write_root) = setup("reflow-times");
    write_pdf_with_basefont(&read_root.join("a.pdf"), "Times-Roman");
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 57.6
            }],
        }),
    );
    assert!(!is_error(&out), "Times-Roman 应能重排: {}", show(&out));
    assert_eq!(
        lines_of(&extract_pdf_text(&write_root.join("a.pdf"))),
        vec!["Hello", "world"],
        "Times-Roman 57.66pt > 57.6pt，应断成两行"
    );

    // 嵌入字体（/Widths + /FontFile2）：读不到系统字体时 fixture 返回 false，跳过。
    let (mut app, read_root, write_root) = setup("reflow-embedded");
    if !corpus::write_subset_font_pdf(&read_root.join("a.pdf")) {
        eprintln!("skip embedded-font reflow: 无可用系统 TrueType");
        return;
    }
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "Embedded subset font",
                "insert": { "at": 20, "text": " and some more words here" },
                "line_width": 150
            }],
        }),
    );
    assert!(!is_error(&out), "嵌入字体应能重排: {}", show(&out));
    let text = extract_pdf_text(&write_root.join("a.pdf"));
    let lines = lines_of(&text);
    assert!(lines.len() > 1, "150pt 行宽下长句应断成多行: {text:?}");
    assert_eq!(
        squash(&lines.concat()),
        squash("Embedded subset font and some more words here"),
        "断行后拼回去应是新文本"
    );
}

// ---------- 13. 超宽触发重排 + 同条给样式 → 报错（样式定位不到，不许静默跳过） ----------

#[test]
fn edit_rejects_style_on_a_reflowed_line() {
    let (mut app, read_root, write_root) = setup("reflow-style");
    write_min_pdf(&read_root.join("a.pdf"));

    // line_width = 32pt 触发重排（"Hello world" = 59.34pt），同一条又给了 font_size：
    // 重排后这一行变成多个 Tj，样式找不到单个目标 → 整批不写盘 + errors[]，不许悄悄跳过样式。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{
                "find": "Hello",
                "insert": { "at": 5, "text": " world" },
                "line_width": 32,
                "font_size": 18
            }],
        }),
    );
    assert!(is_error(&out), "重排 + 样式同条应报错: {}", show(&out));
    let message = error_message(&out);
    let errors = errors_of(&message);
    assert_eq!(errors.len(), 1, "只有这一条 edit 失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "属于 edits 这一组: {errors:?}");
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    let message = errors[0]["message"].as_str().expect("message").to_string();
    assert!(
        message.contains("重排"),
        "消息应说明这一行被重排: {message}"
    );
    assert!(
        message.contains("样式"),
        "消息应说明样式定位不到: {message}"
    );
    assert!(message.contains("分开"), "消息应提示分开调用: {message}");
    assert!(
        !write_root.join("a.pdf").exists(),
        "整批不写盘：输出文件不应存在"
    );
}

// ---------- 12. 纯空白 text + 小 line_width：报错，不许 panic ----------

#[test]
fn edit_reflow_rejects_whitespace_only_text_instead_of_panicking() {
    let (mut app, read_root, write_root) = setup("reflow-blank");
    write_min_pdf(&read_root.join("a.pdf"));

    // line_width = 10pt：8 个空格在 Helvetica 12pt 下 = 26.7pt > 10pt → 要重排；
    // 但纯空白断不出任何一行 —— 以前 wrap_text 返回 Ok(vec![])，随后 line_ops 拿 lines[0] 直接 panic。
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "edits": [{ "find": "Hello", "text": "        ", "line_width": 10 }],
        }),
    );
    assert!(
        is_error(&out),
        "纯空白且超宽应报错而不是崩溃: {}",
        show(&out)
    );
    let message = error_message(&out);
    let errors = errors_of(&message);
    assert_eq!(errors.len(), 1, "只有这一条 edit 失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "属于 edits 这一组: {errors:?}");
    assert!(
        !write_root.join("a.pdf").exists(),
        "整批不写盘：输出文件不应存在"
    );
}
