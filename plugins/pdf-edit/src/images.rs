//! 图片：`inspect` 的图片清单 + `edit` 替换 / 新增 Image XObject。
//!
//! - 清单：按页解析内容流，维护 CTM（`q`/`Q` 压栈出栈 + `cm` 左乘），
//!   遇到 `/Name Do` 且 Name 指向 `/Subtype /Image` 的 XObject 时记一条，
//!   用当前 CTM 把单位方块 `(0,0)-(1,1)` 变换成页面上的显示矩形，
//!   再把 PDF 的下原点坐标按页高翻成左上原点（`[x, y, w, h]`，pt）。
//!   内联图（`BI`/`ID`/`EI`）不认。
//! - 替换 / 新增：每次都新建一个 FlateDecode + DeviceRGB 的 Image XObject
//!   （不复用旧对象、不复用旧资源名），旧对象原样留着。
//!   替换改命中 `Do` 的操作数（给了 `bbox` 就再插入一个抵消原 CTM 的 `cm`）；
//!   新增在内容流末尾追加 `q` / `cm` / `Do` / `Q`。

use super::resolve_dict;
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use serde_json::{json, Value};
use std::path::Path;

/// 单位矩阵（CTM 的存法：`[a, b, c, d, e, f]`，映射 `(x, y) → (ax + cy + e, bx + dy + f)`）。
const IDENTITY: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// 一张页面上的图片（序号按该页内容流里图片 `Do` 的出现顺序）。
pub(crate) struct ImageSlot {
    pub page: u32,
    pub index: usize,
    /// `/Resources /XObject` 里的资源名（去掉前导 `/`）。
    pub name: String,
    /// 显示矩形 `[x, y, width, height]`（左上原点、pt）。
    pub bbox: [f64; 4],
    /// 图片对象的 `/Width` `/Height`（像素）。
    pub size: [i64; 2],
}

impl ImageSlot {
    pub(crate) fn id(&self) -> String {
        format!("p{}-i{}", self.page, self.index)
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({
            "id": self.id(),
            "name": self.name,
            "bbox": [self.bbox[0], self.bbox[1], self.bbox[2], self.bbox[3]],
            "size": [self.size[0], self.size[1]],
        })
    }
}

/// 内容流里命中的一次图片 `Do`。
struct ImageHit {
    /// 该 `Do` 在整页 operation 列表里的下标（写回时用来改操作数）。
    op_index: usize,
    name: String,
    bbox: [f64; 4],
    size: [i64; 2],
    /// 这个 `Do` 生效时的 CTM（改显示矩形时要拿它抵消）。
    ctm: [f64; 6],
}

/// 一页的扫描结果。
struct PageScan {
    hits: Vec<ImageHit>,
    /// 内容流结束时的 CTM（新增图片追加 `cm` 时要拿它抵消）。
    end_ctm: [f64; 6],
}

/// 按页号升序收集全文档的图片清单。
pub(crate) fn collect_images(doc: &Document) -> Vec<ImageSlot> {
    let mut out = Vec::new();
    for (page_no, page_id) in doc.get_pages() {
        let page = page_no.saturating_sub(1);
        for (index, hit) in scan_page(doc, page_id).hits.into_iter().enumerate() {
            out.push(ImageSlot {
                page,
                index,
                name: hit.name,
                bbox: hit.bbox,
                size: hit.size,
            });
        }
    }
    out
}

/// 扫一页：维护 CTM，收集指向 Image XObject 的 `Do`。
fn scan_page(doc: &Document, page_id: ObjectId) -> PageScan {
    let mut scan = PageScan {
        hits: Vec::new(),
        end_ctm: IDENTITY,
    };
    let Some(page) = page_box(doc, page_id) else {
        return scan;
    };
    let Ok(xobjects) = xobjects_of(doc, page_id) else {
        return scan;
    };
    let data = doc.get_page_content(page_id);
    let Ok(content) = Content::decode(&data) else {
        return scan;
    };
    let mut ctm = IDENTITY;
    let mut stack: Vec<[f64; 6]> = Vec::new();
    for (op_index, op) in content.operations.iter().enumerate() {
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => {
                if let Some(m) = stack.pop() {
                    ctm = m;
                }
            }
            "cm" => {
                if let Some(m) = matrix_of(&op.operands) {
                    ctm = multiply(&m, &ctm);
                }
            }
            "Do" => {
                let Some(name) = op.operands.first().and_then(|o| o.as_name().ok()) else {
                    continue;
                };
                let Ok(obj) = xobjects.get(name) else {
                    continue;
                };
                let Some(xobj) = xobject_dict(doc, obj) else {
                    continue;
                };
                if !is_image(&xobj) {
                    continue;
                }
                let size = [
                    number_of(doc, &xobj, b"Width").unwrap_or(0.0) as i64,
                    number_of(doc, &xobj, b"Height").unwrap_or(0.0) as i64,
                ];
                scan.hits.push(ImageHit {
                    op_index,
                    name: String::from_utf8_lossy(name).to_string(),
                    bbox: display_bbox(&ctm, page),
                    size,
                    ctm,
                });
            }
            _ => {}
        }
    }
    scan.end_ctm = ctm;
    scan
}

