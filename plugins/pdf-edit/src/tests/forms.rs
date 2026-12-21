//! 07 表单：`inspect` 的字段清单 + `edit` 改已有字段值（不拍平、不新增字段）。
//!
//! 只测外部行为：调 `inspect` / `edit` 看 JSON，再读输出文件做结构校验。

use super::*;

// ---------- 测试辅助（只读输出文件，不碰插件内部） ----------

/// 把 `corpus::write_form_pdf` 放进 read_root，返回 (app, read_root, write_root)。
fn form_app(tag: &str) -> (PdfEdit, PathBuf, PathBuf) {
    let root = tmpdir(tag);
    let read_root = root.join("in");
    let write_root = root.join("out");
    fs::create_dir_all(&read_root).unwrap();
    fs::create_dir_all(&write_root).unwrap();
    corpus::write_form_pdf(&read_root.join("form.pdf"));
    let app = PdfEdit::from_config(Some(&serde_json::json!({
        "read_root": read_root.to_string_lossy(),
        "write_root": write_root.to_string_lossy(),
    })))
    .expect("config");
    (app, read_root, write_root)
}

/// 跑一次应该成功的 `edit`，返回输出 JSON。
fn run_edit(app: &mut PdfEdit, args: Value) -> Value {
    let out = app.call("edit", &args);
    assert!(!is_error(&out), "edit 应成功: {}", show(&out));
    serde_json::from_str(&text_of(&out)).expect("edit JSON")
}

/// 跑一次应该失败的 `edit`，返回错误文本（`errors[]` 的 JSON 或参数校验消息）。
fn run_edit_err(app: &mut PdfEdit, args: Value) -> String {
    let out = app.call("edit", &args);
    assert!(is_error(&out), "edit 应失败: {}", show(&out));
    match out {
        ToolOutcome::Error(e) => e,
        other => panic!("expected Error, got {}", show(&other)),
    }
}

/// 页面的 `/Annots` 数组长度。
fn annots_len(doc: &lopdf::Document) -> usize {
    let page_id = *doc.get_pages().values().next().expect("a page");
    let page = doc.get_dictionary(page_id).expect("page dict");
    page.get(b"Annots")
        .expect("Annots")
        .as_array()
        .expect("Annots array")
        .len()
}

/// 按 `/T` 找 Widget/字段合的字典。
fn widget_of<'a>(doc: &'a lopdf::Document, field_name: &str) -> &'a lopdf::Dictionary {
    let page_id = *doc.get_pages().values().next().expect("a page");
    let page = doc.get_dictionary(page_id).expect("page dict");
    let annots = page
        .get(b"Annots")
        .expect("Annots")
        .as_array()
        .expect("array");
    for item in annots {
        if let lopdf::Object::Reference(id) = item {
            let dict = doc.get_dictionary(*id).expect("annot dict");
            if let Ok(t) = dict.get(b"T") {
                if String::from_utf8_lossy(t.as_str().expect("/T string")) == field_name {
                    return dict;
                }
            }
        }
    }
    panic!("字段 {field_name} 不在 /Annots 里");
}

/// 字典里 Name 值转字符串。
fn name_value(dict: &lopdf::Dictionary, key: &[u8]) -> String {
    let bytes = dict
        .get(key)
        .unwrap_or_else(|_| panic!("missing key {}", String::from_utf8_lossy(key)))
        .as_name()
        .expect("name value");
    String::from_utf8_lossy(bytes).to_string()
}

/// `/AcroForm /NeedAppearances`。
fn need_appearances(doc: &lopdf::Document) -> bool {
    let catalog = doc.catalog().expect("catalog");
    let acro = catalog.get(b"AcroForm").expect("AcroForm");
    let acro = match acro {
        lopdf::Object::Reference(id) => doc.get_object(*id).expect("acro ref"),
        other => other,
    };
    acro.as_dict()
        .expect("AcroForm dict")
        .get(b"NeedAppearances")
        .expect("NeedAppearances")
        .as_bool()
        .expect("bool")
}

