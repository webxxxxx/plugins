//! 票 04：`inspect` 每页的 `width` / `height`（pt，与 `bbox` 同口径）。
//!
//! 只走外部接口：调 `inspect` 看返回 JSON，外加 manifest 的 schema 断言。

use super::*;
use crate::PdfEdit;
use serde_json::json;

fn app() -> PdfEdit {
    PdfEdit::from_config(Some(&json!({}))).expect("config")
}

fn inspect_file(app: &mut PdfEdit, path: &std::path::Path) -> Value {
    let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(!is_error(&out), "inspect 应成功: {}", show(&out));
    serde_json::from_str(&text_of(&out)).expect("inspect JSON")
}

/// 一页 1 行文字的 PDF，页 box 按参数摆：
/// - `media`：`/MediaBox`（`media_on_parent` 时只写在 `/Pages` 节点上，走 `/Parent` 继承那条路）
/// - `crop`：`/CropBox`（有它就该盖过 `/MediaBox`）
fn write_box_pdf(
    path: &std::path::Path,
    media: Option<[f64; 4]>,
    crop: Option<[f64; 4]>,
    media_on_parent: bool,
) {
    use lopdf::{
        content::{Content, Operation},
        dictionary, Document, Object, Stream,
    };
    use std::path::Path;

    let rect = |v: [f64; 4]| -> Vec<Object> { v.iter().map(|x| Object::Real(*x)).collect() };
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
            Operation::new("Td", vec![72.into(), 60.into()]),
            Operation::new("Tj", vec![Object::string_literal("Box")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let mut page = dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id,
    };
    if let (Some(media), false) = (media, media_on_parent) {
        page.set("MediaBox", rect(media));
    }
    if let Some(crop) = crop {
        page.set("CropBox", rect(crop));
    }
    let page_id = doc.add_object(page);
    let mut pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    if let (Some(media), true) = (media, media_on_parent) {
        pages.set("MediaBox", rect(media));
    }
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(Path::new(path)).expect("save box pdf");
}

fn page_width_of(page: &Value) -> f64 {
    page["width"]
        .as_f64()
        .unwrap_or_else(|| panic!("pages[] 应有数字 width: {page}"))
}

fn page_height_of(page: &Value) -> f64 {
    page["height"]
        .as_f64()
        .unwrap_or_else(|| panic!("pages[] 应有数字 height: {page}"))
}

#[test]
fn inspect_reports_page_size_in_points() {
    let root = tmpdir("pagesize-basic");
    let path = root.join("a.pdf");
    write_min_pdf(&path);
    let snap = inspect_file(&mut app(), &path);
    let page = &snap["pages"][0];
    // 最小 PDF 的 MediaBox 是 [0 0 612 792]（pt）。
    assert_eq!(page_width_of(page), 612.0, "页宽应是 MediaBox 宽: {page}");
    assert_eq!(page_height_of(page), 792.0, "页高应是 MediaBox 高: {page}");
}

#[test]
fn inspect_takes_page_size_from_the_same_box_as_the_bboxes() {
    let root = tmpdir("pagesize-box");
    let mut app = app();

    // /CropBox 盖过 /MediaBox —— 与 lines[].bbox 的换算（top_left_y 用同一个页 box）同口径。
    let cropped = root.join("cropped.pdf");
    write_box_pdf(
        &cropped,
        Some([0.0, 0.0, 612.0, 792.0]),
        Some([10.0, 20.0, 300.0, 400.0]),
        false,
    );
    let snap = inspect_file(&mut app, &cropped);
    assert_eq!(
        page_width_of(&snap["pages"][0]),
        290.0,
        "应取 /CropBox 的宽（300 − 10）: {}",
        snap["pages"][0]
    );
    assert_eq!(
        page_height_of(&snap["pages"][0]),
        380.0,
        "应取 /CropBox 的高（400 − 20）: {}",
        snap["pages"][0]
    );

    // /MediaBox 只写在 /Pages 节点上：沿 /Parent 继承那条路照样拿得到。
    let inherited = root.join("inherited.pdf");
    write_box_pdf(&inherited, Some([0.0, 0.0, 595.0, 842.0]), None, true);
    let snap = inspect_file(&mut app, &inherited);
    assert_eq!(
        page_width_of(&snap["pages"][0]),
        595.0,
        "应沿 /Parent 继承 /MediaBox 的宽: {}",
        snap["pages"][0]
    );
    assert_eq!(
        page_height_of(&snap["pages"][0]),
        842.0,
        "应沿 /Parent 继承 /MediaBox 的高: {}",
        snap["pages"][0]
    );
}

#[test]
fn inspect_page_size_bounds_every_bbox() {
    let root = tmpdir("pagesize-bounds");
    let mut app = app();
    let text = root.join("text.pdf");
    corpus::write_text_pdf(&text);
    let image = root.join("image.pdf");
    corpus::write_image_pdf(&image);
    let form = root.join("form.pdf");
    corpus::write_form_pdf(&form);

    let mut checked = 0usize;
    for path in [&text, &image, &form] {
        let snap = inspect_file(&mut app, path);
        for page in snap["pages"].as_array().expect("pages 数组") {
            let w = page_width_of(page);
            let h = page_height_of(page);
            for kind in ["lines", "fields", "images"] {
                for item in page[kind].as_array().into_iter().flatten() {
                    let bbox: Vec<f64> = item["bbox"]
                        .as_array()
                        .unwrap_or_else(|| panic!("{kind}[] 应有 bbox: {item}"))
                        .iter()
                        .map(|v| v.as_f64().expect("bbox 元素是数字"))
                        .collect();
                    let (x, y, bw, bh) = (bbox[0], bbox[1], bbox[2], bbox[3]);
                    assert!(
                        x + bw <= w + 0.01 && y + bh <= h + 0.01,
                        "{kind}[] 的 bbox 应落在页尺寸内：bbox=[{x}, {y}, {bw}, {bh}]，页 {w}×{h}（{}）",
                        path.display()
                    );
                    checked += 1;
                }
            }
        }
    }
    assert!(
        checked >= 3,
        "三份语料应至少量到 3 个 bbox（文字 / 图片 / 字段），实际 {checked}"
    );
}

#[test]
fn inspect_reports_null_page_size_when_the_page_has_no_box() {
    let root = tmpdir("pagesize-null");
    let path = root.join("nobox.pdf");
    // 页上与 /Parent 上都没有 /MediaBox、/CropBox。
    write_box_pdf(&path, None, None, false);
    let snap = inspect_file(&mut app(), &path);
    let page = &snap["pages"][0];
    for field in ["width", "height"] {
        assert!(
            page.as_object().expect("页对象").contains_key(field),
            "缺页 box 的页也要带 {field} 这个键（值是 null，不是缺键）: {page}"
        );
        assert!(
            page[field].is_null(),
            "缺页 box 的页 {field} 应为 null（不能拿 0 或瞎猜的尺寸糊弄）: {page}"
        );
    }
}

#[test]
fn manifest_inspect_output_schema_declares_page_size() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../package/manifest.json")).expect("manifest JSON");
    let inspect = manifest["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .find(|c| c["name"] == "inspect")
        .expect("inspect capability");
    let page = &inspect["outputSchema"]["properties"]["pages"]["items"]["properties"];

    for field in ["width", "height"] {
        let schema = &page[field];
        let types: Vec<&str> = schema["type"]
            .as_array()
            .unwrap_or_else(|| {
                panic!("pages[].{field} 的 type 应是数组（number 与 null 都收）: {schema}")
            })
            .iter()
            .map(|v| v.as_str().expect("type 项是字符串"))
            .collect();
        assert!(
            types.contains(&"number") && types.contains(&"null"),
            "pages[].{field} 应声明 number（缺页 box 时 null）: {schema}"
        );
        let desc = schema["description"]
            .as_str()
            .unwrap_or_else(|| panic!("pages[].{field} 应有 description"));
        assert!(
            desc.contains("pt"),
            "pages[].{field} 的描述应写明单位 pt: {desc}"
        );
    }

    let required: Vec<&str> = inspect["outputSchema"]["properties"]["pages"]["items"]["required"]
        .as_array()
        .expect("pages.items.required")
        .iter()
        .map(|v| v.as_str().expect("required 项是字符串"))
        .collect();
    for field in ["width", "height"] {
        assert!(
            required.contains(&field),
            "pages.items.required 应含 {field}: {required:?}"
        );
    }

    // 能力级 desc 也要说清每页带页尺寸（只读 outputSchema 的人看不到口径说明）。
    let desc = inspect["desc"].as_str().unwrap_or_default();
    assert!(
        desc.contains("width") && desc.contains("height"),
        "inspect.desc 应写明每页带 width / height: {desc}"
    );
}
