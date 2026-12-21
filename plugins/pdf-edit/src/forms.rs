//! AcroForm 表单：`inspect` 的字段清单 + `edit` 改已有字段值。
//!
//! 只读写字段字典上的 `/V` `/AS` `/I` 与 `/AcroForm /NeedAppearances`：
//! 不删 `/Annots`、不删 `/AcroForm`、不删 Widget 注释（保留可交互性，不拍平）。
//! 第一版不新增字段。

use super::images::{page_box, top_left_y};
use super::resolve_dict;
use lopdf::{Dictionary, Document, Object, ObjectId};
use serde_json::{json, Value};

/// 字段种类；由（继承到的）`/FT` 决定。`Sig` 与其它照实写，不跳过。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKind {
    Text,
    Checkbox,
    Choice,
    Signature,
    Unknown,
}

impl FieldKind {
    fn from_ft(ft: Option<&str>) -> Self {
        match ft {
            Some("Tx") => Self::Text,
            Some("Btn") => Self::Checkbox,
            Some("Ch") => Self::Choice,
            Some("Sig") => Self::Signature,
            _ => Self::Unknown,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Checkbox => "checkbox",
            Self::Choice => "choice",
            Self::Signature => "signature",
            Self::Unknown => "unknown",
        }
    }
}

/// 一个 Widget 字段（序号按该页 `/Annots` 里 Widget 的出现顺序）。
pub(crate) struct FieldSlot {
    pub page: u32,
    pub index: usize,
    /// Widget 注释的对象号；内联字典（不是间接引用）→ None。
    pub widget: Option<ObjectId>,
    /// 字段字典（继承链上第一个带 `/FT` 的字典）的对象号；`/V` 落这里。
    pub field_dict: Option<ObjectId>,
    pub name: Option<String>,
    pub kind: FieldKind,
    /// `/Rect` 归一化成 `[x, y, width, height]`，再翻成左上原点（`y' = 页顶 − (y + h)`）——
    /// 与 `lines[].bbox` / `images[].bbox` 同口径：左上原点、单位 pt。
    /// `/Rotate` 未归一化（已知缺口）。
    pub bbox: [f64; 4],
    pub value: Value,
    /// `/Opt` 的候选项（顺序就是 `/Opt` 的顺序）。
    /// 同时供 `inspect` 的 `options[].value / .label` 与 `edit` 校验下拉取值用。
    pub options: Vec<ChoiceOption>,
}

/// `/Opt` 的一项：导出值（写进 `/V`）+ 显示值（`/Opt` 里的展示文本）。
///
/// ISO 32000-1 12.7.4.4 Table 231：`/Opt` 的两元素数组是 `[导出值, 显示值]`；
/// 字符串元素两者相同。用具名字段装，不靠位置约定（写反了编译器不报错，对外契约会静默翻转）。
#[derive(Clone)]
pub(crate) struct ChoiceOption {
    pub export: String,
    pub display: String,
}

impl FieldSlot {
    pub(crate) fn id(&self) -> String {
        format!("p{}-f{}", self.page, self.index)
    }

    pub(crate) fn to_json(&self) -> Value {
        // 票 05：`options` 只有 choice 字段有内容（`/Opt` 的导出值 → 显示值）；
        // 其它类型恒为空数组 —— 页面只按 `type` 判断，不必管缺省。
        let options: Vec<Value> = if self.kind == FieldKind::Choice {
            self.options
                .iter()
                .map(|o| json!({ "value": o.export, "label": o.display }))
                .collect()
        } else {
            Vec::new()
        };
        json!({
            "id": self.id(),
            "name": self.name,
            "type": self.kind.label(),
            "bbox": [self.bbox[0], self.bbox[1], self.bbox[2], self.bbox[3]],
            "value": self.value,
            "options": options,
        })
    }
}

