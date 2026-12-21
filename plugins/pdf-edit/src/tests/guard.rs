//! 票 09 的测试：加密 / 权限受限 → 拒绝并区分原因；不可编辑页逐页 `reason` + `ocr_suggested`。
//! 只走外部接口：`inspect` / `edit` 的返回（错误消息里的稳定短语）与输出文件是否存在。

use super::*;
use crate::PdfEdit;
use serde_json::json;

fn error_text(out: &ToolOutcome) -> String {
    match out {
        ToolOutcome::Error(e) => e.clone(),
        other => panic!("expected Error, got {}", show(other)),
    }
}

fn app() -> PdfEdit {
    PdfEdit::from_config(Some(&json!({}))).expect("config")
}

#[test]
fn encrypted_pdf_is_rejected_by_inspect_and_edit() {
    let root = tmpdir("guard-encrypted");
    let path = root.join("encrypted.pdf");
    corpus::write_encrypted_pdf(&path);
    let mut app = app();

    let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(is_error(&out), "加密 PDF 的 inspect 应拒绝: {}", show(&out));
    let msg = error_text(&out);
    assert!(
        msg.contains("[permissions_deny_modify]"),
        "应给出「权限禁止修改」的稳定短语，实际：{msg}"
    );

    let target = root.join("out.pdf");
    let out = app.call(
        "edit",
        &json!({ "path": path.to_string_lossy(), "out": target.to_string_lossy() }),
    );
    assert!(is_error(&out), "加密 PDF 的 edit 应拒绝: {}", show(&out));
    let msg = error_text(&out);
    assert!(
        msg.contains("[permissions_deny_modify]"),
        "edit 应给出「权限禁止修改」的稳定短语，实际：{msg}"
    );
    assert!(!target.exists(), "被拒绝的 edit 不应生成输出文件");
}

#[test]
fn scanned_page_suggests_ocr_and_text_page_does_not() {
    let root = tmpdir("guard-ocr");
    let mut app = app();
    let inspect = |app: &mut PdfEdit, path: &std::path::Path| -> Value {
        let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
        assert!(!is_error(&out), "inspect 应成功: {}", show(&out));
        serde_json::from_str(&text_of(&out)).expect("inspect JSON")
    };

    // 扫描页：没有文字层但有图片 → 不可编辑 + reason 指引 OCR + ocr_suggested:true。
    let scanned = root.join("scanned.pdf");
    corpus::write_scanned_pdf(&scanned);
    let snap = inspect(&mut app, &scanned);
    let page = &snap["pages"][0];
    assert_eq!(page["editable"], false, "扫描页应判不可编辑");
    let reason = page["reason"].as_str().unwrap_or_default();
    assert!(!reason.is_empty(), "扫描页应给出非空 reason");
    assert!(
        reason.contains("OCR"),
        "reason 应提到 OCR，实际：{reason:?}"
    );
    assert!(
        reason.contains("ocr 插件"),
        "reason 应指引先用 ocr 插件做 OCR，实际：{reason:?}"
    );
    assert_eq!(
        page["ocr_suggested"], true,
        "扫描页应建议先由 ocr 插件做 OCR"
    );

    // 普通文字页：editable:true、reason 空串、ocr_suggested:false。
    let text = root.join("text.pdf");
    write_min_pdf(&text);
    let snap = inspect(&mut app, &text);
    let page = &snap["pages"][0];
    assert_eq!(page["editable"], true);
    assert_eq!(page["reason"], "");
    assert_eq!(page["ocr_suggested"], false, "有文字层的页不该建议 OCR");

    // 有文字层也有图片（write_image_pdf）：不算扫描页，仍不建议 OCR。
    let image = root.join("image.pdf");
    corpus::write_image_pdf(&image);
    let snap = inspect(&mut app, &image);
    let page = &snap["pages"][0];
    assert_eq!(page["editable"], true);
    assert_eq!(page["ocr_suggested"], false, "有文字层的图片页不该建议 OCR");
}

/// 页级解析失败（这里造的是 `/Pages /Count = 2` 但只有 1 页：第 1 页在 pdf_oxide 里取不到）
/// 不再让整个 `inspect` 失败：该页 `editable:false` + `reason`，第 0 页照常返回。
#[test]
fn page_level_parse_failure_marks_only_that_page_not_editable() {
    let root = tmpdir("guard-broken-page");
    let path = root.join("broken.pdf");
    write_min_pdf(&path);
    let mut doc = lopdf::Document::load(&path).expect("load");
    let catalog = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
    let pages_ref = doc
        .get_dictionary(catalog)
        .unwrap()
        .get(b"Pages")
        .unwrap()
        .as_reference()
        .unwrap();
    doc.get_dictionary_mut(pages_ref).unwrap().set("Count", 2);
    doc.save(&path).unwrap();

    let mut app = app();
    let out = app.call("inspect", &json!({ "path": path.to_string_lossy() }));
    assert!(
        !is_error(&out),
        "页级解析失败不应让 inspect 整体失败: {}",
        show(&out)
    );
    let snap: Value = serde_json::from_str(&text_of(&out)).expect("inspect JSON");
    assert_eq!(snap["page_count"], 2);

    let good = &snap["pages"][0];
    assert_eq!(good["editable"], true, "正常的第 0 页照常可编辑");
    assert_eq!(good["lines"][0]["text"], "Hello");

    let broken = &snap["pages"][1];
    assert_eq!(broken["editable"], false, "取不到的第 1 页应判不可编辑");
    let reason = broken["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("页解析失败"),
        "reason 应写清解析失败，实际：{reason:?}"
    );
    assert!(
        broken["lines"].as_array().expect("lines").is_empty(),
        "解析失败的页不应有文字行"
    );
    assert_eq!(
        broken["ocr_suggested"], false,
        "解析失败的页不按扫描页建议 OCR"
    );
}

