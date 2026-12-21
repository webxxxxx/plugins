//! 08 图片：`inspect` 的图片清单 + `edit` 替换 / 新增 Image XObject。
//!
//! 只测外部行为：调 `inspect` / `edit` 看 JSON，再读输出文件做结构校验。
//! 测试用的 PNG 在运行期用 `image` crate 现编，不往仓库里放二进制资产。

use super::*;

// ---------- 测试辅助（只读输出文件，不碰插件内部） ----------

/// 把 `corpus::write_image_pdf` 放进 read_root，返回 (app, read_root, write_root)。
fn image_app(tag: &str) -> (PdfEdit, PathBuf, PathBuf) {
    let root = tmpdir(tag);
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    corpus::write_image_pdf(&read_root.join("image.pdf"));
    let app = PdfEdit::from_config(Some(&serde_json::json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");
    (app, read_root, write_root)
}

fn run_edit(app: &mut PdfEdit, args: Value) -> Value {
    let out = app.call("edit", &args);
    assert!(!is_error(&out), "edit 应成功: {}", show(&out));
    serde_json::from_str(&text_of(&out)).expect("edit JSON")
}

fn run_edit_err(app: &mut PdfEdit, args: Value) -> String {
    let out = app.call("edit", &args);
    assert!(is_error(&out), "edit 应失败: {}", show(&out));
    match out {
        ToolOutcome::Error(e) => e,
        other => panic!("expected Error, got {}", show(&other)),
    }
}

/// 页面 /Resources /XObject 里的 (资源名, 对象号) 列表（按字典顺序）。
fn page_xobjects(doc: &lopdf::Document) -> Vec<(String, lopdf::ObjectId)> {
    let page_id = *doc.get_pages().values().next().expect("a page");
    let page = doc.get_dictionary(page_id).expect("page dict");
    let res = page.get(b"Resources").expect("Resources");
    let res = match res {
        lopdf::Object::Reference(id) => doc.get_dictionary(*id).expect("resources dict").clone(),
        other => other.as_dict().expect("resources dict").clone(),
    };
    let xo = res.get(b"XObject").expect("XObject");
    let xo = match xo {
        lopdf::Object::Reference(id) => doc.get_dictionary(*id).expect("xobject dict").clone(),
        other => other.as_dict().expect("xobject dict").clone(),
    };
    xo.iter()
        .map(|(k, v)| {
            (
                String::from_utf8_lossy(k).to_string(),
                v.as_reference().expect("XObject 应是间接引用"),
            )
        })
        .collect()
}

fn number(dict: &lopdf::Dictionary, key: &[u8]) -> i64 {
    dict.get(key)
        .unwrap_or_else(|_| panic!("缺 {}", String::from_utf8_lossy(key)))
        .as_i64()
        .expect("整数值")
}

/// XObject 的字典（`/Subtype /Image` 是流对象，字典挂在流上）。
fn xobject_dict(doc: &lopdf::Document, id: lopdf::ObjectId) -> lopdf::Dictionary {
    match doc.get_object(id).expect("XObject 对象") {
        lopdf::Object::Stream(s) => s.dict.clone(),
        lopdf::Object::Dictionary(d) => d.clone(),
        other => panic!("XObject 应是流或字典，实际是 {other:?}"),
    }
}

// ---------- 1. inspect 给出图片清单 ----------

#[test]
fn inspect_lists_image_with_id_name_bbox_and_pixel_size() {
    let (mut app, _read_root, _write_root) = image_app("images-inspect");
    let v = inspect_value(&mut app, "image.pdf");
    let images = v["pages"][0]["images"]
        .as_array()
        .unwrap_or_else(|| panic!("pages[0] 应有 images 数组: {v}"));
    assert_eq!(images.len(), 1, "应有一张图: {v}");
    let img = &images[0];
    assert_eq!(img["id"], serde_json::json!("p0-i0"));
    assert_eq!(img["name"], serde_json::json!("Im1"));
    assert_eq!(img["size"], serde_json::json!([8, 8]));

    // fixture 的 cm = [100 0 0 100 72 500]：单位方块 → PDF 用户空间 (72,500)-(172,600)；
    // 页高 792（MediaBox [0 0 612 792]），翻成左上原点 → y = 792 − 600 = 192。
    let got: Vec<f64> = img["bbox"]
        .as_array()
        .expect("bbox 数组")
        .iter()
        .map(|x| x.as_f64().expect("数字"))
        .collect();
    let want = [72.0, 192.0, 100.0, 100.0];
    assert_eq!(got.len(), 4, "bbox 应是 [x, y, w, h]: {got:?}");
    for (g, e) in got.iter().zip(want) {
        assert!((g - e).abs() < 1e-6, "bbox {got:?} 应为 {want:?}");
    }
}

#[test]
fn inspect_reports_empty_images_array_when_page_has_none() {
    let root = tmpdir("images-empty");
    let read_root = root.join("in");
    fs::create_dir_all(&read_root).unwrap();
    write_min_pdf(&read_root.join("plain.pdf"));
    let mut app = PdfEdit::from_config(Some(&serde_json::json!({
        "read_root": read_root.to_string_lossy(),
    })))
    .expect("config");
    let v = inspect_value(&mut app, "plain.pdf");
    let images = v["pages"][0]["images"]
        .as_array()
        .unwrap_or_else(|| panic!("pages[0] 应有 images 数组: {v}"));
    assert!(images.is_empty(), "没有图片应是空数组: {v}");
}

// ---------- 2. 替换图片 ----------

#[test]
fn edit_replaces_image_with_a_new_xobject_and_keeps_the_text() {
    let (mut app, read_root, write_root) = image_app("images-replace");
    let before_xobjects = {
        let doc = lopdf::Document::load(read_root.join("image.pdf")).expect("load fixture");
        page_xobjects(&doc)
    };
    assert_eq!(before_xobjects.len(), 1);
    let (old_name, old_id) = before_xobjects[0].clone();

    write_png(&read_root.join("logo.png"), 4, 6);
    let out = run_edit(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "replaced.pdf",
            "images": [{ "id": "p0-i0", "path": "logo.png" }],
        }),
    );
    assert_eq!(out["images"], serde_json::json!(1), "{out}");

    let doc = lopdf::Document::load(write_root.join("replaced.pdf")).expect("load output");
    let after = page_xobjects(&doc);
    let (new_name, new_id) = after
        .iter()
        .find(|(n, _)| n != &old_name)
        .unwrap_or_else(|| panic!("应新增一个资源名的 XObject: {after:?}"))
        .clone();
    assert_ne!(new_id, old_id, "替换应新建对象，不复用旧对象");
    assert_ne!(new_name, old_name, "替换应取新的资源名");

    let xobj = xobject_dict(&doc, new_id);
    assert_eq!(
        xobj.get(b"Subtype").unwrap().as_name().unwrap(),
        b"Image",
        "新对象应是 Image XObject"
    );
    assert_eq!(number(&xobj, b"Width"), 4);
    assert_eq!(number(&xobj, b"Height"), 6);

    // 页面内容流里的 Do 指向新资源名。
    let do_names: Vec<String> = content_ops_of(&write_root.join("replaced.pdf"))
        .into_iter()
        .filter(|(op, _)| op == "Do")
        .map(|(_, ops)| {
            String::from_utf8_lossy(ops[0].as_name().expect("Do 操作数是名字")).to_string()
        })
        .collect();
    assert_eq!(do_names, vec![new_name.clone()], "Do 应改指新资源名");

    // 文字没被弄坏。
    assert_eq!(
        extract_pdf_text(&write_root.join("replaced.pdf")).trim(),
        extract_pdf_text(&read_root.join("image.pdf")).trim()
    );
}

