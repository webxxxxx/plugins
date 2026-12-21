//! 02 的测试：写回边界与参数校验。
//! 只走外部接口：配置 pdf-edit（read_root / write_root / max_bytes），调 inspect / edit，
//! 看返回与输出文件。

use super::*;
use crate::PdfEdit;
use serde_json::json;
use std::fs;

#[test]
fn read_root_relative_path_is_resolved() {
    let root = tmpdir("readroot");
    write_min_pdf(&root.join("a.pdf"));
    let mut app = PdfEdit::from_config(Some(&json!({ "read_root": root.to_string_lossy() })))
        .expect("config");

    let out = app.call("inspect", &json!({ "path": "a.pdf" }));
    assert!(
        !is_error(&out),
        "read_root 相对路径应能解析: {}",
        show(&out)
    );
    assert!(text_of(&out).contains("\"page_count\":1"));
}

#[test]
fn blob_object_without_path_is_error() {
    let mut app = PdfEdit::from_config(Some(&json!({}))).expect("config");
    let out = app.call("inspect", &json!({ "path": { "$blob": "sha256:aa" } }));
    assert!(
        is_error(&out),
        "只有 $blob 没有 path 应是 error: {}",
        show(&out)
    );
    let msg = show(&out);
    assert!(
        msg.contains("path") && msg.contains("$blob"),
        "错误要说不清缺的是哪一份：{msg}"
    );
}

#[test]
fn blob_path_still_obeys_max_bytes() {
    let base = tmpdir("blob-maxbytes");
    let root = base.join("in");
    fs::create_dir_all(&root).unwrap();
    let blob = base.join("uploaded.pdf");
    write_min_pdf(&blob);

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": root.to_string_lossy(),
        "max_bytes": 1,
    })))
    .expect("config");

    let out = app.call(
        "inspect",
        &json!({ "path": { "$blob": "sha256:aa", "path": blob.to_string_lossy() } }),
    );
    assert!(
        is_error(&out),
        "blob 副本仍受 max_bytes 约束: {}",
        show(&out)
    );
    assert!(
        show(&out).contains("超过大小上限") && show(&out).contains("[too_large]"),
        "应报大小上限，并以稳定短语 [too_large] 开头（页面按短语认）: {}",
        show(&out)
    );
}

#[test]
fn blob_object_without_blob_key_is_rejected() {
    let base = tmpdir("blob-nokey");
    let outside = base.join("outside.pdf");
    write_min_pdf(&outside);
    let mut app = PdfEdit::from_config(Some(&json!({}))).expect("config");

    // 只有对象、没有 $blob：这不是宿主解析过的 blob，不许拿它绕过规则直取 path。
    let out = app.call(
        "inspect",
        &json!({ "path": { "path": outside.to_string_lossy() } }),
    );
    assert!(
        is_error(&out),
        "没有 $blob 的对象不应被当成 blob 副本: {}",
        show(&out)
    );
    assert!(
        show(&out).contains("$blob"),
        "错误应说清缺的是 $blob: {}",
        show(&out)
    );
}

#[test]
fn edit_accepts_blob_path() {
    let base = tmpdir("blob-edit");
    let read_root = base.join("in");
    let write_root = base.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    let blob = base.join("uploaded.pdf");
    write_min_pdf(&blob);

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call(
        "edit",
        &json!({
            "path": { "$blob": "sha256:aa", "path": blob.to_string_lossy() },
            "out": "saved.pdf",
        }),
    );
    assert!(!is_error(&out), "edit 应接受 blob 路径: {}", show(&out));
    assert!(
        write_root.join("saved.pdf").exists(),
        "应写到 write_root/saved.pdf"
    );
}

#[test]
fn read_root_escape_is_rejected() {
    let base = tmpdir("escape");
    let root = base.join("sub");
    fs::create_dir_all(&root).unwrap();
    let mut app = PdfEdit::from_config(Some(&json!({ "read_root": root.to_string_lossy() })))
        .expect("config");

    let out = app.call("inspect", &json!({ "path": "../escape.pdf" }));
    assert!(is_error(&out), "越界 (..) 应拒绝: {}", show(&out));
}

#[test]
fn missing_path_is_error() {
    let mut app = PdfEdit::from_config(Some(&json!({}))).expect("config");
    let out = app.call("inspect", &json!({}));
    assert!(is_error(&out), "缺 path 应是 error: {}", show(&out));
}