// ---------- 局部语料：/AP /N 状态名 + [显示值, 导出值] 的 /Opt ----------

/// 一页 PDF：只有一个勾选框，`/AP /N` 里除 `/Off` 之外的状态名是 `On`。
fn write_checkbox_with_ap_on_state(path: &Path) {
    use lopdf::{dictionary, Document, Object};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let appearance = dictionary! { "Type" => "XObject", "Subtype" => "Form" };
    let cb_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Btn",
        "T" => Object::string_literal("agree2"),
        "V" => "Off",
        "AS" => "Off",
        "AP" => dictionary! {
            "N" => dictionary! { "On" => appearance.clone(), "Off" => appearance },
        },
        "Rect" => vec![72.into(), 600.into(), 96.into(), 624.into()],
        "P" => page_id,
    });
    let acro_id = doc.add_object(dictionary! {
        "Fields" => vec![cb_id.into()],
        "NeedAppearances" => true,
    });
    doc.objects.insert(
        pages_id,
        lopdf::Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1,
        }),
    );
    if let Some(lopdf::Object::Dictionary(page)) = doc.objects.get_mut(&page_id) {
        page.set("Annots", vec![cb_id.into()]);
    }
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    if let Some(lopdf::Object::Dictionary(catalog)) = doc.objects.get_mut(&catalog_id) {
        catalog.set("AcroForm", acro_id);
    }
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save checkbox pdf");
}

/// 一页 PDF：只有一个下拉，`/Opt` 是 `[显示值, 导出值]` 数组形式。
fn write_choice_with_display_export_opt(path: &Path) {
    use lopdf::{dictionary, Document, Object};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let ch_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Ch",
        "T" => Object::string_literal("plan"),
        "Opt" => vec![
            Object::Array(vec![
                Object::string_literal("Free Label"),
                Object::string_literal("F"),
            ]),
            Object::Array(vec![
                Object::string_literal("Pro Label"),
                Object::string_literal("P"),
            ]),
        ],
        "V" => Object::string_literal("F"),
        "Rect" => vec![72.into(), 560.into(), 200.into(), 584.into()],
        "P" => page_id,
    });
    let acro_id = doc.add_object(dictionary! {
        "Fields" => vec![ch_id.into()],
        "NeedAppearances" => true,
    });
    doc.objects.insert(
        pages_id,
        lopdf::Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1,
        }),
    );
    if let Some(lopdf::Object::Dictionary(page)) = doc.objects.get_mut(&page_id) {
        page.set("Annots", vec![ch_id.into()]);
    }
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    if let Some(lopdf::Object::Dictionary(catalog)) = doc.objects.get_mut(&catalog_id) {
        catalog.set("AcroForm", acro_id);
    }
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save choice pdf");
}

/// 一页 PDF：字段与 Widget 分开——`/FT` `/T` `/V` 都在 Widget 的 `/Parent` 字段字典上。
fn write_parent_inherited_field_pdf(path: &Path) {
    use lopdf::{dictionary, Document, Object};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let field_id = doc.add_object(dictionary! {
        "FT" => "Tx",
        "T" => Object::string_literal("parent_name"),
        "V" => Object::string_literal("Old"),
    });
    let widget_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "Parent" => field_id,
        "Rect" => vec![72.into(), 640.into(), 300.into(), 664.into()],
        "P" => page_id,
    });
    let acro_id = doc.add_object(dictionary! {
        "Fields" => vec![field_id.into()],
        "NeedAppearances" => true,
    });
    doc.objects.insert(
        pages_id,
        lopdf::Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1,
        }),
    );
    if let Some(lopdf::Object::Dictionary(page)) = doc.objects.get_mut(&page_id) {
        page.set("Annots", vec![widget_id.into()]);
    }
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    if let Some(lopdf::Object::Dictionary(catalog)) = doc.objects.get_mut(&catalog_id) {
        catalog.set("AcroForm", acro_id);
    }
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save parent-inherited field pdf");
}

// ---------- 1. inspect 字段清单 ----------

