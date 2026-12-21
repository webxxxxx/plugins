//! 测试入口：共享辅助 + 按领域拆的子模块。
//!
//! - `boundary`：02 写回边界与参数校验
//! - `text`：03 文字内容改写（lopdf 原地改 Tj/TJ）
//! - `style`：04 文字样式（字号 / 颜色 / 字重）
//! - `reflow`：05 文字增删 + 行内重排（按行宽断行）
//! - `widths`：`/Widths` 按字体编码的字符码查表（不是按 Unicode 码位）
//! - `glyph`：06 编不出来的字报错（逐字列出缺字，不静默换 `?`）
//! - `forms`：07 表单字段清单 + `edit` 改已有字段值（不拍平、不新增字段）
//! - `images`：08 图片清单 + `edit` 替换 / 新增 Image XObject
//! - `render`：票 02 `render` 能力（单页渲染成 PNG 的 `$blob`）
//! - `output`：票 03 `edit` 的 `output: "file" | "blob"`
//! - `pagesize`：票 04 `inspect` 每页的 `width` / `height`（pt，与 `bbox` 同口径）
//! - `ui`：票 07 插件页骨架（manifest 的 `ui`、页面静态文件在包里、页面走宿主 SDK）
//! - `rotate`：票 08 `inspect` 每页的 `rotate`（/Rotate 的继承与归一化）
//! - `guard`：票 09 加密 / 权限受限拒绝 + 不可编辑页 reason + 扫描页 ocr_suggested
//! - `errors`：票 06 `edit` 的 `errors[]` 结构化（`{message, kind, index, id?}`）
//! - `manifest`：manifest.json 的契约断言（入参 schema 位置 / bbox 口径 / required / desc 措辞 /
//!   投递方式 —— tool 形态走一次性 hook）
//! - `corpus`：票 10 合成语料 fixture（文字层 / 表单 / 图片 / 子集字体 / 扫描件 / 加密）
//! - `acceptance`：票 10 验收断言（只测外部行为 + 文本抽取比对）
//!
//! 一次性 hook 的入口（真起一次进程）在 `tests/hook.rs`：那边能用 `CARGO_BIN_EXE_pdf-edit`，
//! 单元测试这边拿不到编好的二进制。

use super::*;
use serde_json::json;
use std::fs;

mod acceptance;
mod boundary;
mod corpus;
mod errors;
mod forms;
mod glyph;
mod guard;
mod images;
mod manifest;
mod output;
mod pagesize;
mod reflow;
mod render;
mod rotate;
mod style;
mod text;
mod ui;
mod widths;

#[test]
fn declared_capabilities_match_manifest() {
    let manifest = include_str!("../../package/manifest.json");
    let v: Value = serde_json::from_str(manifest).expect("manifest is JSON");
    let names: Vec<String> = v["capabilities"]
        .as_array()
        .expect("capabilities array")
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect();
    let mut declared: Vec<String> = PdfEdit::CAPABILITIES
        .iter()
        .map(|s| s.to_string())
        .collect();
    declared.sort();
    let mut manifest_names = names.clone();
    manifest_names.sort();
    assert_eq!(declared, manifest_names, "CAPABILITIES drift from manifest");
}

// ---------- 共享辅助（各子模块共用） ----------

pub(crate) fn tmpdir(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "pdf-edit-test-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&base).expect("create tmpdir");
    base
}

/// 运行期编一张 PNG（`w`×`h`，每格一个可分辨的纯色）写到 `path`。
/// 图片改写与结构化错误两处都要用，所以放在这里。
pub(crate) fn write_png(path: &std::path::Path, w: u32, h: u32) {
    let mut buf = image::RgbImage::new(w, h);
    for (x, y, px) in buf.enumerate_pixels_mut() {
        *px = image::Rgb([(x * 40) as u8, (y * 30) as u8, 200]);
    }
    buf.save(path).expect("写出 PNG");
}