#[test]
fn edit_replacing_with_bbox_moves_and_resizes_the_image() {
    let (mut app, read_root, write_root) = image_app("images-replace-bbox");
    write_png(&read_root.join("logo.png"), 4, 4);
    let out = run_edit(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "moved.pdf",
            "images": [{ "id": "p0-i0", "path": "logo.png", "bbox": [50.0, 400.0, 120.0, 60.0] }],
        }),
    );
    assert_eq!(out["images"], serde_json::json!(1), "{out}");

    // 替换带 bbox：位置与尺寸都换成传入的值。
    let v = inspect_any(&write_root.join("moved.pdf"));
    let images = v["pages"][0]["images"].as_array().expect("images 数组");
    assert_eq!(images.len(), 1, "替换不该多出一张图: {v}");
    assert_bbox_near(&images[0]["bbox"], [50.0, 400.0, 120.0, 60.0]);
}

// ---------- 3. 新增图片 ----------

#[test]
fn edit_adds_image_at_the_given_bbox() {
    let (mut app, read_root, write_root) = image_app("images-add");
    write_png(&read_root.join("stamp.png"), 5, 5);
    let out = run_edit(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "added.pdf",
            "images": [{ "path": "stamp.png", "bbox": [100.0, 100.0, 200.0, 80.0], "page": 0 }],
        }),
    );
    assert_eq!(out["images"], serde_json::json!(1), "{out}");

    // 内容流里多了一个 Do（fixture 原有 1 个）。
    let do_count = content_ops_of(&write_root.join("added.pdf"))
        .into_iter()
        .filter(|(op, _)| op == "Do")
        .count();
    assert_eq!(do_count, 2, "新增图片应追加一个 Do");

    // inspect 读回来的 bbox 与传入的一致（1pt 内），尺寸是源图像素。
    let v = inspect_any(&write_root.join("added.pdf"));
    let images = v["pages"][0]["images"].as_array().expect("images 数组");
    assert_eq!(images.len(), 2, "应有两张图: {v}");
    let added = &images[1];
    assert_eq!(added["id"], serde_json::json!("p0-i1"));
    assert_eq!(added["size"], serde_json::json!([5, 5]));
    assert_bbox_near(&added["bbox"], [100.0, 100.0, 200.0, 80.0]);
}