/// 从 `start` 起沿 `/Parent` 往上走的页面字典链（最多 16 层，环状引用到此为止）。
///
/// `/Resources`、`/CropBox`、`/MediaBox`、`/Rotate` 都是**可继承**属性，三处查询都从这条链上
/// 找 —— 层数上限就写在这一个地方，别在三处各留一个 16。
fn ancestor_chain(doc: &Document, start: ObjectId) -> Vec<ObjectId> {
    let mut chain = Vec::new();
    let mut id = start;
    for _ in 0..16 {
        if doc.get_dictionary(id).is_err() {
            break;
        }
        chain.push(id);
        match doc
            .get_dictionary(id)
            .ok()
            .and_then(|d| d.get(b"Parent").ok())
        {
            Some(Object::Reference(parent)) => id = *parent,
            _ => break,
        }
    }
    chain
}

/// 页面的 `/Resources`（沿 `/Parent` 继承链找），解析成字典拷贝。
fn resources_of(doc: &Document, page_id: ObjectId) -> Option<Dictionary> {
    for id in ancestor_chain(doc, page_id) {
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(obj) = dict.get(b"Resources") {
            return resolve_dict(doc, obj);
        }
    }
    None
}

/// 页面旋转角（度：0 / 90 / 180 / 270）；`None` = **读不到**（页字典打不开），不是「没转」。
///
/// `/Rotate` 和页 box 一样是**可继承**属性（PDF 规范：页上的盖过 `/Pages` 上的），所以沿
/// `/Parent` 链往上找（`ancestor_chain`：最多 16 层）。整条链都没写 `/Rotate` → `Some(0)`（就是没转）。
/// 超出 0..360 或写负数的归一化到 0 / 90 / 180 / 270；不是 90 的倍数（非法值）当 `Some(0)`。
///
/// 与 `width` / `height` 同一条纪律：不知道就说不知道（`None` → JSON `null`），
/// 不拿 `0` 冒充 —— 在 `rotate` 这个字段里 `0` 是有含义的合法值（「可以画叠框」）。
///
/// `pub(crate)`：`inspect` 的 `pages[].rotate` 用它，网页据此把旋转页的叠框点选关掉。
pub(crate) fn page_rotate(doc: &Document, page_id: ObjectId) -> Option<i64> {
    let chain = ancestor_chain(doc, page_id);
    if chain.is_empty() {
        return None; // 连这一页的字典都打不开 → 不知道它转没转
    }
    for id in chain {
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(obj) = dict.get(b"Rotate") {
            let raw = angle_of(doc, obj)?;
            let norm = raw.rem_euclid(360);
            return Some(if norm % 90 == 0 { norm } else { 0 });
        }
    }
    Some(0)
}

/// `/Rotate` 的值 → 度：整数、实数（`90.0`）或指向它俩的间接引用都读得出来。
/// 读不出来（比如写成了名字 / 字典）就当「没写这个键」——返回 `None`，让调用方继续往继承链上找。
fn angle_of(doc: &Document, obj: &Object) -> Option<i64> {
    let resolved = match obj {
        Object::Reference(inner) => doc.get_object(*inner).ok()?,
        other => other,
    };
    match resolved {
        Object::Integer(v) => Some(*v),
        Object::Real(v) => Some(*v as i64),
        _ => None,
    }
}

