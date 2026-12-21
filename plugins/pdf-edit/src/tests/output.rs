//! 票 03：`edit` 的 `output: "file" | "blob"` —— blob 模式把结果作为 `$blob` 交回调用方。
//!
//! 只走外部接口：调 `edit` 看 `ToolOutcome`（Blob 的落盘文件 / Error 的消息）与输出 PDF 内容。

use super::*;
use crate::PdfEdit;
use serde_json::json;

/// read_root + write_root + temp（blob 落盘用）。
fn output_app(tag: &str) -> (PdfEdit, PathBuf, PathBuf, PathBuf) {
    let root = tmpdir(tag);
    let read_root = root.join("in");
    let write_root = root.join("out");
    let temp = root.join("temp");
    for d in [&read_root, &write_root, &temp] {
        fs::create_dir_all(d).unwrap();
    }
    write_min_pdf(&read_root.join("a.pdf"));
    let app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config")
    .with_temp_dir(&temp);
    (app, read_root, write_root, temp)
}

fn blob_path(out: &ToolOutcome) -> PathBuf {
    match out {
        ToolOutcome::Blob { path, .. } => path.clone(),
        other => panic!("expected Blob, got {}", show(other)),
    }
}

fn error_text(out: &ToolOutcome) -> String {
    match out {
        ToolOutcome::Error(e) => e.clone(),
        other => panic!("expected Error, got {}", show(other)),
    }
}

#[test]
fn edit_blob_output_returns_the_edited_pdf_as_a_blob() {
    let (mut app, _read_root, _write_root, temp) = output_app("output-blob");
    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "output": "blob",
            "edits": [{ "find": "Hello", "text": "Hallo" }],
        }),
    );
    let path = blob_path(&out);
    assert!(
        path.starts_with(temp.join("incoming")),
        "blob 应落在 <temp>/incoming 下: {}",
        path.display()
    );
    let bytes = fs::read(&path).expect("读 PDF");
    assert!(
        bytes.starts_with(b"%PDF"),
        "应是 PDF（魔数），实际开头 {:?}",
        &bytes[..4.min(bytes.len())]
    );
    assert_eq!(
        extract_pdf_text(&path).trim(),
        "Hallo",
        "blob 里应是改过的内容"
    );
}

#[test]
fn edit_blob_output_matches_what_file_mode_writes() {
    let (mut app, _read_root, write_root, _temp) = output_app("output-same");
    let edits = json!([{ "find": "Hello", "text": "Hallo" }]);

    let to_file = app.call(
        "edit",
        &json!({ "path": "a.pdf", "out": "by-file.pdf", "edits": edits }),
    );
    assert!(!is_error(&to_file), "file 模式应成功: {}", show(&to_file));

    let to_blob = app.call(
        "edit",
        &json!({ "path": "a.pdf", "output": "blob", "edits": edits }),
    );
    let blob = blob_path(&to_blob);

    let from_file = extract_pdf_text(&write_root.join("by-file.pdf"));
    let from_blob = extract_pdf_text(&blob);
    assert_eq!(
        from_file.trim(),
        from_blob.trim(),
        "两种 output 对同一次改动写出的内容应一致"
    );
}

#[test]
fn edit_blob_output_also_covers_the_plain_copy_branch() {
    let (mut app, _read_root, _write_root, temp) = output_app("output-blob-copy");
    // 没有任何 edits/fields/images：走「原样另存」那条分支。
    let out = app.call("edit", &json!({ "path": "a.pdf", "output": "blob" }));
    let path = blob_path(&out);
    assert!(path.starts_with(temp.join("incoming")));
    assert_eq!(
        extract_pdf_text(&path).trim(),
        "Hello",
        "原样另存的 blob 内容应与输入一致"
    );
}