// ---------- 3b. JPEG 源图片 ----------

#[test]
fn edit_embeds_a_jpeg_source_too() {
    let (mut app, read_root, write_root) = image_app("images-jpeg");
    // 运行期编一张 8x8 JPEG（JPEG 是有损的，只断言尺寸与落盘）。
    let mut buf = image::RgbImage::new(8, 8);
    for (x, y, px) in buf.enumerate_pixels_mut() {
        *px = image::Rgb([(x * 30) as u8, (y * 30) as u8, 128]);
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode_image(&buf)
        .expect("编出 JPEG");
    fs::write(read_root.join("photo.jpg"), &bytes).expect("写出 JPEG");

    let out = run_edit(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "jpeg.pdf",
            "images": [{ "path": "photo.jpg", "bbox": [20.0, 20.0, 40.0, 40.0] }],
        }),
    );
    assert_eq!(out["images"], serde_json::json!(1), "{out}");
    let v = inspect_any(&write_root.join("jpeg.pdf"));
    let images = v["pages"][0]["images"].as_array().expect("images 数组");
    assert_eq!(images.len(), 2, "应有两张图: {v}");
    assert_eq!(images[1]["size"], serde_json::json!([8, 8]));
}

// ---------- 4. 找不到 id ----------
#[test]
fn edit_reports_unknown_image_id_and_writes_nothing() {
    let (mut app, read_root, write_root) = image_app("images-missing-id");
    write_png(&read_root.join("logo.png"), 4, 4);
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "missing.pdf",
            "images": [{ "id": "p0-i9", "path": "logo.png" }],
        }),
    );
    let errors = errors_of(&err);
    assert_eq!(errors.len(), 1, "只有这一张图失败: {errors:?}");
    assert_eq!(
        errors[0]["kind"], "images",
        "属于 images 这一组: {errors:?}"
    );
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    assert_eq!(errors[0]["id"], "p0-i9", "入参点了 id 就带上: {errors:?}");
    assert!(
        errors[0]["message"]
            .as_str()
            .expect("message")
            .contains("p0-i9"),
        "message 里应点名找不到的 id: {errors:?}"
    );
    assert!(
        !write_root.join("missing.pdf").exists(),
        "找不到 id 时不该生成输出文件"
    );
}

// ---------- 5. 源图片路径越界 ----------