/// 页面的 `/Resources /XObject` 字典。
fn xobjects_of(doc: &Document, page_id: ObjectId) -> Result<Dictionary, String> {
    let res = resources_of(doc, page_id).ok_or_else(|| "页面没有 /Resources".to_string())?;
    let xo = res
        .get(b"XObject")
        .map_err(|_| "Resources 里没有 /XObject".to_string())?;
    resolve_dict(doc, xo).ok_or_else(|| "/XObject 不是字典".to_string())
}

/// 页面尺寸 `[x0, y0, x1, y1]`：优先 `/CropBox`，其次 `/MediaBox`（沿 `/Parent` 继承）。
///
/// `pub(crate)`：`inspect` 的 `lines[].bbox` / `fields[].bbox` 也按这个页 box 翻成左上原点
/// （`y' = page[3] − (y_pdf + h)`，与下面 `display_bbox` 同式），不要再造一套。
/// `/Rotate` 未归一化（已知缺口）：旋转页的坐标仍按未旋转的页 box 换算。
pub(crate) fn page_box(doc: &Document, page_id: ObjectId) -> Option<[f64; 4]> {
    for id in ancestor_chain(doc, page_id) {
        let dict = doc.get_dictionary(id).ok()?;
        for key in [b"CropBox".as_slice(), b"MediaBox".as_slice()] {
            let Ok(obj) = dict.get(key) else { continue };
            let items = match obj {
                Object::Array(items) => Some(items.clone()),
                Object::Reference(inner) => doc
                    .get_object(*inner)
                    .ok()
                    .and_then(|o| o.as_array().ok())
                    .cloned(),
                _ => None,
            };
            let Some(items) = items.filter(|it| it.len() == 4) else {
                continue;
            };
            let mut v = [0.0f64; 4];
            let mut ok = true;
            for (i, item) in items.iter().enumerate() {
                match item.as_float_f64() {
                    Ok(x) => v[i] = x,
                    Err(_) => ok = false,
                }
            }
            if ok {
                return Some([
                    v[0].min(v[2]),
                    v[1].min(v[3]),
                    v[0].max(v[2]),
                    v[1].max(v[3]),
                ]);
            }
        }
    }
    None
}

/// XObject 的字典：`/Subtype /Image` 的 XObject 是流对象（字典在流上），也可能是纯字典。
fn xobject_dict(doc: &Document, obj: &Object) -> Option<Dictionary> {
    let obj = match obj {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };
    match obj {
        Object::Dictionary(d) => Some(d.clone()),
        Object::Stream(s) => Some(s.dict.clone()),
        _ => None,
    }
}

fn is_image(dict: &Dictionary) -> bool {
    matches!(dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()), Some(n) if n == b"Image")
}