#[test]
fn inspect_lists_acroform_fields_in_annots_order() {
    let root = tmpdir("form-inspect");
    let path = root.join("form.pdf");
    corpus::write_form_pdf(&path);

    let snap = inspect_any(&path);
    let fields = snap["pages"][0]["fields"]
        .as_array()
        .expect("pages[0].fields 应是数组");
    assert_eq!(fields.len(), 3, "三个字段：文本 + 勾选框 + 下拉");

    // id 形如 p<页>-f<序号>，序号 = 该页 /Annots 里 Widget 的出现顺序。
    assert_eq!(fields[0]["id"], "p0-f0");
    assert_eq!(fields[0]["name"], "name");
    assert_eq!(fields[0]["type"], "text");
    assert_eq!(fields[0]["value"], "Alice");
    assert_eq!(
        fields[0]["bbox"],
        serde_json::json!([72.0, 128.0, 228.0, 24.0]),
        "/Rect [72 640 300 664] → [x, y, w, h]，再按页高 792 翻成左上原点：\
         y = 792 − 640 − 24 = 128"
    );

    assert_eq!(fields[1]["id"], "p0-f1");
    assert_eq!(fields[1]["name"], "agree");
    assert_eq!(fields[1]["type"], "checkbox");
    assert_eq!(fields[1]["value"], false, "/V 是 /Off → false");
    assert_eq!(
        fields[1]["bbox"],
        serde_json::json!([72.0, 168.0, 24.0, 24.0]),
        "/Rect [72 600 96 624] → [72, 600, 24, 24]，左上原点 y = 792 − 600 − 24 = 168"
    );

    assert_eq!(fields[2]["id"], "p0-f2");
    assert_eq!(fields[2]["name"], "plan");
    assert_eq!(fields[2]["type"], "choice");
    assert_eq!(fields[2]["value"], "Pro", "下拉当前选中项");
    assert_eq!(
        fields[2]["bbox"],
        serde_json::json!([72.0, 208.0, 128.0, 24.0]),
        "/Rect [72 560 200 584] → [72, 560, 128, 24]，左上原点 y = 792 − 560 − 24 = 208"
    );
}

#[test]
fn field_inherits_ft_t_v_from_parent_and_value_lands_on_the_field_dict() {
    let root = tmpdir("form-parent");
    let path = root.join("in.pdf");
    write_parent_inherited_field_pdf(&path);

    // inspect：/FT /T /V 从 /Parent 继承解出来。
    let snap = inspect_any(&path);
    let field = &snap["pages"][0]["fields"][0];
    assert_eq!(field["id"], "p0-f0");
    assert_eq!(field["name"], "parent_name", "/T 从 /Parent 继承");
    assert_eq!(field["type"], "text", "/FT 从 /Parent 继承");
    assert_eq!(field["value"], "Old", "/V 从 /Parent 继承");

    // edit：/V 写到字段字典（/Parent），不是 Widget 自己。
    let out_path = root.join("out.pdf");
    let mut app = PdfEdit::from_config(None).expect("config");
    let result = run_edit(
        &mut app,
        serde_json::json!({
            "path": path.to_string_lossy(),
            "out": out_path.to_string_lossy(),
            "fields": [{ "id": "p0-f0", "value": "New" }],
        }),
    );
    assert_eq!(result["fields"], 1);

    let doc = lopdf::Document::load(&out_path).expect("load output");
    let page_id = *doc.get_pages().values().next().expect("a page");
    let page = doc.get_dictionary(page_id).expect("page dict");
    let annots = page
        .get(b"Annots")
        .expect("Annots")
        .as_array()
        .expect("array");
    let widget = match &annots[0] {
        lopdf::Object::Reference(id) => doc.get_dictionary(*id).expect("widget dict"),
        other => panic!("widget 应是间接引用: {other:?}"),
    };
    let parent_id = widget
        .get(b"Parent")
        .expect("/Parent")
        .as_reference()
        .expect("/Parent 引用");
    let parent = doc.get_dictionary(parent_id).expect("parent dict");
    assert_eq!(
        parent.get(b"V").expect("/V").as_str().expect("string"),
        b"New",
        "/V 落在字段字典上"
    );
    assert!(widget.get(b"V").is_err(), "Widget 自己不该多出 /V");
    assert_eq!(annots.len(), 1, "Widget 注释还在（没拍平）");
    assert_eq!(
        inspect_any(&out_path)["pages"][0]["fields"][0]["value"],
        "New"
    );
}