/// 最小 PDF（1 页 1 行文字）。
pub(crate) fn write_min_pdf(path: &std::path::Path) {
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
            Operation::new("Tj", vec![Object::string_literal("Hello")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save min pdf");
}

/// 两行文字的 PDF：两个独立的 BT/ET 块（Hello / World）。
pub(crate) fn write_two_line_pdf(path: &std::path::Path) {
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
            Operation::new("Tj", vec![Object::string_literal("Hello")]),
            Operation::new("ET", vec![]),
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal("World")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save two-line pdf");
}

/// `TJ` 数组写一行文字的 PDF：`[(Hel) -20 (lo)]` → 解出来是 "Hello"（字距 -20 不插空格）。
pub(crate) fn write_tj_pdf(path: &std::path::Path) {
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
            Operation::new(
                "TJ",
                vec![Object::Array(vec![
                    Object::string_literal("Hel"),
                    Object::Integer(-20),
                    Object::string_literal("lo"),
                ])],
            ),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save tj pdf");
}

/// 带自定义 `/BaseFont` 的 1 页 1 行 PDF（Hello，Tf 12）。
pub(crate) fn write_pdf_with_basefont(path: &std::path::Path, basefont: &str) {
    use lopdf::{
        content::{Content, Operation},
        dictionary, Document, Object, Stream,
    };
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1",
        "BaseFont" => Object::Name(basefont.as_bytes().to_vec()),
    });
    let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 720.into()]),
            Operation::new("Tj", vec![Object::string_literal("Hello")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save basefont pdf");
}

/// 从 `edit` 的错误文本里解析 `errors[]`：票 06 之后每条是
/// `{message, kind, index, id?}` 的结构化对象。不是这个形状（例如参数校验的纯文本报错）
/// 就 panic —— 那种错误本来就不该走 `errors[]`。
pub(crate) fn errors_of(err: &str) -> Vec<Value> {
    let v: Value =
        serde_json::from_str(err).unwrap_or_else(|_| panic!("错误应是 errors[] 的 JSON: {err}"));
    v.get("errors")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("错误里应有 errors 数组: {err}"))
        .clone()
}

/// 断言这一次 `edit` 只在某一条入参项上失败，并把那条结构化错误取回来。
/// `kind`（`edits` / `fields` / `images`）与 `index`（0 起）就是页面标红草稿项的依据。
pub(crate) fn only_error(err: &str, kind: &str, index: usize) -> Value {
    let errors = errors_of(err);
    assert_eq!(
        errors.len(),
        1,
        "预期只有一条失败（{kind}[{index}]）: {errors:?}"
    );
    let e = &errors[0];
    assert_eq!(e["kind"], kind, "错误应属于 {kind} 这一组: {errors:?}");
    assert_eq!(
        e["index"], index,
        "下标应指回 {kind}[{index}]（0 起）: {errors:?}"
    );
    errors.into_iter().next().expect("已断言只有一条")
}

/// 一条结构化错误的原因文本（`message`）。
pub(crate) fn message_of(e: &Value) -> &str {
    e["message"]
        .as_str()
        .unwrap_or_else(|| panic!("errors[] 的每条都该有 message 字符串: {e}"))
}

