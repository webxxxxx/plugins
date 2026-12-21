//! 票 10 验收断言：只测外部行为（调 `inspect` 看 JSON 形状 + 读输出文件做结构校验与
//! `extract_text` 比对），不做渲染比对。
//!
//! 命名约定：`corpus_*` = 在 `corpus.rs` 的合成语料上跑一遍验收。
//! 有些断言是**如实记录当前实现的形状**（不是规格目标），注释里会写明哪张后续票会改它。

use super::*;
use lopdf::{Dictionary, Object};

// ---------- 可复用的比对断言 ----------

/// 改前/改后 `lopdf::Document::extract_text` 比对：只有第 `edited_index` 个非空行不同，
/// 且那一行的新内容就是 `new_text`；其余行逐字不变、行数不变。
pub(crate) fn assert_only_edited_line_changed(
    before: &str,
    after: &str,
    edited_index: usize,
    new_text: &str,
) {
    let before_lines: Vec<&str> = before.lines().filter(|l| !l.trim().is_empty()).collect();
    let after_lines: Vec<&str> = after.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(
        before_lines.len(),
        after_lines.len(),
        "行数不应变: {before_lines:?} vs {after_lines:?}"
    );
    let changed: Vec<usize> = before_lines
        .iter()
        .zip(after_lines.iter())
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        changed,
        vec![edited_index],
        "只有被改的那一行应该变: {before_lines:?} -> {after_lines:?}"
    );
    assert_eq!(after_lines[edited_index], new_text, "被改那一行的新内容");
}

// ---------- 结构读取辅助（读输出文件，不碰插件内部） ----------

/// 取对象里的字典（内联字典、流字典或引用都接受）。
fn as_dict<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> &'a Dictionary {
    match obj {
        Object::Dictionary(d) => d,
        Object::Stream(s) => &s.dict,
        Object::Reference(id) => as_dict(doc, doc.get_object(*id).expect("object ref")),
        other => panic!("expected dictionary or stream, got {other:?}"),
    }
}

/// 取 Name 值转成字符串。
fn name_of(dict: &Dictionary, key: &[u8]) -> String {
    let bytes = dict
        .get(key)
        .unwrap_or_else(|_| panic!("missing key {}", String::from_utf8_lossy(key)))
        .as_name()
        .expect("name value");
    String::from_utf8_lossy(bytes).to_string()
}

fn first_page_id(doc: &lopdf::Document) -> lopdf::ObjectId {
    *doc.get_pages().values().next().expect("a page")
}

fn page_resources<'a>(doc: &'a lopdf::Document, page_id: lopdf::ObjectId) -> &'a Dictionary {
    let page = doc.get_dictionary(page_id).expect("page dict");
    as_dict(doc, page.get(b"Resources").expect("Resources"))
}

// ---------- 1. 文字层 ----------

#[test]
fn corpus_text_pdf_inspect_lists_every_line() {
    let root = tmpdir("corpus-text");
    let path = root.join("text.pdf");
    corpus::write_text_pdf(&path);

    let snap = inspect_any(&path);
    assert_eq!(snap["page_count"], 1);
    let page = &snap["pages"][0];
    assert_eq!(page["editable"], true, "文字层页面应可编辑");
    let lines = page["lines"].as_array().expect("lines");
    let texts: Vec<&str> = lines.iter().map(|l| l["text"].as_str().unwrap()).collect();
    assert_eq!(
        texts,
        vec![
            "Hello world",
            "A second line",
            "The quick brown fox jumps over the lazy dog and keeps on running far away",
        ],
        "inspect 应逐行列出三行文字"
    );

    // 当前形状：每行带 id / page / font / font_size / 4 元素 bbox。
    for (i, line) in lines.iter().enumerate() {
        assert_eq!(line["id"], format!("p0-t{i}"), "id 形如 p<页>-t<序号>");
        assert_eq!(line["page"], 0);
        assert_eq!(line["font"], "Helvetica");
        assert_eq!(
            line["bbox"].as_array().map(|b| b.len()),
            Some(4),
            "bbox 是 4 个数字"
        );
    }
    assert_eq!(lines[0]["font_size"], 12.0);
    assert_eq!(lines[2]["font_size"], 10.0, "第三行是 10pt");
}