// ---------- 1b. inspect 的 choice 字段带 options: [{value, label}] ----------

/// 一页 PDF，只有一个下拉字段，`/Opt` 由调用方给（`None` = 不写 `/Opt`）。
fn write_choice_pdf(path: &Path, opt: Option<lopdf::Object>) {
    use lopdf::{dictionary, Document, Object};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let mut choice = dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Ch",
        "T" => Object::string_literal("plan"),
        "Rect" => vec![72.into(), 560.into(), 200.into(), 584.into()],
        "P" => page_id,
    };
    if let Some(opt) = opt {
        choice.set("Opt", opt);
    }
    let ch_id = doc.add_object(choice);
    let acro_id = doc.add_object(dictionary! {
        "Fields" => vec![ch_id.into()],
        "NeedAppearances" => true,
    });
    doc.objects.insert(
        pages_id,
        lopdf::Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1,
        }),
    );
    if let Some(lopdf::Object::Dictionary(page)) = doc.objects.get_mut(&page_id) {
        page.set("Annots", vec![ch_id.into()]);
    }
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    if let Some(lopdf::Object::Dictionary(catalog)) = doc.objects.get_mut(&catalog_id) {
        catalog.set("AcroForm", acro_id);
    }
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save choice pdf");
}

#[test]
fn inspect_choice_options_pair_export_value_with_display_label() {
    // /Opt = [["Free Label", "F"], ["Pro Label", "P"]]：value 是导出值，label 是显示值。
    let root = tmpdir("form-choice-options-pairs");
    let path = root.join("in.pdf");
    write_choice_with_display_export_opt(&path);

    let snap = inspect_any(&path);
    let field = &snap["pages"][0]["fields"][0];
    assert_eq!(field["type"], "choice");
    assert_eq!(field["value"], "F", "当前值取导出值");
    assert_eq!(
        field["options"],
        serde_json::json!([
            { "value": "F", "label": "Free Label" },
            { "value": "P", "label": "Pro Label" },
        ])
    );
}

#[test]
fn inspect_choice_options_string_items_use_the_string_for_both() {
    // 语料 /Opt = ["Free", "Pro"]：字符串元素 value == label。
    let root = tmpdir("form-choice-options-strings");
    let path = root.join("form.pdf");
    corpus::write_form_pdf(&path);

    let snap = inspect_any(&path);
    let field = &snap["pages"][0]["fields"][2];
    assert_eq!(field["type"], "choice");
    assert_eq!(
        field["options"],
        serde_json::json!([
            { "value": "Free", "label": "Free" },
            { "value": "Pro", "label": "Pro" },
        ])
    );
}

#[test]
fn inspect_non_choice_fields_carry_an_empty_options_array() {
    // 文本 / 勾选框：options 恒为 []（空数组，不是缺省 null），页面按 type 判断就够了。
    let root = tmpdir("form-options-non-choice");
    let path = root.join("form.pdf");
    corpus::write_form_pdf(&path);

    let snap = inspect_any(&path);
    let fields = snap["pages"][0]["fields"].as_array().expect("fields");
    assert_eq!(fields[0]["type"], "text");
    assert_eq!(fields[0]["options"], serde_json::json!([]));
    assert_eq!(fields[1]["type"], "checkbox");
    assert_eq!(fields[1]["options"], serde_json::json!([]));
}

