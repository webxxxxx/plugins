//! 票 09：文字与样式草稿的预判——粗体只给标准 14 字体（Helvetica / Times-Roman / Courier 及其变体）。

use super::*;
use serde_json::json;
use std::path::Path;

/// 给一个路径跑 `inspect`，要求它成功，返回解析好的 JSON。
fn inspect_path(path: &Path) -> Value {
    let mut app = app();
    let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(!is_error(&out), "inspect 应成功: {}", show(&out));
    serde_json::from_str(&text_of(&out)).expect("inspect JSON")
}

/// 一行文字（`lines[0]`）的 `font` 是不是标准 14 字体。
fn standard_14(font: &str) -> bool {
    matches!(
        font,
        "Helvetica"
            | "Helvetica-Bold"
            | "Helvetica-Oblique"
            | "Helvetica-BoldOblique"
            | "Times-Roman"
            | "Times-Bold"
            | "Times-Italic"
            | "Times-BoldItalic"
            | "Courier"
            | "Courier-Bold"
            | "Courier-Oblique"
            | "Courier-BoldOblique"
    )
}

/// 该行的粗体开关是否为真：页面侧的预判规则，等于标准 14。
fn bold_allowed(line: &Value) -> bool {
    standard_14(line["font"].as_str().unwrap_or_default())
}

/// 粗体只给标准 14 字体的行：Helvetica-Noto / DejaVu 预判为 false。
#[test]
fn bold_allowed_only_for_standard_14() {
    for basefont in [
        "Helvetica",
        "Times-Roman",
        "Courier",
        "Helvetica-Bold",
        "Times-Bold",
        "Courier-Bold",
        "Helvetica-Noto",
        "DejaVu",
    ] {
        let dir = tmpdir("style-guess");
        let path = dir.join(format!("{basefont}.pdf"));
        write_pdf_with_basefont(&path, basefont);
        let doc = inspect_path(&path);
        let line = &doc["pages"][0]["lines"][0];
        assert_eq!(
            line["font"].as_str().unwrap(),
            basefont,
            "font 是 {basefont}"
        );
        let expected = standard_14(basefont);
        assert_eq!(
            bold_allowed(line),
            expected,
            "{basefont}: 粗体预判 = {expected}"
        );
    }
}

/// 字号是数值：页面侧的字号输入控件直接接受正数。
#[test]
fn font_size_is_a_positive_number() {
    let dir = tmpdir("style-guess");
    let path = dir.join("size.pdf");
    write_min_pdf(&path);
    let doc = inspect_path(&path);
    let line = &doc["pages"][0]["lines"][0];
    assert_eq!(line["font_size"].as_f64().unwrap(), 12.0, "min pdf Tf 12");
}

/// 颜色是 `#rrggbb`：页面侧的颜色选择器出 hex（3 位是 hash 选择器的事，插件只认 6 位）。
#[test]
fn color_is_a_hex_string() {
    assert!(is_color("#ff0000"));
    assert!(!is_color("#z1z1z1"));
    assert!(!is_color("#ff00"));
}

fn is_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' {
        return false;
    }
    let hex = &s[1..];
    hex.chars().all(|c| c.is_ascii_hexdigit())
}
