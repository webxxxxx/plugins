//! 票 08：`inspect` 每页的 `rotate`（度）—— 页面靠它判断哪页要关闭叠框点选。
//!
//! 只走外部接口：调 `inspect` 看返回 JSON，外加 manifest 的 schema 断言。

use super::*;
use crate::PdfEdit;
use serde_json::json;

fn inspect_file(app: &mut PdfEdit, path: &std::path::Path) -> Value {
    let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(!is_error(&out), "inspect 应成功: {}", show(&out));
    serde_json::from_str(&text_of(&out)).expect("inspect JSON")
}

/// 一页 1 行文字的 PDF（MediaBox 612×792），`/Rotate` 可选、可写在 `/Pages` 上（可继承属性）。
fn write_rotate_pdf(path: &std::path::Path, page_rotate: Option<i64>, parent_rotate: Option<i64>) {
    use lopdf::{
        content::{Content, Operation},
        dictionary, Document, Object, Stream,
    };

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 720.into()]),
            Operation::new("Tj", vec![Object::string_literal("Rot")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let mut page = dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    };
    if let Some(rotate) = page_rotate {
        page.set("Rotate", rotate);
    }
    let page_id = doc.add_object(page);
    let mut pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    if let Some(rotate) = parent_rotate {
        pages.set("Rotate", rotate);
    }
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save rotate pdf");
}

fn rotate_of(page: &Value) -> i64 {
    page["rotate"]
        .as_i64()
        .unwrap_or_else(|| panic!("pages[] 应有整数 rotate: {page}"))
}

#[test]
fn inspect_reports_rotate_and_defaults_to_zero() {
    let root = tmpdir("rotate-basic");
    let mut app = PdfEdit::from_config(Some(&json!({}))).expect("config");

    // 没写 /Rotate（也没有 /Parent 上的）→ 0。
    let plain = root.join("plain.pdf");
    write_min_pdf(&plain);
    let snap = inspect_file(&mut app, &plain);
    assert_eq!(rotate_of(&snap["pages"][0]), 0, "没有 /Rotate 应是 0");

    for angle in [90_i64, 180, 270] {
        let path = root.join(format!("r{angle}.pdf"));
        write_rotate_pdf(&path, Some(angle), None);
        let snap = inspect_file(&mut app, &path);
        assert_eq!(
            rotate_of(&snap["pages"][0]),
            angle,
            "/Rotate {angle} 应原样报出来"
        );
    }
}

#[test]
fn inspect_inherits_rotate_from_parent_and_normalises_bad_values() {
    let root = tmpdir("rotate-normalise");
    let mut app = PdfEdit::from_config(Some(&json!({}))).expect("config");

    // /Rotate 是可继承属性：只在 /Pages 上写 → 页也拿得到。
    let inherited = root.join("inherited.pdf");
    write_rotate_pdf(&inherited, None, Some(90));
    let snap = inspect_file(&mut app, &inherited);
    assert_eq!(
        rotate_of(&snap["pages"][0]),
        90,
        "应沿 /Parent 继承 /Rotate: {}",
        snap["pages"][0]
    );

    // 页上的 /Rotate 盖过 /Parent 的。
    let overridden = root.join("overridden.pdf");
    write_rotate_pdf(&overridden, Some(270), Some(90));
    let snap = inspect_file(&mut app, &overridden);
    assert_eq!(
        rotate_of(&snap["pages"][0]),
        270,
        "页上的 /Rotate 应盖过 /Parent: {}",
        snap["pages"][0]
    );

    // 合法但超出 0..360 或写负数的：归一化到 0 / 90 / 180 / 270。
    for (raw, want) in [(-90_i64, 270_i64), (450, 90), (-360, 0), (720, 0)] {
        let path = root.join(format!("raw{raw}.pdf"));
        write_rotate_pdf(&path, Some(raw), None);
        let snap = inspect_file(&mut app, &path);
        assert_eq!(
            rotate_of(&snap["pages"][0]),
            want,
            "/Rotate {raw} 应归一化成 {want}: {}",
            snap["pages"][0]
        );
    }

    // 不是 90 的倍数（非法值）→ 当 0，不瞎猜。
    let bogus = root.join("bogus.pdf");
    write_rotate_pdf(&bogus, Some(45), None);
    let snap = inspect_file(&mut app, &bogus);
    assert_eq!(
        rotate_of(&snap["pages"][0]),
        0,
        "非法 /Rotate 应报 0: {}",
        snap["pages"][0]
    );
}

#[test]
fn manifest_inspect_output_schema_declares_rotate() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../package/manifest.json")).expect("manifest JSON");
    let inspect = manifest["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .find(|c| c["name"] == "inspect")
        .expect("inspect capability");
    let items = &inspect["outputSchema"]["properties"]["pages"]["items"];

    let rotate = &items["properties"]["rotate"];
    assert_eq!(rotate["type"], "integer", "pages[].rotate 应是整数");
    let desc = rotate["description"]
        .as_str()
        .unwrap_or_else(|| panic!("pages[].rotate 应有 description: {rotate}"));
    for anchor in ["/Rotate", "90", "180", "270"] {
        assert!(
            desc.contains(anchor),
            "pages[].rotate 的描述应写明 {anchor}: {desc}"
        );
    }
    let required: Vec<&str> = items["required"]
        .as_array()
        .expect("pages.items.required")
        .iter()
        .map(|v| v.as_str().expect("required 项是字符串"))
        .collect();
    assert!(
        required.contains(&"rotate"),
        "pages.items.required 应含 rotate: {required:?}"
    );

    let inspect_desc = inspect["desc"].as_str().unwrap_or_default();
    assert!(
        inspect_desc.contains("rotate"),
        "inspect.desc 应写明每页带 rotate: {inspect_desc}"
    );
}