#[test]
fn inspect_choice_with_missing_or_unusable_opt_gets_empty_options() {
    use lopdf::Object;

    // /Opt 缺失 → options: []，value 仍是 null（没有 /V）。
    let root = tmpdir("form-options-missing-opt");
    let missing = root.join("missing.pdf");
    write_choice_pdf(&missing, None);
    let snap = inspect_any(&missing);
    let field = &snap["pages"][0]["fields"][0];
    assert_eq!(field["type"], "choice");
    assert_eq!(
        field["options"],
        serde_json::json!([]),
        "/Opt 缺失 → 空数组"
    );
    assert_eq!(field["value"], serde_json::Value::Null);

    // /Opt 不是数组（写成了字符串）→ 同样是 []，不报错、不崩。
    let broken = root.join("broken.pdf");
    write_choice_pdf(&broken, Some(Object::string_literal("not-an-array")));
    let snap = inspect_any(&broken);
    assert_eq!(
        snap["pages"][0]["fields"][0]["options"],
        serde_json::json!([]),
        "/Opt 非法 → 空数组"
    );

    // /Opt 数组里混进解不出文本的元素 → 只跳那一项，其余照出。
    let mixed = root.join("mixed.pdf");
    write_choice_pdf(
        &mixed,
        Some(Object::Array(vec![
            Object::string_literal("Free"),
            Object::Integer(7),
            Object::Array(vec![
                Object::string_literal("Pro Label"),
                Object::string_literal("P"),
            ]),
        ])),
    );
    let snap = inspect_any(&mixed);
    assert_eq!(
        snap["pages"][0]["fields"][0]["options"],
        serde_json::json!([
            { "value": "Free", "label": "Free" },
            { "value": "P", "label": "Pro Label" },
        ]),
        "解不出文本的 /Opt 项跳过，其余照出"
    );
}

// ---------- 2. edit 改文本字段 ----------

#[test]
fn edit_sets_text_field_value_and_keeps_the_form_interactive() {
    let (mut app, _in, write_root) = form_app("form-text-edit");

    let result = run_edit(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "fields": [{ "id": "p0-f0", "value": "张三" }],
        }),
    );
    assert_eq!(result["fields"], 1, "成功改了 1 个字段");

    // 重新读回 PDF：/V 是新值，/FT 与 /Annots 都还在（没被拍平）。
    let out_path = write_root.join("form.pdf");
    let doc = lopdf::Document::load(&out_path).expect("load output");
    let widget = widget_of(&doc, "name");
    assert_eq!(
        widget
            .get(b"V")
            .expect("/V")
            .as_str()
            .expect("string bytes"),
        &[0xFEu8, 0xFF, 0x5F, 0x20, 0x4E, 0x09][..],
        "“张三”按 PDF 文本字符串标准写成 UTF-16BE + BOM"
    );
    assert_eq!(name_value(widget, b"FT"), "Tx", "/FT 不变");
    assert_eq!(annots_len(&doc), 3, "/Annots 还在、没被拍平");
    assert_eq!(need_appearances(&doc), true, "/NeedAppearances 置 true");

    // inspect 再读，value 是新值。
    let snap = inspect_any(&out_path);
    assert_eq!(snap["pages"][0]["fields"][0]["value"], "张三");
    assert_eq!(snap["pages"][0]["fields"][0]["type"], "text");
}

// ---------- 3. edit 勾选框 ----------

#[test]
fn edit_toggles_checkbox_and_keeps_v_and_as_in_sync() {
    let (mut app, _in, write_root) = form_app("form-checkbox");

    // 勾上：语料没有 /AP /N → 开状态用 /Yes。
    let result = run_edit(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "fields": [{ "name": "agree", "value": true }],
        }),
    );
    assert_eq!(result["fields"], 1);
    let out_path = write_root.join("form.pdf");
    let doc = lopdf::Document::load(&out_path).expect("load output");
    let widget = widget_of(&doc, "agree");
    assert_eq!(name_value(widget, b"V"), "Yes", "/V 用开状态名");
    assert_eq!(name_value(widget, b"AS"), "Yes", "/AS 与 /V 同步");
    assert_eq!(
        inspect_any(&out_path)["pages"][0]["fields"][1]["value"],
        true
    );

    // 关掉：/V 与 /AS 都回 /Off。
    let mut free = PdfEdit::from_config(None).expect("config");
    let off_path = write_root.join("off.pdf");
    let result = run_edit(
        &mut free,
        serde_json::json!({
            "path": out_path.to_string_lossy(),
            "out": off_path.to_string_lossy(),
            "fields": [{ "id": "p0-f1", "value": false }],
        }),
    );
    assert_eq!(result["fields"], 1);
    let doc = lopdf::Document::load(&off_path).expect("load output");
    let widget = widget_of(&doc, "agree");
    assert_eq!(name_value(widget, b"V"), "Off");
    assert_eq!(name_value(widget, b"AS"), "Off");
    assert_eq!(
        inspect_any(&off_path)["pages"][0]["fields"][1]["value"],
        false
    );
}