#[test]
fn edit_blob_output_rejects_out_and_overwrite() {
    let (mut app, _read_root, _write_root, _temp) = output_app("output-mutex");

    let with_out = app.call(
        "edit",
        &json!({ "path": "a.pdf", "output": "blob", "out": "x.pdf" }),
    );
    assert!(
        is_error(&with_out),
        "blob + out 应报错: {}",
        show(&with_out)
    );
    let msg = error_text(&with_out);
    assert!(
        msg.contains("互斥") && msg.contains("out"),
        "错误应说清互斥的是 out: {msg}"
    );

    let with_overwrite = app.call(
        "edit",
        &json!({ "path": "a.pdf", "output": "blob", "overwrite": true }),
    );
    assert!(
        is_error(&with_overwrite),
        "blob + overwrite 应报错: {}",
        show(&with_overwrite)
    );
    let msg = error_text(&with_overwrite);
    assert!(
        msg.contains("互斥") && msg.contains("overwrite"),
        "错误应说清互斥的是 overwrite: {msg}"
    );

    // 两个一起给时，消息要把两个都点出来（别只提第一个）。
    let both = app.call(
        "edit",
        &json!({ "path": "a.pdf", "output": "blob", "out": "x.pdf", "overwrite": true }),
    );
    let msg = error_text(&both);
    assert!(
        msg.contains("out") && msg.contains("overwrite"),
        "两个都给了就该两个都提: {msg}"
    );

    // `out: null` 等于没给（放行）；`overwrite: false` 也是「给了」（报错）——这条口径钉住。
    let null_out = app.call(
        "edit",
        &json!({ "path": "a.pdf", "output": "blob", "out": null }),
    );
    assert!(
        matches!(null_out, ToolOutcome::Blob { .. }),
        "out: null 等于没给: {}",
        show(&null_out)
    );
    let false_overwrite = app.call(
        "edit",
        &json!({ "path": "a.pdf", "output": "blob", "overwrite": false }),
    );
    assert!(
        is_error(&false_overwrite),
        "overwrite: false 也算给了 overwrite: {}",
        show(&false_overwrite)
    );
}

#[test]
fn edit_blob_output_keeps_the_source_file_name() {
    let (mut app, read_root, _write_root, _temp) = output_app("output-blob-name");
    write_min_pdf(&read_root.join("report.pdf"));
    let out = app.call("edit", &json!({ "path": "report.pdf", "output": "blob" }));
    match out {
        ToolOutcome::Blob { name, .. } => {
            assert_eq!(name, "report.pdf", "结果名沿用输入 PDF 的文件名")
        }
        other => panic!("expected Blob, got {}", show(&other)),
    }
}

#[test]
fn edit_output_defaults_to_file_and_rejects_unknown_values() {
    let (mut app, _read_root, write_root, _temp) = output_app("output-args");

    // 缺省 = file（老调用方行为不变）。
    let default_out = app.call("edit", &json!({ "path": "a.pdf" }));
    assert!(!is_error(&default_out), "{}", show(&default_out));
    assert!(write_root.join("a.pdf").exists(), "缺省应写到 write_root");

    // 显式 file 也行。
    let explicit = app.call(
        "edit",
        &json!({ "path": "a.pdf", "out": "explicit.pdf", "output": "file" }),
    );
    assert!(!is_error(&explicit), "{}", show(&explicit));
    assert!(write_root.join("explicit.pdf").exists());

    for bad in [json!("pdf"), json!("BLOB"), json!(1)] {
        let out = app.call(
            "edit",
            &json!({ "path": "a.pdf", "out": "nope.pdf", "output": bad }),
        );
        assert!(is_error(&out), "output={bad} 应报错: {}", show(&out));
        assert!(
            error_text(&out).contains("output 只能是"),
            "应说清 output 的取值: {}",
            error_text(&out)
        );
    }
    assert!(
        !write_root.join("nope.pdf").exists(),
        "output 非法时不该写盘"
    );
}

// ---------- 票 11：inspect 回显 write_root（页面靠它判断「另存」有没有边界） ----------

#[test]
fn inspect_echoes_write_root_so_the_page_knows_whether_save_as_is_bounded() {
    // 配了 write_root → 回显那个路径。
    let (mut app, _read_root, write_root, _temp) = output_app("write-root-echo");
    let out = app.call("inspect", &json!({ "path": "a.pdf" }));
    assert!(!is_error(&out), "{}", show(&out));
    let snap: serde_json::Value = serde_json::from_str(&text_of(&out)).expect("inspect JSON");
    assert_eq!(
        snap["write_root"],
        serde_json::Value::String(write_root.to_string_lossy().to_string()),
        "配了 write_root 就回显它（页面靠它判断另存的边界）"
    );

    // 没配 write_root → null（页面顶部据此提示「另存可写到任意路径」）。
    let root = tmpdir("write-root-none");
    let path = root.join("a.pdf");
    write_min_pdf(&path);
    let mut free = PdfEdit::from_config(None).expect("config");
    let out = free.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(!is_error(&out), "{}", show(&out));
    let snap: serde_json::Value = serde_json::from_str(&text_of(&out)).expect("inspect JSON");
    assert_eq!(
        snap["write_root"],
        serde_json::Value::Null,
        "未配置 write_root 回 null，不拿空串冒充"
    );
}