#[test]
fn blob_path_bypasses_read_root() {
    let base = tmpdir("blob-path");
    let root = base.join("in");
    fs::create_dir_all(&root).unwrap();
    // 宿主把上传的 blob 落在 temp 里（不在 read_root 之下），调用方拿到
    // `{"$blob": id, "path": <临时只读副本>}`。
    let blob = base.join("uploaded.pdf");
    write_min_pdf(&blob);

    let mut app = PdfEdit::from_config(Some(&json!({ "read_root": root.to_string_lossy() })))
        .expect("config");

    // 磁盘路径的老行为：跑出 read_root 照旧拒绝。
    let as_string = app.call("inspect", &json!({ "path": blob.to_string_lossy() }));
    assert!(
        is_error(&as_string),
        "越界磁盘路径仍应拒绝: {}",
        show(&as_string)
    );

    let out = app.call(
        "inspect",
        &json!({ "path": { "$blob": "sha256:aa", "path": blob.to_string_lossy() } }),
    );
    assert!(!is_error(&out), "blob 副本应绕过 read_root: {}", show(&out));
    assert!(text_of(&out).contains("\"page_count\":1"));
}

#[test]
fn oversize_file_is_rejected() {
    let root = tmpdir("maxbytes");
    write_min_pdf(&root.join("big.pdf"));
    let mut app = PdfEdit::from_config(Some(&json!({ "max_bytes": 1 }))).expect("config");

    let out = app.call(
        "inspect",
        &json!({ "path": root.join("big.pdf").to_string_lossy() }),
    );
    assert!(is_error(&out), "超过 max_bytes 应拒绝: {}", show(&out));
}

#[test]
fn edit_default_saves_under_write_root() {
    let root = tmpdir("writeroot");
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

    let out = app.call("edit", &json!({ "path": "a.pdf" }));
    assert!(!is_error(&out), "edit 应成功: {}", show(&out));
    assert!(
        write_root.join("a.pdf").exists(),
        "edit 默认另存到 write_root/a.pdf"
    );
    assert!(read_root.join("a.pdf").exists(), "原文件保留");
}

#[test]
fn edit_without_out_and_without_write_root_refuses() {
    let root = tmpdir("no-write-root-no-out");
    let read_root = root.join("in");
    fs::create_dir_all(&read_root).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call("edit", &json!({ "path": "a.pdf" }));
    let text = show(&out);
    assert!(
        is_error(&out),
        "没有 write_root 又没给 out 应当报错: {text}"
    );
    assert!(
        text.contains("write_root 未配置"),
        "错因要说清楚是缺 write_root，而不是「目标已存在」: {text}"
    );
    assert!(read_root.join("a.pdf").exists(), "源文件原样留着");
}

#[test]
fn edit_refuses_overwrite_by_default() {
    let root = tmpdir("overwrite");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));
    fs::write(write_root.join("a.pdf"), b"x").unwrap();

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call("edit", &json!({ "path": "a.pdf" }));
    assert!(
        is_error(&out),
        "目标已存在且未 overwrite 应报错: {}",
        show(&out)
    );

    let out2 = app.call("edit", &json!({ "path": "a.pdf", "overwrite": true }));
    assert!(
        !is_error(&out2),
        "overwrite:true 应允许覆盖: {}",
        show(&out2)
    );
}

#[test]
fn edit_explicit_out_path_is_honoured() {
    let root = tmpdir("outpath");
    let read_root = root.join("in");
    fs::create_dir_all(&read_root).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));
    let target = root.join("custom-out.pdf");

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
    })))
    .expect("config");

    let out = app.call(
        "edit",
        &json!({
            "path": "a.pdf",
            "out": target.to_string_lossy(),
        }),
    );
    assert!(!is_error(&out), "显式 out 应可写: {}", show(&out));
    assert!(target.exists(), "out 路径应生成文件");
}

#[test]
fn edit_writes_atomically_no_temp_leftover() {
    let root = tmpdir("atomic");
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

    let out = app.call("edit", &json!({ "path": "a.pdf" }));
    assert!(!is_error(&out), "{}", show(&out));

    let leftovers: Vec<_> = fs::read_dir(&write_root)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "不应留下临时文件: {leftovers:?}");
}

#[test]
fn edit_lock_serializes_same_path() {
    let root = tmpdir("lock");
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));

    let app = std::sync::Arc::new(std::sync::Mutex::new(
        PdfEdit::from_config(Some(&json!({
            "read_root": read_root.to_string_lossy(),
            "write_root": write_root.to_string_lossy(),
        })))
        .expect("config"),
    ));

    let mut handles = Vec::new();
    for _ in 0..4 {
        let app = app.clone();
        handles.push(std::thread::spawn(move || {
            let mut a = app.lock().unwrap();
            a.call("edit", &json!({ "path": "a.pdf", "overwrite": true }))
        }));
    }
    for h in handles {
        let out = h.join().unwrap();
        assert!(!is_error(&out), "并发 edit 应成功: {}", show(&out));
    }
    assert!(write_root.join("a.pdf").exists());
}
