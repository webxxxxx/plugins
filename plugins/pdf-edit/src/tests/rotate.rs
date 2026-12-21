//! 票 08：`inspect` 每页的 `rotate`（度）—— 页面靠它判断哪页要关闭叠框点选。
//!
//! 只走外部接口：调 `inspect` 看返回 JSON，外加 manifest 的 schema 断言。

use super::*;
use crate::PdfEdit;
use serde_json::json;

/// 该页的 `rotate`；`null` 表示读不到（此时 width/height 也应是 null）。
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
        corpus::write_rotate_pdf(&path, Some(angle), None);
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
    corpus::write_rotate_pdf(&inherited, None, Some(90));
    let snap = inspect_file(&mut app, &inherited);
    assert_eq!(
        rotate_of(&snap["pages"][0]),
        90,
        "应沿 /Parent 继承 /Rotate: {}",
        snap["pages"][0]
    );

    // 页上的 /Rotate 盖过 /Parent 的。
    let overridden = root.join("overridden.pdf");
    corpus::write_rotate_pdf(&overridden, Some(270), Some(90));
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
        corpus::write_rotate_pdf(&path, Some(raw), None);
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
    corpus::write_rotate_pdf(&bogus, Some(45), None);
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
    let types: Vec<&str> = rotate["type"]
        .as_array()
        .unwrap_or_else(|| {
            panic!("pages[].rotate 的 type 应是数组（integer 与 null 都收）: {rotate}")
        })
        .iter()
        .map(|v| v.as_str().expect("type 项是字符串"))
        .collect();
    assert!(
        types.contains(&"integer") && types.contains(&"null"),
        "pages[].rotate 应声明 integer（读不到页结构时 null，与 width/height 同一条纪律）: {rotate}"
    );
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