#[test]
fn edit_checkbox_takes_the_on_state_from_ap_n() {
    let root = tmpdir("form-ap-state");
    let path = root.join("form.pdf");
    write_checkbox_with_ap_on_state(&path);
    let out_path = root.join("out.pdf");

    let mut app = PdfEdit::from_config(None).expect("config");
    let result = run_edit(
        &mut app,
        serde_json::json!({
            "path": path.to_string_lossy(),
            "out": out_path.to_string_lossy(),
            "fields": [{ "name": "agree2", "value": true }],
        }),
    );
    assert_eq!(result["fields"], 1);

    let doc = lopdf::Document::load(&out_path).expect("load output");
    let widget = widget_of(&doc, "agree2");
    assert_eq!(
        name_value(widget, b"V"),
        "On",
        "/AP /N 里除 /Off 之外的状态名当开值"
    );
    assert_eq!(name_value(widget, b"AS"), "On");
}

// ---------- 4. edit 下拉 ----------

#[test]
fn edit_selects_choice_option_and_rejects_values_outside_opt() {
    let (mut app, _in, write_root) = form_app("form-choice");

    // /Opt = ["Free", "Pro"]，选第一项 Free。
    let result = run_edit(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "fields": [{ "id": "p0-f2", "value": "Free" }],
        }),
    );
    assert_eq!(result["fields"], 1);
    let out_path = write_root.join("form.pdf");
    let doc = lopdf::Document::load(&out_path).expect("load output");
    let widget = widget_of(&doc, "plan");
    assert_eq!(
        widget.get(b"V").expect("/V").as_str().expect("string"),
        b"Free"
    );
    assert_eq!(
        widget.get(b"I").expect("/I").as_i64().expect("int"),
        0,
        "/I 是选中项在 /Opt 里的下标"
    );
    assert_eq!(
        inspect_any(&out_path)["pages"][0]["fields"][2]["value"],
        "Free"
    );

    // 不在 /Opt 里 → 报错进 errors[]，输出文件不生成。
    let mut free = PdfEdit::from_config(None).expect("config");
    let bad_path = write_root.join("bad.pdf");
    let err = run_edit_err(
        &mut free,
        serde_json::json!({
            "path": out_path.to_string_lossy(),
            "out": bad_path.to_string_lossy(),
            "fields": [{ "id": "p0-f2", "value": "Enterprise" }],
        }),
    );
    assert!(err.contains("errors"), "错误应是 errors[] 形状: {err}");
    assert!(err.contains("Enterprise"), "错误里应点名非法值: {err}");
    assert!(!bad_path.exists(), "失败时输出文件不生成");
}