/// 按页号升序遍历每页 `/Annots` 里的 Widget，返回字段清单；
/// 清单顺序即 `id`（`p{页}-f{序号}`）的序号来源。
pub(crate) fn collect_fields(doc: &Document) -> Vec<FieldSlot> {
    let mut slots = Vec::new();
    // lopdf 的页号 1 起；字段清单的 page 用 0 起（与 inspect 的 `page` / `p{页}-t{序号}` 一致）。
    for (page_no, page_id) in doc.get_pages() {
        let page = page_no.saturating_sub(1);
        let Ok(page_dict) = doc.get_dictionary(page_id) else {
            continue;
        };
        let Ok(annots_obj) = page_dict.get(b"Annots") else {
            continue;
        };
        let Some(annots) = resolve_array(doc, annots_obj) else {
            continue;
        };
        // 字段 bbox 要按本页页 box 翻成左上原点（复用它 images.rs 的那套 CropBox/MediaBox）。
        let page_area = page_box(doc, page_id);
        let mut index = 0usize;
        for item in &annots {
            let widget_id = match item {
                Object::Reference(id) => Some(*id),
                _ => None,
            };
            let Some(widget) = resolve_dict(doc, item) else {
                continue;
            };
            if !is_widget(&widget) {
                continue;
            }
            if let Some(slot) = build_slot(doc, page, index, widget_id, &widget, page_area) {
                slots.push(slot);
                index += 1;
            }
        }
    }
    slots
}

/// 是不是 Widget 注释（字段与 Widget 合一的字典也算）。
fn is_widget(dict: &Dictionary) -> bool {
    match dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) {
        Some(name) => name == b"Widget",
        // 没写 /Subtype 但有 /Rect：按 Widget 处理（宽松兼容手写 PDF）。
        None => dict.get(b"Rect").is_ok(),
    }
}

/// 从一个注释项构造字段槽位；继承链（`/Parent`）解到 `/FT` `/T` `/V` `/Opt`。
/// `page_area` 是该页的页 box（缺 → bbox 不翻转）。
fn build_slot(
    doc: &Document,
    page: u32,
    index: usize,
    widget_id: Option<ObjectId>,
    widget: &Dictionary,
    page_area: Option<[f64; 4]>,
) -> Option<FieldSlot> {
    let chain = parent_chain(doc, widget_id, widget);
    let ft = chain_get(doc, &chain, b"FT").and_then(|o| as_name_string(&o));
    let kind = FieldKind::from_ft(ft.as_deref());
    let name = chain_get(doc, &chain, b"T").and_then(|o| decode_text(&o));
    let value = field_value(doc, &chain, kind);
    let options = options_of(doc, &chain);
    // `/Rect` 是 PDF 下原点 → 翻成左上原点，与 lines[]/images[] 同口径。
    let bbox = match rect_of(widget) {
        Some(rect) => to_top_left(rect, page_area),
        None => [0.0; 4],
    };
    let field_dict = chain
        .iter()
        .find(|(_, d)| d.get(b"FT").is_ok())
        .and_then(|(id, _)| *id)
        // 没有 /FT 的注释（类型 unknown）：退回 Widget 自己。
        .or(widget_id);
    Some(FieldSlot {
        page,
        index,
        widget: widget_id,
        field_dict,
        name,
        kind,
        bbox,
        value,
        options,
    })
}

/// 继承链：`widget` → `/Parent` → …（最多 32 层，防环）。
fn parent_chain(
    doc: &Document,
    widget_id: Option<ObjectId>,
    widget: &Dictionary,
) -> Vec<(Option<ObjectId>, Dictionary)> {
    let mut chain = vec![(widget_id, widget.clone())];
    let mut cur = widget.clone();
    for _ in 0..32 {
        let Some(parent_obj) = cur.get(b"Parent").ok() else {
            break;
        };
        let parent_id = match parent_obj {
            Object::Reference(id) => Some(*id),
            _ => None,
        };
        let Some(parent) = resolve_dict(doc, parent_obj) else {
            break;
        };
        chain.push((parent_id, parent.clone()));
        cur = parent;
    }
    chain
}

/// 沿继承链找第一个出现 `key` 的字典，值解掉一层间接引用。
fn chain_get(
    doc: &Document,
    chain: &[(Option<ObjectId>, Dictionary)],
    key: &[u8],
) -> Option<Object> {
    for (_, dict) in chain {
        if let Ok(obj) = dict.get(key) {
            return Some(deref(doc, obj));
        }
    }
    None
}

/// 解掉间接引用（多层也解）。
fn deref(doc: &Document, obj: &Object) -> Object {
    let mut cur = obj.clone();
    for _ in 0..8 {
        match cur {
            Object::Reference(id) => match doc.get_object(id) {
                Ok(o) => cur = o.clone(),
                Err(_) => break,
            },
            other => return other,
        }
    }
    cur
}