#[test]
fn corpus_text_pdf_edit_changes_only_the_edited_line() {
    let root = tmpdir("corpus-text-diff");
    let read_root = root.join("in");
    let write_root = root.join("out");
    std::fs::create_dir_all(&read_root).unwrap();
    std::fs::create_dir_all(&write_root).unwrap();
    corpus::write_text_pdf(&read_root.join("a.pdf"));

    let mut app = crate::PdfEdit::from_config(Some(&serde_json::json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");

    let before = extract_pdf_text(&read_root.join("a.pdf"));
    let out = app.call(
        "edit",
        &serde_json::json!({
            "path": "a.pdf",
            "edits": [{ "find": "A second line", "text": "A changed line" }],
        }),
    );
    assert!(!is_error(&out), "改字应成功: {}", show(&out));
    let after = extract_pdf_text(&write_root.join("a.pdf"));

    // 改前/改后只有被改的那一行（第 2 行，0 起索引 1）不同。
    assert_only_edited_line_changed(&before, &after, 1, "A changed line");
    assert!(after.contains("Hello world"), "第一行不变: {after:?}");
}

// ---------- 2. 表单 ----------

#[test]
fn corpus_form_pdf_exposes_acroform_fields() {
    let root = tmpdir("corpus-form");
    let path = root.join("form.pdf");
    corpus::write_form_pdf(&path);

    // 结构校验：/AcroForm /Fields 里三个字段，各有 Widget 注释与 /Rect。
    let doc = lopdf::Document::load(&path).expect("load form pdf");
    let catalog = doc.catalog().expect("catalog");
    let acro = as_dict(&doc, catalog.get(b"AcroForm").expect("AcroForm"));
    let fields = acro
        .get(b"Fields")
        .expect("Fields")
        .as_array()
        .expect("Fields array");
    assert_eq!(fields.len(), 3, "应登记三个字段");

    let mut kinds = Vec::new();
    for field in fields {
        let dict = as_dict(&doc, field);
        kinds.push(name_of(dict, b"FT"));
        assert_eq!(name_of(dict, b"Subtype"), "Widget", "字段应有 Widget 注释");
        let rect = dict
            .get(b"Rect")
            .expect("Rect")
            .as_array()
            .expect("Rect array");
        assert_eq!(rect.len(), 4, "Widget 应有 4 个数字的 /Rect");
        dict.get(b"T").expect("字段应有 /T 名字");
    }
    kinds.sort();
    assert_eq!(kinds, vec!["Btn", "Ch", "Tx"], "文本字段 + 勾选框 + 下拉");

    // 页面 /Annots 指向同一批字段。
    let page_id = first_page_id(&doc);
    let page = doc.get_dictionary(page_id).expect("page dict");
    let annots = page
        .get(b"Annots")
        .expect("Annots")
        .as_array()
        .expect("Annots array");
    assert_eq!(annots.len(), 3, "三个 Widget 都应挂在页面上");

    // 外部能力：inspect 除了正文文字层，还给出表单字段清单（票 07）。
    let snap = inspect_any(&path);
    assert_eq!(snap["page_count"], 1);
    assert_eq!(snap["pages"][0]["editable"], true);
    let texts: Vec<&str> = snap["pages"][0]["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| l["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, vec!["Form page"], "正文行照旧只报页面文字");
    let fields = snap["pages"][0]["fields"]
        .as_array()
        .expect("fields 应是数组");
    assert_eq!(fields.len(), 3, "三个字段都应进 inspect 的字段清单");
    let summary: Vec<(String, String, String)> = fields
        .iter()
        .map(|f| {
            (
                f["id"].as_str().expect("字段 id").to_string(),
                f["name"].as_str().expect("字段 name").to_string(),
                f["type"].as_str().expect("字段 type").to_string(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("p0-f0".to_string(), "name".to_string(), "text".to_string()),
            (
                "p0-f1".to_string(),
                "agree".to_string(),
                "checkbox".to_string()
            ),
            (
                "p0-f2".to_string(),
                "plan".to_string(),
                "choice".to_string()
            ),
        ],
        "字段 id 按 /Annots 顺序、type 由 /FT 映射"
    );
}

// ---------- 3. 图片 ----------

#[test]
fn corpus_image_pdf_ships_a_flate_image_xobject() {
    let root = tmpdir("corpus-image");
    let path = root.join("image.pdf");
    corpus::write_image_pdf(&path);

    let doc = lopdf::Document::load(&path).expect("load image pdf");
    let page_id = first_page_id(&doc);
    let resources = page_resources(&doc, page_id);
    let xobjects = as_dict(&doc, resources.get(b"XObject").expect("XObject"));
    let (_, image) = xobjects.iter().next().expect("至少一个 XObject");
    let image = as_dict(&doc, image);

    assert_eq!(name_of(image, b"Subtype"), "Image");
    assert_eq!(image.get(b"Width").unwrap().as_i64().unwrap(), 8);
    assert_eq!(image.get(b"Height").unwrap().as_i64().unwrap(), 8);
    assert_eq!(
        name_of(image, b"Filter"),
        "FlateDecode",
        "位图应是 FlateDecode 流"
    );
    assert_eq!(name_of(image, b"ColorSpace"), "DeviceRGB");

    // 页面有文字层 —— 与「扫描件」fixture 的区别就在这里。
    let snap = inspect_any(&path);
    assert_eq!(snap["pages"][0]["editable"], true);
    let texts: Vec<&str> = snap["pages"][0]["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| l["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, vec!["Image page"]);
}

// ---------- 4. 子集字体 ----------

#[test]
fn corpus_subset_font_pdf_embeds_a_real_truetype_font() {
    let root = tmpdir("corpus-subset");
    let path = root.join("subset.pdf");
    if !corpus::write_subset_font_pdf(&path) {
        // 读不到系统字体：fixture 不生成，断言跳过（别的机器上不硬失败）。
        eprintln!("skip corpus_subset_font_pdf_embeds_a_real_truetype_font: 无可用系统 TrueType");
        return;
    }

    let doc = lopdf::Document::load(&path).expect("load subset pdf");
    let page_id = first_page_id(&doc);
    let fonts = doc.get_page_fonts(page_id).expect("page fonts");
    let (_, font) = fonts.iter().next().expect("page 应引用一个字体");

    // 嵌入字体：TrueType 或 Type0（后者用 /DescendantFonts 带 /FontDescriptor）。
    let subtype = name_of(font, b"Subtype");
    let holder = if subtype == "Type0" {
        let descendants = font
            .get(b"DescendantFonts")
            .expect("Type0 应有 DescendantFonts")
            .as_array()
            .expect("DescendantFonts array");
        as_dict(&doc, descendants.first().expect("descendant"))
    } else {
        assert_eq!(subtype, "TrueType");
        font
    };
    let descriptor = as_dict(&doc, holder.get(b"FontDescriptor").expect("FontDescriptor"));
    let font_file = descriptor
        .get(b"FontFile2")
        .expect("FontDescriptor 应带 /FontFile2");
    let stream = match font_file {
        Object::Reference(id) => doc.get_object(*id).expect("FontFile2 对象"),
        other => other,
    };
    let font_bytes = stream
        .as_stream()
        .expect("FontFile2 应是流")
        .get_plain_content()
        .expect("读取字体流");
    assert!(
        font_bytes.len() > 1000,
        "嵌入的字体应有真实字节: {}",
        font_bytes.len()
    );
    assert_eq!(
        &font_bytes[0..4],
        &[0, 1, 0, 0],
        "应是一份 TrueType（sfnt）字体的开头"
    );

    // /Widths（或 CID 的 /W）与 /ToUnicode 都在。
    assert!(
        holder.get(b"Widths").is_ok() || holder.get(b"W").is_ok(),
        "字体应带字宽表"
    );
    assert!(font.get(b"ToUnicode").is_ok(), "字体应带 /ToUnicode");

    // 外部能力：inspect 能读回这一行文字与字体名。
    let snap = inspect_any(&path);
    assert_eq!(snap["page_count"], 1);
    let line = &snap["pages"][0]["lines"][0];
    assert_eq!(line["text"], "Embedded subset font");
    assert_eq!(line["font"], "AAAAAA+Arial");
    assert_eq!(line["font_size"], 12.0);
}

// ---------- 5. 扫描件 ----------

#[test]
fn corpus_scanned_pdf_is_not_editable() {
    let root = tmpdir("corpus-scanned");
    let path = root.join("scanned.pdf");
    corpus::write_scanned_pdf(&path);

    // 结构校验：整页一张图，页面没有任何字体资源。
    let doc = lopdf::Document::load(&path).expect("load scanned pdf");
    let page_id = first_page_id(&doc);
    assert!(
        doc.get_page_fonts(page_id)
            .map(|f| f.is_empty())
            .unwrap_or(true),
        "扫描件不应有字体资源"
    );
    let resources = page_resources(&doc, page_id);
    assert!(resources.get(b"XObject").is_ok(), "扫描页应有整页图像");

    // 外部行为：没有文字层的页面不可编辑，并且给出非空的 reason。
    let snap = inspect_any(&path);
    assert_eq!(snap["page_count"], 1);
    let page = &snap["pages"][0];
    assert_eq!(page["editable"], false, "无文字层的页面应判不可编辑");
    assert!(
        !page["reason"].as_str().unwrap_or_default().is_empty(),
        "不可编辑页应给出 reason，实际 {:?}",
        page["reason"]
    );
    assert!(
        page["lines"].as_array().expect("lines").is_empty(),
        "无文字层的页面不应有文字行"
    );
}

// ---------- 6. 加密 ----------

#[test]
fn corpus_encrypted_pdf_is_a_real_encrypted_file() {
    let root = tmpdir("corpus-encrypted");
    let path = root.join("encrypted.pdf");
    corpus::write_encrypted_pdf(&path);

    // 文件本身确实是加密的（外部可见的 /Encrypt + standard security handler）。
    let raw = std::fs::read(&path).expect("read encrypted pdf");
    let raw_text = String::from_utf8_lossy(&raw);
    assert!(raw_text.contains("/Encrypt"), "文件应带 /Encrypt 字典");
    assert!(
        raw_text.contains("/Standard"),
        "应使用 standard security handler"
    );

    // lopdf 打开能识别出「这是个加密文件」：load 会用空用户密码解掉，
    // 所以看的是 was_encrypted()，而不是 is_encrypted()。
    let doc = lopdf::Document::load(&path).expect("lopdf 应能打开（空用户密码）");
    assert!(doc.was_encrypted(), "lopdf 应识别出文件原本是加密的");

    // 票 09：加密 PDF 一律拒绝（User Story 14：被拒绝 + 明确原因，不去绕安全）。
    // 这份语料的 /P 只有 PRINTABLE | COPYABLE，不含「modify contents」位 → 权限禁止修改。
    let mut app = crate::PdfEdit::from_config(None).expect("config");
    let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(is_error(&out), "加密 PDF 的 inspect 应拒绝: {}", show(&out));
    let msg = match out {
        ToolOutcome::Error(e) => e,
        other => panic!("expected Error, got {}", show(&other)),
    };
    assert!(
        msg.contains("[permissions_deny_modify]"),
        "应报「权限禁止修改」的稳定短语，实际：{msg}"
    );

    // edit 同样拒绝，且不生成输出文件。
    let target = root.join("encrypted-out.pdf");
    let out = app.call(
        "edit",
        &json!({ "path": path.to_string_lossy(), "out": target.to_string_lossy() }),
    );
    assert!(is_error(&out), "加密 PDF 的 edit 应拒绝: {}", show(&out));
    assert!(!target.exists(), "被拒绝的 edit 不应生成输出文件");
}

// ---------- 7. 坐标口径（规格：对外一律左上原点、单位 pt） ----------

/// 同一页上 `lines[].bbox` / `fields[].bbox` / `images[].bbox` 必须同口径：
/// y 都是左上原点（页顶为 0、从上往下增大），不再是 PDF 的下原点。
#[test]
fn corpus_bboxes_share_one_top_left_origin_across_lines_fields_and_images() {
    let root = tmpdir("corpus-bbox-origin");

    // --- 文字行 + 图片（write_image_pdf：MediaBox [0 0 612 792]，页高 792） ---
    // 文字行：Td 72 720、12pt → 行盒高 12，左上 y = 792 − 720 − 12 = 60。
    // 图片：cm 把单位方块放在 PDF 用户空间 (72,500)-(172,600)，左上 y = 792 − 600 = 192。
    let image_pdf = root.join("image.pdf");
    corpus::write_image_pdf(&image_pdf);
    let snap = inspect_any(&image_pdf);
    let page = &snap["pages"][0];

    let line_y = page["lines"][0]["bbox"][1]
        .as_f64()
        .unwrap_or_else(|| panic!("lines[0].bbox[1] 应是数字: {}", page["lines"][0]));
    assert!(
        (line_y - 60.0).abs() < 0.01,
        "lines[0].bbox[1] 应是左上原点 792 − 720 − 12 = 60，实际 {line_y}"
    );
    let image_y = page["images"][0]["bbox"][1]
        .as_f64()
        .unwrap_or_else(|| panic!("images[0].bbox[1] 应是数字: {}", page["images"][0]));
    assert!(
        (image_y - 192.0).abs() < 0.01,
        "images[0].bbox[1] 应是左上原点 792 − 600 = 192，实际 {image_y}"
    );
    // 同口径的直接体现：页面顶部的文字行（60）在图片（192）之上 → y 更小。
    assert!(
        line_y < image_y,
        "lines 与 images 应同一口径（y 从上往下增大）：line_y={line_y} image_y={image_y}"
    );

    // --- 文字行 + 表单字段（write_form_pdf，同样页高 792） ---
    // 文本字段 /Rect [72 640 300 664] → 左上 y = 792 − 640 − 24 = 128，在文字行（60）之下。
    let form_pdf = root.join("form.pdf");
    corpus::write_form_pdf(&form_pdf);
    let snap = inspect_any(&form_pdf);
    let page = &snap["pages"][0];

    let form_line_y = page["lines"][0]["bbox"][1]
        .as_f64()
        .unwrap_or_else(|| panic!("lines[0].bbox[1] 应是数字: {}", page["lines"][0]));
    assert!(
        (form_line_y - 60.0).abs() < 0.01,
        "表单页的文字行同样按左上原点换算：792 − 720 − 12 = 60，实际 {form_line_y}"
    );
    let field_y = page["fields"][0]["bbox"][1]
        .as_f64()
        .unwrap_or_else(|| panic!("fields[0].bbox[1] 应是数字: {}", page["fields"][0]));
    assert!(
        (field_y - 128.0).abs() < 0.01,
        "fields[0].bbox[1] 应是左上原点 792 − 640 − 24 = 128，实际 {field_y}"
    );
    assert!(
        form_line_y < field_y,
        "lines 与 fields 应同一口径（y 从上往下增大）：line_y={form_line_y} field_y={field_y}"
    );
}