fn number_of(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<f64> {
    let obj = dict.get(key).ok()?;
    let obj = match obj {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };
    obj.as_float_f64().ok()
}

// ---------- 矩阵与坐标 ----------

/// `a × b`（矩阵左乘语义：对点的变换是先 `b` 后 `a`）。
fn multiply(a: &[f64; 6], b: &[f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn invert(m: &[f64; 6]) -> Option<[f64; 6]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    Some([
        m[3] / det,
        -m[1] / det,
        -m[2] / det,
        m[0] / det,
        (m[2] * m[5] - m[3] * m[4]) / det,
        (m[1] * m[4] - m[0] * m[5]) / det,
    ])
}

fn apply(m: &[f64; 6], x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// `cm` 的六个操作数（不足 6 个或不是数字 → None）。
fn matrix_of(operands: &[Object]) -> Option<[f64; 6]> {
    if operands.len() < 6 {
        return None;
    }
    let mut m = [0.0f64; 6];
    for (i, o) in operands.iter().take(6).enumerate() {
        m[i] = o.as_float_f64().ok()?;
    }
    Some(m)
}

/// PDF 下原点的 `(y, height)` → 左上原点的 y：`page_top − (y + height)`（页顶 `page[3]` 为 0）。
///
/// 三处对外 bbox 的坐标换算都走这一个式子，别再各写一遍：
/// `main.rs` 的 `lines[].bbox`、`forms.rs` 的 `fields[].bbox`、本模块的 `images[].bbox`。
/// `/Rotate` 未归一化（已知缺口）：旋转页仍按未旋转的页 box 换算。
pub(crate) fn top_left_y(page: [f64; 4], y: f64, height: f64) -> f64 {
    page[3] - (y + height)
}

/// 单位方块经 CTM 变换后的显示矩形，翻成左上原点（以页 box 为准）。
fn display_bbox(ctm: &[f64; 6], page: [f64; 4]) -> [f64; 4] {
    let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| apply(ctm, x, y));
    let xmin = corners.iter().fold(f64::INFINITY, |a, p| a.min(p.0));
    let xmax = corners.iter().fold(f64::NEG_INFINITY, |a, p| a.max(p.0));
    let ymin = corners.iter().fold(f64::INFINITY, |a, p| a.min(p.1));
    let ymax = corners.iter().fold(f64::NEG_INFINITY, |a, p| a.max(p.1));
    [
        xmin - page[0],
        top_left_y(page, ymin, ymax - ymin),
        xmax - xmin,
        ymax - ymin,
    ]
}

/// 把左上原点的 `bbox` 换算成「单位方块 → 页面上的这个矩形」的矩阵（PDF 下原点空间）。
fn desired_matrix(bbox: [f64; 4], page: [f64; 4]) -> [f64; 6] {
    let [x, y, w, h] = bbox;
    [w, 0.0, 0.0, h, x + page[0], page[3] - y - h]
}

/// 要插入的 `cm`：让「当前 CTM（= 插入矩阵 × 原 CTM）」等于想要的矩阵。
fn offset_matrix(desired: [f64; 6], ctm: &[f64; 6]) -> Result<[f64; 6], String> {
    let inv =
        invert(ctm).ok_or_else(|| "当前位置的 CTM 不可逆，改不了图片的显示矩形".to_string())?;
    Ok(multiply(&desired, &inv))
}

// ---------- edit：替换 / 新增 ----------

/// 一条图片改动：`path` 是源图片（磁盘路径字符串，或宿主解析过的 blob 对象
/// `{"$blob": id, "path": …}`）；给 `id` 是替换（可带 `bbox` 重设位置尺寸），
/// 只给 `bbox` 是在 `page`（缺省 0）上新增。
pub(crate) struct ImageEdit {
    pub path: Value,
    pub id: Option<String>,
    pub bbox: Option<[f64; 4]>,
    pub page: u32,
}

/// 解析 `arguments.images`：数组，每项 `{path, id?, bbox?, page?}`；缺省/空 → 空列表。
/// 既没 `id` 也没 `bbox` → 参数错误（定位不到要改哪张图、也定不了新增位置）。
pub(crate) fn parse_image_edits(value: Option<&Value>) -> Result<Vec<ImageEdit>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| "images 必须是数组".to_string())?;
    let mut edits = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("images[{i}] 必须是对象"))?;
        let path = obj
            .get("path")
            .filter(|v| match v {
                Value::String(s) => !s.is_empty(),
                Value::Object(_) => true,
                _ => false,
            })
            .ok_or_else(|| {
                format!("images[{i}] 需要 path（源图片文件，或网页端的 {{\"$blob\": id}}）")
            })?
            .clone();
        let id = obj.get("id").and_then(Value::as_str).map(str::to_string);
        let bbox = match obj.get("bbox") {
            None | Some(Value::Null) => None,
            Some(v) => Some(parse_bbox(v, i)?),
        };
        let page = match obj.get("page") {
            None | Some(Value::Null) => 0u32,
            Some(v) => v
                .as_u64()
                .ok_or_else(|| format!("images[{i}] 的 page 必须是 0 起整数"))?
                as u32,
        };
        if id.is_none() && bbox.is_none() {
            return Err(format!(
                "images[{i}] 需要 id（替换已有图片）或 bbox（在指定位置新增）"
            ));
        }
        edits.push(ImageEdit {
            path,
            id,
            bbox,
            page,
        });
    }
    Ok(edits)
}

fn parse_bbox(v: &Value, i: usize) -> Result<[f64; 4], String> {
    let arr = v
        .as_array()
        .filter(|a| a.len() == 4)
        .ok_or_else(|| format!("images[{i}] 的 bbox 必须是 [x, y, w, h] 四个数字"))?;
    let mut out = [0.0f64; 4];
    for (k, item) in arr.iter().enumerate() {
        out[k] = item
            .as_f64()
            .ok_or_else(|| format!("images[{i}] 的 bbox[{k}] 必须是数字"))?;
    }
    if out[2] <= 0.0 || out[3] <= 0.0 {
        return Err(format!("images[{i}] 的 bbox 宽高必须 > 0"));
    }
    Ok(out)
}