/// `resolve_dict` + 数组：把 `/Annots` 解析成数组拷贝。
fn resolve_array(doc: &Document, obj: &Object) -> Option<Vec<Object>> {
    match deref(doc, obj) {
        Object::Array(arr) => Some(arr),
        _ => None,
    }
}

fn as_name_string(obj: &Object) -> Option<String> {
    obj.as_name()
        .ok()
        .map(|b| String::from_utf8_lossy(b).to_string())
}

fn num(obj: &Object) -> Option<f64> {
    match obj {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(*r as f64),
        _ => None,
    }
}

/// `/Rect` → `[x, y, width, height]`（四个角逆序时归一化）。
fn rect_of(dict: &Dictionary) -> Option<[f64; 4]> {
    let arr = dict.get(b"Rect").ok()?.as_array().ok()?;
    if arr.len() != 4 {
        return None;
    }
    let mut v = [0f64; 4];
    for (i, o) in arr.iter().enumerate() {
        v[i] = num(o)?;
    }
    let x0 = v[0].min(v[2]);
    let x1 = v[0].max(v[2]);
    let y0 = v[1].min(v[3]);
    let y1 = v[1].max(v[3]);
    Some([x0, y0, x1 - x0, y1 - y0])
}

/// PDF 下原点的 `[x, y, w, h]` → 左上原点：y 走 `images::top_left_y`（`page[3] − (y + h)`），
/// 与 `lines[].bbox` / `images[].bbox` 同一个式子（单位 pt）。
/// `/Rotate` 未归一化（已知缺口）：旋转页仍按未旋转的页 box 换算；缺页 box → 保持原值。
fn to_top_left(bbox: [f64; 4], page: Option<[f64; 4]>) -> [f64; 4] {
    match page {
        Some(page) => [
            bbox[0],
            top_left_y(page, bbox[1], bbox[3]),
            bbox[2],
            bbox[3],
        ],
        None => bbox,
    }
}

/// PDF 文本字符串 → Rust 字符串（UTF-16BE 带 BOM 或 UTF-8/PDFDocEncoding 字节）。
pub(crate) fn decode_pdf_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .chunks(2)
            .filter(|c| c.len() == 2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).to_string()
    }
}

/// Rust 字符串 → PDF 对象：ASCII 用 literal 字符串，非 ASCII 用 UTF-16BE + BOM。
pub(crate) fn encode_pdf_string(s: &str) -> Object {
    if s.is_ascii() {
        Object::string_literal(s)
    } else {
        let mut bytes = vec![0xFEu8, 0xFF];
        for unit in s.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        Object::String(bytes, lopdf::StringFormat::Hexadecimal)
    }
}

/// 取值（`/V`，或名字 / 字符串 / 数组）。
fn decode_text(obj: &Object) -> Option<String> {
    match obj {
        Object::String(bytes, _) => Some(decode_pdf_string(bytes)),
        Object::Name(n) => Some(String::from_utf8_lossy(n).to_string()),
        _ => None,
    }
}

/// 字段当前值：文本 = 字符串，勾选框 = bool，下拉 = 选中字符串（取不到 → null）。
fn field_value(doc: &Document, chain: &[(Option<ObjectId>, Dictionary)], kind: FieldKind) -> Value {
    let v = chain_get(doc, chain, b"V");
    match kind {
        FieldKind::Checkbox => {
            let on = match &v {
                Some(Object::Name(n)) => n.as_slice() != b"Off",
                Some(obj @ Object::String(..)) => decode_text(obj)
                    .map(|s| s != "Off" && !s.is_empty())
                    .unwrap_or(false),
                Some(Object::Boolean(b)) => *b,
                _ => false,
            };
            Value::Bool(on)
        }
        FieldKind::Text => Value::String(v.as_ref().and_then(decode_text).unwrap_or_default()),
        _ => match v.as_ref().and_then(decode_text) {
            Some(s) => Value::String(s),
            None => Value::Null,
        },
    }
}