#[test]
fn edit_rejects_image_path_escaping_read_root() {
    let (mut app, read_root, write_root) = image_app("images-escape");
    // read_root 之外放一张真图，再用 `..` 逃出去引它。
    let outside = read_root.parent().expect("父目录").join("outside.png");
    write_png(&outside, 4, 4);
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "escape.pdf",
            "images": [{ "path": "../outside.png", "bbox": [10.0, 10.0, 20.0, 20.0] }],
        }),
    );
    let errors = errors_of(&err);
    assert_eq!(errors.len(), 1, "只有这一张图失败: {errors:?}");
    assert_eq!(
        errors[0]["kind"], "images",
        "属于 images 这一组: {errors:?}"
    );
    assert_eq!(errors[0]["index"], 0, "下标 0 起: {errors:?}");
    assert!(
        errors[0].get("id").is_none(),
        "只给 bbox 新增没有 id，就不该有 id 字段: {errors:?}"
    );
    assert!(
        errors[0]["message"]
            .as_str()
            .expect("message")
            .contains("read_root"),
        "message 应说明越出 read_root: {errors:?}"
    );
    assert!(
        !write_root.join("escape.pdf").exists(),
        "越界时不该生成输出文件"
    );
}

#[test]
fn edit_accepts_image_blob_path_and_bypasses_read_root() {
    let (mut app, read_root, write_root) = image_app("images-blob");
    // 宿主把上传的图落在 temp（不在 read_root 之下）：`{"$blob": id, "path": <副本>}`。
    let outside = read_root.parent().expect("父目录").join("uploaded.png");
    write_png(&outside, 4, 4);
    let out = run_edit(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "blob-image.pdf",
            "images": [{
                "path": { "$blob": "sha256:bb", "path": outside.to_string_lossy() },
                "bbox": [10.0, 10.0, 20.0, 20.0],
            }],
        }),
    );
    assert_eq!(out["images"], 1, "blob 图应被嵌进去: {out}");
    assert!(write_root.join("blob-image.pdf").exists(), "应生成输出文件");
}

#[test]
fn edit_reports_image_blob_object_without_path() {
    let (mut app, read_root, write_root) = image_app("images-blob-nopath");
    write_png(&read_root.join("logo.png"), 4, 4);
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "nope.pdf",
            "images": [{ "path": { "$blob": "sha256:cc" }, "bbox": [10.0, 10.0, 20.0, 20.0] }],
        }),
    );
    let errors = errors_of(&err);
    assert_eq!(errors.len(), 1, "只有这一张图失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "images");
    assert_eq!(errors[0]["index"], 0);
    let message = errors[0]["message"].as_str().expect("message");
    assert!(
        message.contains("images[0]"),
        "message 保留原有措辞（指到 images[0]）: {message}"
    );
    assert!(message.contains("path"), "message 应说清缺 path: {message}");
    assert!(!write_root.join("nope.pdf").exists(), "失败时不该写盘");
}

// ---------- 6. edits + images 的原子性 ----------

#[test]
fn edit_with_failing_text_edits_writes_no_image_either() {
    let (mut app, read_root, write_root) = image_app("images-atomic");
    write_png(&read_root.join("logo.png"), 4, 4);
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "image.pdf",
            "out": "atomic.pdf",
            // 这条 edits 找不到目标 → 整批不写盘
            "edits": [{ "find": "No such line", "text": "X" }],
            "images": [{ "id": "p0-i0", "path": "logo.png" }],
        }),
    );
    let errors = errors_of(&err);
    assert_eq!(errors.len(), 1, "只有这一条 edits 失败: {errors:?}");
    assert_eq!(errors[0]["kind"], "edits", "错在 edits 这一组: {errors:?}");
    assert_eq!(errors[0]["index"], 0);
    assert!(
        !write_root.join("atomic.pdf").exists(),
        "edits 失败时图片也不该落盘"
    );
}

/// bbox 与期望值逐项比较（误差 1pt 内）。
fn assert_bbox_near(got: &Value, want: [f64; 4]) {
    let got: Vec<f64> = got
        .as_array()
        .expect("bbox 数组")
        .iter()
        .map(|x| x.as_f64().expect("数字"))
        .collect();
    assert_eq!(got.len(), 4, "bbox 应是 [x, y, w, h]: {got:?}");
    for (g, e) in got.iter().zip(want) {
        assert!((g - e).abs() < 1.0, "bbox {got:?} 应接近 {want:?}");
    }
}