/// 对象的键名（排序后），用来断言「恰好有这几个字段、没有多出来的」。
pub(crate) fn sorted_keys(v: &Value) -> Vec<String> {
    let mut keys: Vec<String> = v
        .as_object()
        .unwrap_or_else(|| panic!("应是对象: {v}"))
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

pub(crate) fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

/// 建一对 in/out 目录并返回 (app, read_root, write_root)。
pub(crate) fn setup(tag: &str) -> (PdfEdit, PathBuf, PathBuf) {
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

/// 跑一次应当失败的 `edit`，返回错误文本（`errors[]` 的 JSON 或参数校验消息）。
pub(crate) fn run_edit_err(app: &mut PdfEdit, args: Value) -> String {
    match app.call("edit", &args) {
        ToolOutcome::Error(e) => e,
        other => panic!("edit 应失败: {}", show(&other)),
    }
}

/// 从一次 `ToolOutcome` 里取错误文本（按 `ToolOutcome` 断言的用例用）。
pub(crate) fn error_message(out: &ToolOutcome) -> String {
    match out {
        ToolOutcome::Error(e) => e.clone(),
        _ => String::new(),
    }
}

pub(crate) fn show(out: &ToolOutcome) -> String {
    match out {
        ToolOutcome::Text(t) => format!("Text({t})"),
        ToolOutcome::Error(e) => format!("Error({e})"),
        ToolOutcome::Blob { name, .. } => format!("Blob({name})"),
    }
}

pub(crate) fn is_error(out: &ToolOutcome) -> bool {
    matches!(out, ToolOutcome::Error(_))
}

pub(crate) fn text_of(out: &ToolOutcome) -> String {
    match out {
        ToolOutcome::Text(t) => t.clone(),
        other => panic!("expected Text, got {}", show(other)),
    }
}

/// lopdf 从输出 PDF 第 1 页抽取出来的文字。
pub(crate) fn extract_pdf_text(path: &std::path::Path) -> String {
    let doc = lopdf::Document::load(path).expect("load output pdf");
    doc.extract_text(&[1]).unwrap_or_default()
}

/// 默认配置（不配 read_root / write_root）的插件实例。
pub(crate) fn app() -> PdfEdit {
    PdfEdit::from_config(Some(&json!({}))).expect("config")
}

pub(crate) fn inspect_value(app: &mut PdfEdit, path: &str) -> Value {
    let out = app.call("inspect", &json!({ "path": path }));
    assert!(!is_error(&out), "inspect 应成功: {}", show(&out));
    serde_json::from_str(&text_of(&out)).expect("inspect JSON")
}

/// 给一个路径跑 `inspect`，要求它成功，返回解析好的 JSON（测试里最常用的那一步）。
pub(crate) fn inspect_file(app: &mut PdfEdit, path: &std::path::Path) -> Value {
    let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(!is_error(&out), "inspect 应成功: {}", show(&out));
    serde_json::from_str(&text_of(&out)).expect("inspect JSON")
}

/// 不解 read_root 约束的 inspect（用来读 write_root 里的输出）。
pub(crate) fn inspect_any(path: &std::path::Path) -> Value {
    let mut app = PdfEdit::from_config(None).expect("config");
    let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(!is_error(&out), "inspect 应成功: {}", show(&out));
    serde_json::from_str(&text_of(&out)).expect("inspect JSON")
}

/// 页面内容流的 (operator, operands) 列表。
pub(crate) fn content_ops_of(path: &std::path::Path) -> Vec<(String, Vec<lopdf::Object>)> {
    let doc = lopdf::Document::load(path).expect("load");
    let page_id = *doc.get_pages().values().next().expect("page");
    let data = doc.get_page_content(page_id);
    let content = lopdf::content::Content::decode(&data).expect("decode content");
    content
        .operations
        .into_iter()
        .map(|o| (o.operator, o.operands))
        .collect()
}

pub(crate) fn operator_names(path: &std::path::Path) -> Vec<String> {
    content_ops_of(path).into_iter().map(|(op, _)| op).collect()
}

pub(crate) fn first_font_basefont(path: &std::path::Path) -> String {
    let doc = lopdf::Document::load(path).expect("load");
    let page_id = *doc.get_pages().values().next().expect("page");
    let fonts = doc.get_page_fonts(page_id).expect("fonts");
    let font = fonts.values().next().expect("a font");
    let base = font
        .get(b"BaseFont")
        .expect("BaseFont")
        .as_name()
        .expect("name");
    String::from_utf8_lossy(base).to_string()
}

/// hook 入口的失败信封：`ToolOutcome::Error` 的文本包成 `{"ok":false,…}`（退出 0、写 stdout）。
/// 逐项失败的 `errors[]` 原样保留 —— 网页端靠它按 `kind` + 下标标红；其余收成一条 `message`。
#[test]
fn failure_envelope_keeps_structured_errors_and_wraps_plain_text() {
    let structured = json!({
        "errors": [{ "message": "找不到目标文本", "kind": "edits", "index": 0 }]
    })
    .to_string();
    let envelope: Value =
        serde_json::from_str(&failure_envelope(&structured)).expect("信封是 JSON");
    assert_eq!(envelope["ok"], false, "{envelope}");
    assert_eq!(envelope["errors"][0]["kind"], "edits", "{envelope}");
    assert_eq!(envelope["errors"][0]["index"], 0, "{envelope}");
    assert_eq!(envelope["errors"][0]["message"], "找不到目标文本");

    // 整批级的纯文本（参数校验 / 目标已存在 / 打不开文件）：收成一条 message。
    let envelope: Value =
        serde_json::from_str(&failure_envelope("缺少参数 path")).expect("信封是 JSON");
    assert_eq!(envelope["ok"], false, "{envelope}");
    assert_eq!(envelope["message"], "缺少参数 path");
    assert!(
        envelope.get("errors").is_none(),
        "没有逐项失败就不该有 errors 键: {envelope}"
    );

    // 长得像信封但不是：`errors` 不是数组时不算逐项失败，整段原文进 message（别把原因丢掉）。
    let envelope: Value =
        serde_json::from_str(&failure_envelope("{\"errors\":1}")).expect("信封是 JSON");
    assert_eq!(envelope["ok"], false, "{envelope}");
    assert_eq!(envelope["message"], "{\"errors\":1}");
}
