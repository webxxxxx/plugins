//! 票 02：`render` 能力 —— 单页渲染成 PNG 的 `$blob`。
//!
//! 只走外部接口：调 `render` 看 `ToolOutcome`（blob 的落盘文件）与 PNG 内容 / 像素尺寸。

use super::*;
use crate::PdfEdit;
use serde_json::json;

/// read_root 里放一份最小 PDF（MediaBox 612×792 pt），另给一个 temp 供 blob 落盘。
fn render_app(tag: &str) -> (PdfEdit, PathBuf, PathBuf) {
    let root = tmpdir(tag);
    let read_root = root.join("in");
    let temp = root.join("temp");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&temp).unwrap();
    write_min_pdf(&read_root.join("a.pdf"));
    let app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
    })))
    .expect("config")
    .with_temp_dir(&temp);
    (app, read_root, temp)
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

/// 一页空白 PDF，`MediaBox` 指定为 `w × h` pt（用来测大页的像素预算）。
fn write_page_pdf(path: &Path, w: f32, h: f32) {
    use lopdf::{content::Content, dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content = Content { operations: vec![] };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "MediaBox" => vec![
            0.into(),
            0.into(),
            Object::Real(f64::from(w)),
            Object::Real(f64::from(h)),
        ],
    });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save page pdf");
}

#[test]
fn render_returns_a_png_blob_for_the_page() {
    let (mut app, _read_root, temp) = render_app("render-png");
    let out = app.call("render", &json!({ "path": "a.pdf", "page": 0 }));
    let path = blob_path(&out);
    assert!(
        path.starts_with(temp.join("incoming")),
        "blob 应落在 <temp>/incoming 下: {}",
        path.display()
    );
    let bytes = fs::read(&path).expect("读 PNG");
    assert_eq!(
        &bytes[..8],
        &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a],
        "应是 PNG（魔数）"
    );
}

#[test]
fn render_uses_144_dpi_by_default_and_scales_with_dpi() {
    let (mut app, _read_root, _temp) = render_app("render-dpi");
    // 最小 PDF 的 MediaBox 是 612×792 pt：144dpi → 1224×1584，72dpi → 612×792。
    // blob 的临时文件名不带扩展名，所以按字节解码而不是按扩展名猜。
    let default_png = blob_path(&app.call("render", &json!({ "path": "a.pdf", "page": 0 })));
    let decoded =
        image::load_from_memory(&fs::read(&default_png).expect("读 PNG")).expect("解 PNG");
    let (w, h) = (decoded.width(), decoded.height());
    assert!(
        (w as i64 - 1224).abs() <= 2 && (h as i64 - 1584).abs() <= 2,
        "缺省应是 144dpi（1224×1584），实际 {w}×{h}"
    );

    let png72 = blob_path(&app.call("render", &json!({ "path": "a.pdf", "page": 0, "dpi": 72 })));
    let decoded72 = image::load_from_memory(&fs::read(&png72).expect("读 PNG")).expect("解 PNG");
    let (w72, h72) = (decoded72.width(), decoded72.height());
    assert!(
        (w72 as i64 - 612).abs() <= 2 && (h72 as i64 - 792).abs() <= 2,
        "72dpi 应是 612×792，实际 {w72}×{h72}"
    );
}

#[test]
fn render_reports_page_out_of_range() {
    let (mut app, _read_root, _temp) = render_app("render-oob");
    let out = app.call("render", &json!({ "path": "a.pdf", "page": 3 }));
    assert!(is_error(&out), "page 越界应报错: {}", show(&out));
    let msg = error_text(&out);
    assert!(
        msg.contains("越界") && msg.contains("只有 1 页"),
        "错误应说清越界与总页数: {msg}"
    );
}

#[test]
fn render_rejects_missing_and_bad_page_and_dpi() {
    let (mut app, _read_root, _temp) = render_app("render-bad-args");

    let missing = app.call("render", &json!({ "path": "a.pdf" }));
    assert!(is_error(&missing), "缺 page 应报错: {}", show(&missing));
    assert!(
        error_text(&missing).contains("缺少参数 page"),
        "应说清缺 page: {}",
        error_text(&missing)
    );

    for bad_page in [json!(-1), json!("0"), json!(0.5)] {
        let out = app.call("render", &json!({ "path": "a.pdf", "page": bad_page }));
        assert!(is_error(&out), "page={bad_page} 应报错: {}", show(&out));
        assert!(
            error_text(&out).contains("page 必须是 0 起的整数"),
            "应说清 page 形状: {}",
            error_text(&out)
        );
    }

    for bad_dpi in [json!(0), json!(1000), json!("144")] {
        let out = app.call(
            "render",
            &json!({ "path": "a.pdf", "page": 0, "dpi": bad_dpi }),
        );
        assert!(is_error(&out), "dpi={bad_dpi} 应报错: {}", show(&out));
        assert!(
            error_text(&out).contains("dpi 必须是 1..=300"),
            "应说清 dpi 范围: {}",
            error_text(&out)
        );
    }
}