#[test]
fn manifest_declares_ocr_suggested_and_encryption_refusal() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../package/manifest.json")).expect("manifest JSON");
    let caps = manifest["capabilities"].as_array().expect("capabilities");
    let inspect = caps
        .iter()
        .find(|c| c["name"] == "inspect")
        .expect("inspect capability");
    let page = &inspect["outputSchema"]["properties"]["pages"]["items"]["properties"];
    assert_eq!(
        page["ocr_suggested"]["type"], "boolean",
        "inspect outputSchema 的 page 对象应声明 ocr_suggested"
    );
    let inspect_desc = inspect["desc"].as_str().unwrap_or_default();
    assert!(
        inspect_desc.contains("加密") && inspect_desc.contains("拒绝"),
        "inspect desc 应说明加密 / 权限受限的 PDF 会被拒绝并给出原因"
    );
    assert!(
        inspect_desc.contains("ocr 插件"),
        "inspect desc 应说明扫描页建议由 ocr 插件先做 OCR"
    );

    let edit = caps
        .iter()
        .find(|c| c["name"] == "edit")
        .expect("edit capability");
    let edit_desc = edit["desc"].as_str().unwrap_or_default();
    assert!(
        edit_desc.contains("需要密码") && edit_desc.contains("权限禁止修改"),
        "edit desc 应说明加密 / 权限受限的 PDF 会被拒绝并给出原因"
    );
}

#[test]
fn encryption_reasons_are_distinguishable() {
    let root = tmpdir("guard-reasons");
    let mut app = app();

    // 空用户密码打不开（用户密码 "secret"）→ 需要密码。
    let pwd = root.join("password.pdf");
    corpus::write_encrypted_password_pdf(&pwd);
    // 空用户密码能打开，但 /P 不含「modify contents」位 → 权限禁止修改。
    let deny = root.join("deny.pdf");
    corpus::write_encrypted_pdf(&deny);
    // 空用户密码能打开、/P 也允许修改，但文件仍是加密的 → 不做解密后写回。
    let modifiable = root.join("modifiable.pdf");
    corpus::write_encrypted_modifiable_pdf(&modifiable);

    let need_password = error_text(&app.call("inspect", &json!({ "path": pwd.to_string_lossy() })));
    let deny_modify = error_text(&app.call("inspect", &json!({ "path": deny.to_string_lossy() })));
    let no_writeback =
        error_text(&app.call("inspect", &json!({ "path": modifiable.to_string_lossy() })));

    assert!(
        need_password.contains("[need_password]") && need_password.contains("需要密码"),
        "非空用户密码的加密文件应报「需要密码」，实际：{need_password}"
    );
    assert!(
        deny_modify.contains("[permissions_deny_modify]") && deny_modify.contains("权限禁止修改"),
        "/P 不含 modify contents 位应报「权限禁止修改」，实际：{deny_modify}"
    );
    assert!(
        no_writeback.contains("[encrypted_no_writeback]"),
        "空密码可开且权限允许修改的加密文件应报「不做解密后写回」，实际：{no_writeback}"
    );
    // 三条原因互不相同（调用方能靠消息区分属于哪一种）。
    assert_ne!(need_password, deny_modify);
    assert_ne!(deny_modify, no_writeback);
    assert_ne!(need_password, no_writeback);

    // edit 同样按原因拒绝，且都不生成输出文件。
    for (name, src, code) in [
        ("password-out.pdf", &pwd, "[need_password]"),
        ("deny-out.pdf", &deny, "[permissions_deny_modify]"),
        (
            "modifiable-out.pdf",
            &modifiable,
            "[encrypted_no_writeback]",
        ),
    ] {
        let target = root.join(name);
        let out = app.call(
            "edit",
            &json!({ "path": src.to_string_lossy(), "out": target.to_string_lossy() }),
        );
        let msg = error_text(&out);
        assert!(msg.contains(code), "edit 应报 {code}，实际：{msg}");
        assert!(!target.exists(), "被拒绝的 edit 不应生成输出文件：{name}");
    }
}