/// `/Opt` 每项解析成 `ChoiceOption { export, display }`：
/// 字符串元素两者相同；两元素数组按 ISO 32000-1 12.7.4.4 Table 231 读作 `[导出值, 显示值]`
/// （只有一项时就是它）。解不出文本的项跳过，`/Opt` 缺失或不是数组 → 空。
fn options_of(doc: &Document, chain: &[(Option<ObjectId>, Dictionary)]) -> Vec<ChoiceOption> {
    match chain_get(doc, chain, b"Opt") {
        Some(Object::Array(arr)) => arr
            .iter()
            .filter_map(|o| match deref(doc, o) {
                Object::Array(pair) => {
                    let text_at = |i: usize| {
                        pair.get(i)
                            .map(|v| deref(doc, v))
                            .and_then(|v| decode_text(&v))
                    };
                    let export = text_at(0);
                    let display = match pair.len() {
                        0 | 1 => export.clone(),
                        _ => text_at(1),
                    };
                    match (export, display) {
                        (Some(export), Some(display)) => Some(ChoiceOption { export, display }),
                        _ => None,
                    }
                }
                other => decode_text(&other).map(|s| ChoiceOption {
                    export: s.clone(),
                    display: s,
                }),
            })
            .collect(),
        _ => Vec::new(),
    }
}

// ---------- edit：改已有字段值 ----------

/// 一条字段改写：`id`（inspect 的字段 id，如 `p0-f0`）或 `name`（字段名）二选一，加 `value`。
pub(crate) struct FieldEdit {
    pub id: Option<String>,
    pub name: Option<String>,
    pub value: Value,
}

/// 解析 `arguments.fields`：数组，每项 `{id|name, value}`；缺省/空 → 空列表。
pub(crate) fn parse_field_edits(value: Option<&Value>) -> Result<Vec<FieldEdit>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| "fields 必须是数组".to_string())?;
    let mut edits = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("fields[{i}] 必须是对象"))?;
        let id = obj.get("id").and_then(Value::as_str).map(str::to_string);
        let name = obj.get("name").and_then(Value::as_str).map(str::to_string);
        match (&id, &name) {
            (Some(_), Some(_)) => return Err(format!("fields[{i}] 只能给 id 或 name 之一")),
            (None, None) => return Err(format!("fields[{i}] 需要 id 或 name 之一")),
            _ => {}
        }
        let value = match obj.get("value") {
            Some(v) if !v.is_null() => v.clone(),
            _ => return Err(format!("fields[{i}] 需要 value")),
        };
        edits.push(FieldEdit { id, name, value });
    }
    Ok(edits)
}

/// 改一个已有字段的值；只动字段字典上的 `/V` `/AS` `/I`：
/// 不碰 `/Annots`、不删 `/AcroForm`、不删 Widget 注释（保留可交互性，不拍平）。
/// 找不到字段 / 类型不支持 / 值不合法 → Err（调用方整批不写盘）。
pub(crate) fn apply_field_edit(
    doc: &mut Document,
    index: usize,
    edit: &FieldEdit,
) -> Result<(), String> {
    let slots = collect_fields(doc);
    let found = match (&edit.id, &edit.name) {
        (Some(id), _) => slots.iter().find(|s| &s.id() == id),
        (None, Some(name)) => slots
            .iter()
            .find(|s| s.name.as_deref() == Some(name.as_str())),
        _ => None,
    };
    let Some(slot) = found else {
        let what = match (&edit.id, &edit.name) {
            (Some(id), _) => format!("id={id}"),
            (None, Some(name)) => format!("name={name}"),
            _ => "id 或 name".to_string(),
        };
        return Err(format!("fields[{index}]：找不到字段（{what}）"));
    };
    let kind = slot.kind;
    let options = slot.options.clone();
    let widget_id = slot.widget;
    let field_id = slot.field_dict;
    let Some(field_id) = field_id else {
        return Err(format!(
            "fields[{index}]：字段不是间接对象（内联字典），改不了"
        ));
    };
    match kind {
        FieldKind::Text => {
            let Some(text) = edit.value.as_str() else {
                return Err(format!("fields[{index}]：文本字段的 value 必须是字符串"));
            };
            set_in_dict(doc, field_id, "V", encode_pdf_string(text), index)?;
        }
        FieldKind::Checkbox => {
            let Some(on) = edit.value.as_bool() else {
                return Err(format!(
                    "fields[{index}]：勾选框的 value 必须是 true 或 false"
                ));
            };
            let state = if on {
                on_state(doc, widget_id)
            } else {
                "Off".to_string()
            };
            let name = Object::Name(state.into_bytes());
            // /V 与 /AS 用同一个状态名（保持同步）。
            set_in_dict(doc, field_id, "V", name.clone(), index)?;
            let Some(widget_id) = widget_id else {
                return Err(format!("fields[{index}]：Widget 不是间接对象，写不了 /AS"));
            };
            set_in_dict(doc, widget_id, "AS", name, index)?;
        }
        FieldKind::Choice => {
            let Some(text) = edit.value.as_str() else {
                return Err(format!("fields[{index}]：下拉字段的 value 必须是字符串"));
            };
            // 导出值优先匹配；再认显示值（`/Opt` 里的展示文本）。
            let pos = options
                .iter()
                .position(|o| o.export == text)
                .or_else(|| options.iter().position(|o| o.display == text));
            let Some(pos) = pos else {
                let choices = if options.is_empty() {
                    "（该字段没有 /Opt）".to_string()
                } else {
                    options
                        .iter()
                        .map(|o| o.export.clone())
                        .collect::<Vec<_>>()
                        .join("、")
                };
                return Err(format!(
                    "fields[{index}]：{text:?} 不在该下拉字段的 /Opt 里（可选：{choices}）"
                ));
            };
            // /V 写导出值；能算出下标就同时写 /I。
            set_in_dict(
                doc,
                field_id,
                "V",
                encode_pdf_string(&options[pos].export),
                index,
            )?;
            set_in_dict(doc, field_id, "I", Object::Integer(pos as i64), index)?;
        }
        FieldKind::Signature | FieldKind::Unknown => {
            return Err(format!(
                "fields[{index}]：字段类型（{}）不支持改写，只支持 text / checkbox / choice",
                kind.label()
            ));
        }
    }
    Ok(())
}