/// 解码后的源图片（RGB8）。
pub(crate) struct Raster {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// 解码 PNG / JPEG 成 RGB8；带 alpha 的 PNG **丢弃 alpha**（不合成到白底）。
pub(crate) fn decode_raster(path: &Path) -> Result<Raster, String> {
    let img = image::open(path).map_err(|e| format!("图片 {} 解码失败：{e}", path.display()))?;
    let rgb = img.to_rgb8();
    Ok(Raster {
        width: rgb.width(),
        height: rgb.height(),
        rgb: rgb.into_raw(),
    })
}

/// `p<页>-i<序号>` → (页, 序号)。
fn parse_image_id(id: &str) -> Option<(u32, usize)> {
    let rest = id.strip_prefix('p')?;
    let (page, index) = rest.split_once("-i")?;
    Some((page.parse().ok()?, index.parse().ok()?))
}

/// 替换 / 新增一张图片：新建 Image XObject + 新资源名，再改该页内容流。
pub(crate) fn apply_image_edit(
    doc: &mut Document,
    edit: &ImageEdit,
    raster: &Raster,
) -> Result<(), String> {
    // 1) 目标页（0 起）。
    let (page_no, replace_at) = match &edit.id {
        Some(id) => {
            let (page, index) =
                parse_image_id(id).ok_or_else(|| format!("id={id} 不是 p<页>-i<序号> 形式"))?;
            (page, Some((index, id.clone())))
        }
        None => (edit.page, None),
    };
    let page_count = doc.get_pages().len() as u32;
    if page_no >= page_count {
        return Err(format!("页 {page_no} 超出总页数 {page_count}（页号 0 起）"));
    }
    let page_id = *doc
        .get_pages()
        .get(&(page_no + 1))
        .ok_or_else(|| format!("页 {page_no} 不存在"))?;

    // 2) 算新 `cm`（先全部算完，失败就在动 doc 之前返回）。
    let page = page_box(doc, page_id)
        .ok_or_else(|| format!("第 {page_no} 页没有可用页面尺寸（CropBox/MediaBox）"))?;
    let scan = scan_page(doc, page_id);
    let (insert_matrix, do_target) = match replace_at {
        Some((index, id)) => {
            let Some(hit) = scan.hits.get(index) else {
                return Err(format!(
                    "找不到图片 id={id}（第 {page_no} 页共 {} 张图）",
                    scan.hits.len()
                ));
            };
            // 不给 bbox：保持原位置与显示尺寸，只把 Do 改指新资源名。
            let matrix = match edit.bbox {
                Some(bbox) => Some(offset_matrix(desired_matrix(bbox, page), &hit.ctm)?),
                None => None,
            };
            (matrix, Some(hit.op_index))
        }
        None => {
            let bbox = edit
                .bbox
                .ok_or_else(|| "需要 id（替换）或 bbox（新增）".to_string())?;
            (
                Some(offset_matrix(desired_matrix(bbox, page), &scan.end_ctm)?),
                None,
            )
        }
    };

    // 3) 新 Image XObject（DeviceRGB + 8 bit + FlateDecode）。
    let mut stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => raster.width as i64,
            "Height" => raster.height as i64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
        },
        raster.rgb.clone(),
    );
    stream
        .compress()
        .map_err(|e| format!("压缩图片流失败：{e}"))?;
    let new_id = doc.add_object(stream);
    let name = register_xobject(doc, page_id, new_id)?;

    // 4) 改内容流：替换改命中 Do（或换成 q/cm/Do/Q），新增在末尾追加。
    let data = doc.get_page_content(page_id);
    let mut content =
        Content::decode(&data).map_err(|e| format!("第 {page_no} 页内容流解码失败：{e}"))?;
    match do_target {
        Some(op_index) => match insert_matrix {
            None => {
                let target = content
                    .operations
                    .get_mut(op_index)
                    .ok_or_else(|| format!("第 {page_no} 页内容流下标 {op_index} 越界"))?;
                target.operands = vec![Object::Name(name.clone().into_bytes())];
            }
            Some(matrix) => {
                if op_index >= content.operations.len() {
                    return Err(format!("第 {page_no} 页内容流下标 {op_index} 越界"));
                }
                let ops = image_ops(&name, matrix);
                let _ = content.operations.splice(op_index..op_index + 1, ops);
            }
        },
        None => {
            let matrix = insert_matrix.unwrap_or(IDENTITY);
            content.operations.extend(image_ops(&name, matrix));
        }
    }
    let encoded = content
        .encode()
        .map_err(|e| format!("第 {page_no} 页内容流编码失败：{e}"))?;
    doc.change_page_content(page_id, encoded)
        .map_err(|e| format!("第 {page_no} 页内容流写回失败：{e}"))?;
    Ok(())
}