#[test]
fn edit_choice_reads_display_export_pairs_in_opt() {
    let root = tmpdir("form-choice-pairs");
    let path = root.join("in.pdf");
    write_choice_with_display_export_opt(&path);

    let mut app = PdfEdit::from_config(None).expect("config");

    // 给导出值 P → 选中第 2 项（下标 1）。
    let out_path = root.join("out.pdf");
    let result = run_edit(
        &mut app,
        serde_json::json!({
            "path": path.to_string_lossy(),
            "out": out_path.to_string_lossy(),
            "fields": [{ "name": "plan", "value": "P" }],
        }),
    );
    assert_eq!(result["fields"], 1);
    let doc = lopdf::Document::load(&out_path).expect("load output");
    let widget = widget_of(&doc, "plan");
    assert_eq!(
        widget.get(b"V").expect("/V").as_str().expect("string"),
        b"P",
        "/V 存导出值"
    );
    assert_eq!(widget.get(b"I").expect("/I").as_i64().expect("int"), 1);

    // 给显示值 Pro Label → 也认，/V 仍写导出值 P。
    let out2 = root.join("out2.pdf");
    let result = run_edit(
        &mut app,
        serde_json::json!({
            "path": path.to_string_lossy(),
            "out": out2.to_string_lossy(),
            "fields": [{ "name": "plan", "value": "Pro Label" }],
        }),
    );
    assert_eq!(result["fields"], 1);
    let doc = lopdf::Document::load(&out2).expect("load output");
    let widget = widget_of(&doc, "plan");
    assert_eq!(
        widget.get(b"V").expect("/V").as_str().expect("string"),
        b"P",
        "/V 存导出值，不是显示值"
    );
}

// ---------- 5. 找不到字段 ----------

#[test]
fn edit_reports_unknown_field_and_writes_nothing() {
    let (mut app, _in, write_root) = form_app("form-missing");
    let out_path = write_root.join("form.pdf");

    // id 不存在。
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "fields": [{ "id": "p0-f9", "value": "x" }],
        }),
    );
    assert!(err.contains("errors"), "错误应是 errors[] 形状: {err}");
    assert!(err.contains("p0-f9"), "错误里应点名找不到的 id: {err}");
    assert!(!out_path.exists(), "失败时输出文件不生成");

    // name 不存在。
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "fields": [{ "name": "no-such-field", "value": "x" }],
        }),
    );
    assert!(err.contains("errors"), "错误应是 errors[] 形状: {err}");
    assert!(err.contains("no-such-field"));
    assert!(!out_path.exists(), "失败时输出文件不生成");

    // id 与 name 都给 / 都不给 → 参数校验报错。
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "fields": [{ "id": "p0-f0", "name": "name", "value": "x" }],
        }),
    );
    assert!(err.contains("id") && err.contains("name"), "{err}");
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "fields": [{ "value": "x" }],
        }),
    );
    assert!(err.contains("id") && err.contains("name"), "{err}");
    assert!(!out_path.exists(), "失败时输出文件不生成");
}

// ---------- 6. edits + fields 原子 ----------

#[test]
fn edit_applies_text_edits_and_fields_in_one_atomic_batch() {
    let (mut app, _in, write_root) = form_app("form-atomic");
    let out_path = write_root.join("form.pdf");

    // edits 里找不到目标文本 → 字段也不落盘。
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "edits": [{ "find": "不存在的文字", "text": "x" }],
            "fields": [{ "name": "agree", "value": true }],
        }),
    );
    assert!(err.contains("errors"), "错误应是 errors[] 形状: {err}");
    assert!(!out_path.exists(), "edits 失败时字段也不落盘");

    // 反过来：字段值非法 → 正文改动也不落盘。
    let err = run_edit_err(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "edits": [{ "find": "Form page", "text": "Form P2" }],
            "fields": [{ "id": "p0-f2", "value": "Enterprise" }],
        }),
    );
    assert!(err.contains("errors"), "错误应是 errors[] 形状: {err}");
    assert!(!out_path.exists(), "字段失败时正文也不落盘");

    // 都合法 → 正文与字段一起落盘。
    let result = run_edit(
        &mut app,
        serde_json::json!({
            "path": "form.pdf",
            "edits": [{ "find": "Form page", "text": "Form P2" }],
            "fields": [{ "id": "p0-f0", "value": "Bob" }],
        }),
    );
    assert_eq!(result["edits"], 1, "正文改了一处");
    assert_eq!(result["fields"], 1, "改了一个字段");

    let snap = inspect_any(&out_path);
    assert_eq!(snap["pages"][0]["lines"][0]["text"], "Form P2", "正文改了");
    assert_eq!(snap["pages"][0]["fields"][0]["value"], "Bob", "字段也改了");
}
