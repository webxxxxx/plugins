//! 票 06：`edit` 的 `errors[]` 是结构化对象 —— `{message, kind, index, id?}`。
//!
//! 页面靠 `kind` + `index`（外加有就给的 `id`）把失败标红到对应草稿项上，
//! 所以断言只看协议 seam：调 `edit`、读返回的 JSON，外加「整批不写盘」。

use super::*;

// ---------- 1. 一条文字改写失败：指回 edits 的那一项 ----------

#[test]
fn edit_error_for_a_text_edit_carries_kind_edits_and_the_item_index() {
    let (mut app, read_root, write_root) = setup("errors-edits");
    write_two_line_pdf(&read_root.join("a.pdf"));

    // 第 1 条（下标 0）能改、第 2 条（下标 1）找不到目标 → 只有一条错误，指回 edits[1]。
    let err = run_edit_err(
        &mut app,
        json!({
            "path": "a.pdf",
            "edits": [
                { "find": "Hello", "text": "Salut" },
                { "find": "不存在的文字", "text": "X" }
            ],
        }),
    );
    let e = only_error(&err, "edits", 1);
    assert_eq!(
        sorted_keys(&e),
        vec!["index", "kind", "message"],
        "按 find 定位没有点 id，就不该编一个出来: {e}"
    );
    assert!(
        message_of(&e).contains("找不到目标文本"),
        "message 保留原因说明: {e}"
    );
    assert!(!write_root.join("a.pdf").exists(), "整批不写盘");
}

// ---------- 2. 表单字段失败：指回 fields 的那一项，id 有就给 ----------

#[test]
fn edit_error_for_a_field_carries_kind_fields_and_the_named_id() {
    let (mut app, read_root, write_root) = setup("errors-fields");
    corpus::write_form_pdf(&read_root.join("form.pdf"));

    // 按 id 定位、id 不存在 → 指回 fields[0]，并把点名的 id 带上。
    let err = run_edit_err(
        &mut app,
        json!({
            "path": "form.pdf",
            "fields": [{ "id": "p0-f9", "value": "x" }],
        }),
    );
    let e = only_error(&err, "fields", 0);
    assert_eq!(
        sorted_keys(&e),
        vec!["id", "index", "kind", "message"],
        "{e}"
    );
    assert_eq!(e["id"], "p0-f9", "入参点了 id，就该带上: {e}");
    assert!(
        message_of(&e).contains("找不到字段"),
        "message 保留原因说明: {e}"
    );
    assert!(!write_root.join("form.pdf").exists(), "整批不写盘");

    // 按 name 定位（入参没有 id）→ 错误里也没有 id 字段。
    let err = run_edit_err(
        &mut app,
        json!({
            "path": "form.pdf",
            "fields": [{ "name": "no-such-field", "value": "x" }],
        }),
    );
    let e = only_error(&err, "fields", 0);
    assert_eq!(
        sorted_keys(&e),
        vec!["index", "kind", "message"],
        "按 name 定位没有 id，就不该有 id 字段: {e}"
    );
    assert!(
        message_of(&e).contains("no-such-field"),
        "message 保留原因说明: {e}"
    );
}

// ---------- 3. 图片失败：指回 images 的那一项 ----------

#[test]
fn edit_error_for_an_image_carries_kind_images_and_the_named_id() {
    let (mut app, read_root, write_root) = setup("errors-images");
    corpus::write_image_pdf(&read_root.join("image.pdf"));
    write_png(&read_root.join("logo.png"), 4, 4);

    // 换一张不存在的图片 id（源图本身能解码，失败发生在定位目标那张图时）。
    let err = run_edit_err(
        &mut app,
        json!({
            "path": "image.pdf",
            "images": [{ "id": "p0-i9", "path": "logo.png" }],
        }),
    );
    let e = only_error(&err, "images", 0);
    assert_eq!(
        sorted_keys(&e),
        vec!["id", "index", "kind", "message"],
        "{e}"
    );
    assert_eq!(e["id"], "p0-i9", "入参点了 id，就该带上: {e}");
    assert!(
        message_of(&e).contains("p0-i9"),
        "message 保留原有原因说明（点出找不到的图片 id）: {e}"
    );
    assert!(!write_root.join("image.pdf").exists(), "整批不写盘");

    // 只给 bbox 新增（入参没有 id）→ 错误里也没有 id 字段。
    let err = run_edit_err(
        &mut app,
        json!({
            "path": "image.pdf",
            "images": [{ "path": "no-such-file.png", "bbox": [10, 10, 50, 50] }],
        }),
    );
    let e = only_error(&err, "images", 0);
    assert_eq!(
        sorted_keys(&e),
        vec!["index", "kind", "message"],
        "只给 bbox 新增没有 id，就不该有 id 字段: {e}"
    );
}

// ---------- 4. 三组一起失败：每条各归各的 kind / index，仍整批不写盘 ----------

#[test]
fn edit_mixed_batch_reports_one_structured_error_per_failing_item() {
    let (mut app, read_root, write_root) = setup("errors-mixed");
    corpus::write_form_pdf(&read_root.join("form.pdf"));

    let err = run_edit_err(
        &mut app,
        json!({
            "path": "form.pdf",
            // 每组各给两条，两条都失败 → 下标 0 与 1 都要对上。
            "edits": [
                { "find": "不存在的文字", "text": "X" },
                { "id": "p0-t99", "text": "Y" }
            ],
            "fields": [
                { "id": "p0-f9", "value": "x" },
                { "name": "no-such-field", "value": true }
            ],
            "images": [
                { "id": "p0-i0", "path": "no-such-file.png" },
                { "path": "no-such-file.png", "bbox": [10, 10, 50, 50] }
            ],
        }),
    );
    let errors = errors_of(&err);
    let shape: Vec<(String, u64, Option<String>)> = errors
        .iter()
        .map(|e| {
            (
                e["kind"].as_str().expect("kind 是字符串").to_string(),
                e["index"].as_u64().expect("index 是 0 起整数"),
                e.get("id").and_then(Value::as_str).map(str::to_string),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            ("edits".to_string(), 0, None),
            ("edits".to_string(), 1, Some("p0-t99".to_string())),
            ("fields".to_string(), 0, Some("p0-f9".to_string())),
            ("fields".to_string(), 1, None),
            ("images".to_string(), 0, Some("p0-i0".to_string())),
            ("images".to_string(), 1, None),
        ],
        "每条错误都要对上它那一组的入参项: {errors:?}"
    );
    for e in &errors {
        assert!(!message_of(e).is_empty(), "每条错误都要有原因说明: {e}");
    }
    assert!(!write_root.join("form.pdf").exists(), "整批不写盘");
}