/// `q` / `cm <矩阵>` / `/<资源名> Do` / `Q`：用 `q`…`Q` 包住，不污染页面其余 CTM。
fn image_ops(name: &str, matrix: [f64; 6]) -> Vec<Operation> {
    vec![
        Operation::new("q", vec![]),
        Operation::new("cm", matrix.iter().map(|v| Object::Real(*v)).collect()),
        Operation::new("Do", vec![Object::Name(name.as_bytes().to_vec())]),
        Operation::new("Q", vec![]),
    ]
}

/// 把新 XObject 以不冲突的新资源名挂到页面的 `/Resources /XObject` 下，返回资源名。
fn register_xobject(
    doc: &mut Document,
    page_id: ObjectId,
    obj_id: ObjectId,
) -> Result<String, String> {
    let res_id = ensure_resources_indirect(doc, page_id)?;
    let xobj_id = ensure_xobject_indirect(doc, res_id)?;
    let xdict = doc
        .get_dictionary_mut(xobj_id)
        .map_err(|e| format!("读 /XObject 字典失败：{e}"))?;
    let name = next_resource_name(xdict);
    xdict.set(name.as_str(), Object::Reference(obj_id));
    Ok(name)
}

/// 沿 `Im<k>` 取一个不冲突的名字（已有的最大 k + 1，从 1 起）。
fn next_resource_name(xdict: &Dictionary) -> String {
    let mut max = 0u32;
    for (key, _) in xdict.iter() {
        let name = String::from_utf8_lossy(key);
        if let Some(rest) = name.strip_prefix("Im") {
            if let Ok(n) = rest.parse::<u32>() {
                max = max.max(n);
            }
        }
    }
    let mut n = max + 1;
    loop {
        let candidate = format!("Im{n}");
        if xdict.get(candidate.as_bytes()).is_err() {
            return candidate;
        }
        n += 1;
    }
}

/// 页面的 `/Resources` 统一成间接对象（内联字典 / 缺失都转成间接引用），返回它的对象号。
/// 缺失时把（沿 `/Parent` 继承到的）Resources 拷一份挂到本页，避免遮掉继承来的字体等资源。
fn ensure_resources_indirect(doc: &mut Document, page_id: ObjectId) -> Result<ObjectId, String> {
    let page = doc
        .get_dictionary(page_id)
        .map_err(|e| format!("取页面字典失败：{e}"))?
        .clone();
    match page.get(b"Resources") {
        Ok(Object::Reference(rid)) if doc.get_dictionary(*rid).is_ok() => Ok(*rid),
        Ok(Object::Dictionary(d)) => indirect_into(doc, page_id, "Resources", d.clone()),
        _ => {
            let inherited = resources_of(doc, page_id).unwrap_or_default();
            indirect_into(doc, page_id, "Resources", inherited)
        }
    }
}

/// `/Resources /XObject` 统一成间接对象，返回它的对象号。
fn ensure_xobject_indirect(doc: &mut Document, res_id: ObjectId) -> Result<ObjectId, String> {
    let res = doc
        .get_dictionary(res_id)
        .map_err(|e| format!("读 /Resources 失败：{e}"))?
        .clone();
    match res.get(b"XObject") {
        Ok(Object::Reference(xid)) if doc.get_dictionary(*xid).is_ok() => Ok(*xid),
        Ok(Object::Dictionary(d)) => indirect_into(doc, res_id, "XObject", d.clone()),
        _ => indirect_into(doc, res_id, "XObject", Dictionary::new()),
    }
}

/// 把 `dict` 存成新对象，并在 `holder` 字典的 `key` 上挂引用。
fn indirect_into(
    doc: &mut Document,
    holder: ObjectId,
    key: &str,
    dict: Dictionary,
) -> Result<ObjectId, String> {
    let new_id = doc.add_object(Object::Dictionary(dict));
    let target = doc
        .get_dictionary_mut(holder)
        .map_err(|e| format!("写 /{key} 失败：{e}"))?;
    target.set(key, Object::Reference(new_id));
    Ok(new_id)
}