/// 在 `/AcroForm` 上置 `/NeedAppearances true`：改完值让阅读器自己重算外观流。
pub(crate) fn mark_need_appearances(doc: &mut Document) -> Result<(), String> {
    let acro_id = {
        let catalog = doc.catalog().map_err(|e| format!("找不到文档目录：{e}"))?;
        match catalog.get(b"AcroForm") {
            Ok(Object::Reference(id)) => Some(*id),
            Ok(Object::Dictionary(_)) => None,
            _ => return Err("这份 PDF 没有 /AcroForm".to_string()),
        }
    };
    match acro_id {
        Some(id) => {
            let acro = doc
                .get_dictionary_mut(id)
                .map_err(|e| format!("读 /AcroForm 失败：{e}"))?;
            acro.set("NeedAppearances", Object::Boolean(true));
        }
        None => {
            let catalog = doc
                .catalog_mut()
                .map_err(|e| format!("找不到文档目录：{e}"))?;
            match catalog.get_mut(b"AcroForm") {
                Ok(Object::Dictionary(acro)) => acro.set("NeedAppearances", Object::Boolean(true)),
                _ => return Err("这份 PDF 的 /AcroForm 不是字典".to_string()),
            }
        }
    }
    Ok(())
}

/// `/AP /N` 里除 `Off` 之外的那个状态名（取不到就用 `Yes`）。
fn on_state(doc: &Document, widget: Option<ObjectId>) -> String {
    let fallback = "Yes".to_string();
    let Some(widget_id) = widget else {
        return fallback;
    };
    let Ok(widget) = doc.get_dictionary(widget_id) else {
        return fallback;
    };
    let Ok(ap) = widget.get(b"AP") else {
        return fallback;
    };
    let Some(ap) = resolve_dict(doc, ap) else {
        return fallback;
    };
    let Ok(n) = ap.get(b"N") else { return fallback };
    let Some(n) = resolve_dict(doc, n) else {
        return fallback;
    };
    for (key, _) in n.iter() {
        let state = String::from_utf8_lossy(key).to_string();
        if state != "Off" {
            return state;
        }
    }
    fallback
}

/// 往字段 / Widget 字典里写一个键。
fn set_in_dict(
    doc: &mut Document,
    id: ObjectId,
    key: &str,
    value: Object,
    index: usize,
) -> Result<(), String> {
    let dict = doc
        .get_dictionary_mut(id)
        .map_err(|e| format!("fields[{index}]：读写字段字典失败：{e}"))?;
    dict.set(key, value);
    Ok(())
}