#[test]
fn render_refuses_every_encrypted_kind_with_the_same_gate() {
    let root = tmpdir("render-encrypted");
    let temp = root.join("temp");
    fs::create_dir_all(&temp).unwrap();
    let deny = root.join("deny.pdf");
    corpus::write_encrypted_pdf(&deny);
    let password = root.join("password.pdf");
    corpus::write_encrypted_password_pdf(&password);
    let modifiable = root.join("modifiable.pdf");
    corpus::write_encrypted_modifiable_pdf(&modifiable);
    let mut app = PdfEdit::from_config(Some(&json!({})))
        .expect("config")
        .with_temp_dir(&temp);

    // 三种加密形态各一条稳定短语，与 inspect / edit 用的是同一道闸门。
    for (src, code) in [
        (&deny, "[permissions_deny_modify]"),
        (&password, "[need_password]"),
        (&modifiable, "[encrypted_no_writeback]"),
    ] {
        let out = app.call(
            "render",
            &json!({ "path": src.to_string_lossy(), "page": 0 }),
        );
        assert!(is_error(&out), "加密 PDF 的 render 应拒绝: {}", show(&out));
        assert!(
            error_text(&out).starts_with(code),
            "消息应以 {code} 开头: {}",
            error_text(&out)
        );
    }
}

#[test]
fn render_refuses_a_page_that_would_exceed_the_pixel_budget() {
    let root = tmpdir("render-budget");
    let read_root = root.join("in");
    let temp = root.join("temp");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&temp).unwrap();
    // A0（2384×3371 pt）在缺省 144dpi 下要 4768×6742 ≈ 32 MP > 16 MP 上限。
    write_page_pdf(&read_root.join("a0.pdf"), 2384.0, 3371.0);
    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
    })))
    .expect("config")
    .with_temp_dir(&temp);

    let out = app.call("render", &json!({ "path": "a0.pdf", "page": 0 }));
    assert!(
        is_error(&out),
        "超过像素预算应报错而不是静默降采样: {}",
        show(&out)
    );
    let msg = error_text(&out);
    assert!(
        msg.starts_with("[render_too_many_pixels]"),
        "超像素预算的错误应以稳定短语 [render_too_many_pixels] 开头（页面按短语给降 dpi 入口）: {msg}"
    );
    assert!(
        msg.contains("4768×6742") && msg.contains("请降低 dpi"),
        "错误应给出要多少像素并让调用方降 dpi: {msg}"
    );

    // 降 dpi 到 72（2384×3371 ≈ 8 MP）就能出图，且尺寸正好是页尺寸像素。
    let ok = blob_path(&app.call("render", &json!({ "path": "a0.pdf", "page": 0, "dpi": 72 })));
    let decoded = image::load_from_memory(&fs::read(&ok).expect("读 PNG")).expect("解 PNG");
    assert_eq!(
        (decoded.width(), decoded.height()),
        (2384, 3371),
        "72dpi 下应正好是页尺寸像素"
    );
}

#[test]
fn render_accepts_blob_path_and_keeps_read_root_and_max_bytes() {
    let root = tmpdir("render-blob");
    let read_root = root.join("in");
    let temp = root.join("temp");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&temp).unwrap();
    // 宿主的 blob 副本（在 read_root 之外）。
    let uploaded = root.join("uploaded.pdf");
    write_min_pdf(&uploaded);

    let mut app = PdfEdit::from_config(Some(&json!({
        "read_root": read_root.to_string_lossy(),
    })))
    .expect("config")
    .with_temp_dir(&temp);

    let escaped = app.call(
        "render",
        &json!({ "path": uploaded.to_string_lossy(), "page": 0 }),
    );
    assert!(
        is_error(&escaped) && error_text(&escaped).contains("read_root"),
        "磁盘路径越出 read_root 仍应拒绝: {}",
        show(&escaped)
    );

    let out = app.call(
        "render",
        &json!({ "path": { "$blob": "sha256:aa", "path": uploaded.to_string_lossy() }, "page": 0 }),
    );
    assert!(
        matches!(out, ToolOutcome::Blob { .. }),
        "blob 副本应绕过 read_root: {}",
        show(&out)
    );

    let mut tiny = PdfEdit::from_config(Some(&json!({ "max_bytes": 1 })))
        .expect("config")
        .with_temp_dir(&temp);
    let out = tiny.call(
        "render",
        &json!({ "path": uploaded.to_string_lossy(), "page": 0 }),
    );
    assert!(
        is_error(&out) && error_text(&out).contains("超过大小上限"),
        "max_bytes 仍生效: {}",
        show(&out)
    );
}
