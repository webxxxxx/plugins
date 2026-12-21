//! pdf-edit — 编辑 PDF 的 svcd 插件。
//!
//! 能力：`inspect`（逐页可编辑性 + 文字行）、`edit`（写回：另存 / 覆盖 / 原子替换 / 锁）。

use serde_json::{json, Value};
use pdf_oxide::editor::EditableDocument;
use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const CAP_INSPECT: &str = "inspect";
const CAP_EDIT: &str = "edit";
const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;

struct PdfEdit {
    /// 读根目录（config.json 的 read_root；空表示不限制）。
    read_root: Option<PathBuf>,
    /// 写根目录（config.json 的 write_root；空表示不限制）。
    write_root: Option<PathBuf>,
    /// 单个 PDF 大小上限（config.json 的 max_bytes；默认 64 MiB）。
    max_bytes: u64,
}

/// 进程内的路径锁表：同一路径的写回串行化。
static PATH_LOCKS: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

impl PdfEdit {
    fn new(context: &Context) -> Self {
        let cfg = context.config_json().ok().flatten();
        Self::from_config(cfg.as_ref()).unwrap_or_else(|_| Self::empty())
    }

    fn empty() -> Self {
        Self { read_root: None, write_root: None, max_bytes: DEFAULT_MAX_BYTES }
    }

    /// 从 config JSON 构造（测试与 `new` 共用）。
    fn from_config(cfg: Option<&Value>) -> Result<Self, String> {
        let read_root = cfg
            .and_then(|c| c.get("read_root").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let write_root = cfg
            .and_then(|c| c.get("write_root").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let max_bytes = cfg
            .and_then(|c| c.get("max_bytes").and_then(Value::as_u64))
            .unwrap_or(DEFAULT_MAX_BYTES);
        Ok(Self { read_root, write_root, max_bytes })
    }

    /// 把 arguments.path 解析成真实路径：相对路径从 read_root 解析；
    /// read_root 非空时拒绝越界（`..` 逃逸 / 绝对路径跑出 root）。
    fn resolve_path(&self, arguments: &Value) -> Result<PathBuf, String> {
        let raw = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "缺少参数 path".to_string())?;
        let p = PathBuf::from(raw);
        let candidate = match &self.read_root {
            Some(root) if !p.is_absolute() => root.join(&p),
            _ => p,
        };
        if let Some(root) = &self.read_root {
            // 越界检查：解析后必须在 root 之内。
            let root_canon = std::fs::canonicalize(root)
                .map_err(|e| format!("read_root 不可用：{e}"))?;
            let cand_canon = std::fs::canonicalize(&candidate)
                .map_err(|e| format!("路径 {} 不可用：{e}", candidate.display()))?;
            if !cand_canon.starts_with(&root_canon) {
                return Err(format!("路径越出 read_root：{}", candidate.display()));
            }
        }
        Ok(candidate)
    }

    /// 把 arguments.out（或 write_root/<文件名>）解析成输出路径。
    fn resolve_out(&self, arguments: &Value, input: &Path) -> Result<PathBuf, String> {
        let explicit = arguments
            .get("out")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let target = match explicit {
            Some(out) => {
                let p = PathBuf::from(out);
                match &self.write_root {
                    Some(wr) if !p.is_absolute() => wr.join(p),
                    _ => p,
                }
            }
            None => {
                let name = input
                    .file_name()
                    .ok_or_else(|| "无法确定输出文件名".to_string())?;
                match &self.write_root {
                    Some(wr) => wr.join(name),
                    None => input.with_file_name(name),
                }
            }
        };
        if let Some(wr) = &self.write_root {
            let wr_canon = std::fs::canonicalize(wr)
                .map_err(|e| format!("write_root 不可用：{e}"))?;
            // 目标可能尚不存在：用其父目录做规范化比较。
            let parent = target.parent().unwrap_or(Path::new("."));
            let parent_canon = std::fs::canonicalize(parent)
                .map_err(|e| format!("输出目录 {} 不可用：{e}", parent.display()))?;
            if !parent_canon.starts_with(&wr_canon) {
                return Err(format!("输出路径越出 write_root：{}", target.display()));
            }
        }
        Ok(target)
    }

    fn inspect(&self, arguments: &Value) -> ToolOutcome {
        let path = match self.resolve_path(arguments) {
            Ok(p) => p,
            Err(e) => return ToolOutcome::error(e),
        };
        let size = match std::fs::metadata(&path) {
            Ok(m) => m.len(),
            Err(e) => return ToolOutcome::error(format!("读取 {} 失败：{e}", path.display())),
        };
        if size > self.max_bytes {
            return ToolOutcome::error(format!(
                "{} 超过大小上限（{} > {} 字节）",
                path.display(),
                size,
                self.max_bytes
            ));
        }

        let mut editor = match pdf_oxide::editor::DocumentEditor::open(&path) {
            Ok(e) => e,
            Err(e) => return ToolOutcome::error(format!("打开 PDF 失败：{e}")),
        };

        let page_count = editor.current_page_count();
        let mut pages = Vec::new();
        for page_index in 0..page_count {
            let mut lines = Vec::new();
            let mut editable = false;
            let mut reason = String::new();
            match editor.get_page(page_index) {
                Ok(page) => {
                    let texts = page.find_text(|_| true);
                    if texts.is_empty() {
                        reason = "no text layer (scanned page?)".to_string();
                    } else {
                        editable = true;
                        for (i, t) in texts.iter().enumerate() {
                            let b = t.bbox();
                            lines.push(json!({
                                "id": format!("p{}-t{}", page_index, i),
                                "page": page_index,
                                "text": t.text(),
                                "font": t.font_name(),
                                "font_size": t.font_size(),
                                "bbox": [b.x, b.y, b.width, b.height],
                            }));
                        }
                    }
                }
                Err(e) => {
                    return ToolOutcome::error(format!("页 {page_index} 解析失败：{e}"));
                }
            }
            pages.push(json!({
                "page": page_index,
                "editable": editable,
                "reason": reason,
                "lines": lines,
            }));
        }

        ToolOutcome::text(
            json!({
                "page_count": page_count,
                "bytes": size,
                "pages": pages,
            })
            .to_string(),
        )
    }

    /// `edit`：把输入 PDF 写回到目标（02 阶段不改内容，只是原样另存）。
    fn edit(&self, arguments: &Value) -> ToolOutcome {
        let path = match self.resolve_path(arguments) {
            Ok(p) => p,
            Err(e) => return ToolOutcome::error(e),
        };
        let size = match std::fs::metadata(&path) {
            Ok(m) => m.len(),
            Err(e) => return ToolOutcome::error(format!("读取 {} 失败：{e}", path.display())),
        };
        if size > self.max_bytes {
            return ToolOutcome::error(format!(
                "{} 超过大小上限（{} > {} 字节）",
                path.display(),
                size,
                self.max_bytes
            ));
        }
        let target = match self.resolve_out(arguments, &path) {
            Ok(t) => t,
            Err(e) => return ToolOutcome::error(e),
        };
        let overwrite = arguments
            .get("overwrite")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        // 先拿锁，再检查目标是否存在 —— 避免两个并发 edit 都通过检查后再都写。
        let _guard = match Self::lock_path(&target) {
            Ok(g) => g,
            Err(e) => return ToolOutcome::error(e),
        };
        if target.exists() && !overwrite {
            return ToolOutcome::error(format!(
                "目标 {} 已存在（需要 overwrite: true 才覆盖）",
                target.display()
            ));
        }

        // 03：带 edits 时用 lopdf 原地改 Tj/TJ 字符串；任何一条失败 → 整批不写盘。
        let text_edits = match parse_text_edits(arguments.get("edits")) {
            Ok(e) => e,
            Err(e) => return ToolOutcome::error(e),
        };
        if !text_edits.is_empty() {
            let tmp = temp_sibling(&target);
            if let Err(e) = std::fs::create_dir_all(target.parent().unwrap_or(Path::new("."))) {
                return ToolOutcome::error(format!("创建输出目录失败：{e}"));
            }
            let mut doc = match lopdf::Document::load(&path) {
                Ok(d) => d,
                Err(e) => return ToolOutcome::error(format!("打开 PDF 失败：{e}")),
            };
            let mut errors: Vec<String> = Vec::new();
            let mut hits = 0usize;
            for (i, op) in text_edits.iter().enumerate() {
                match apply_text_edit(&mut doc, &path, i, op) {
                    Ok(n) => hits += n,
                    Err(e) => errors.push(e),
                }
            }
            if !errors.is_empty() {
                // 整批不写盘：一个字节都不落。
                return ToolOutcome::error(json!({ "errors": errors }).to_string());
            }
            if let Err(e) = doc.save(&tmp) {
                let _ = std::fs::remove_file(&tmp);
                return ToolOutcome::error(format!("写临时文件失败：{e}"));
            }
            if let Err(e) = std::fs::rename(&tmp, &target) {
                let _ = std::fs::remove_file(&tmp);
                return ToolOutcome::error(format!("替换目标失败：{e}"));
            }
            return ToolOutcome::text(
                json!({
                    "out": target.display().to_string(),
                    "bytes": size,
                    "edits": hits,
                })
                .to_string(),
            );
        }

        // 原样另存（02 不做内容改写；03 起在这里接改写）。
        let mut editor = match pdf_oxide::editor::DocumentEditor::open(&path) {
            Ok(e) => e,
            Err(e) => return ToolOutcome::error(format!("打开 PDF 失败：{e}")),
        };
        let tmp = temp_sibling(&target);
        if let Err(e) = std::fs::create_dir_all(target.parent().unwrap_or(Path::new("."))) {
            return ToolOutcome::error(format!("创建输出目录失败：{e}"));
        }
        if let Err(e) = editor.save(&tmp) {
            let _ = std::fs::remove_file(&tmp);
            return ToolOutcome::error(format!("写临时文件失败：{e}"));
        }
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            return ToolOutcome::error(format!("替换目标失败：{e}"));
        }

        ToolOutcome::text(json!({ "out": target.display().to_string(), "bytes": size }).to_string())
    }

    /// 同一路径的写回锁（进程内）。
    fn lock_path(target: &Path) -> Result<PathLockGuard, String> {
        let key = std::fs::canonicalize(target)
            .unwrap_or_else(|_| target.to_path_buf());
        loop {
            let mut guard = PATH_LOCKS.lock().map_err(|e| format!("锁表坏了：{e}"))?;
            let set = guard.get_or_insert_with(HashSet::new);
            if !set.contains(&key) {
                set.insert(key.clone());
                return Ok(PathLockGuard { key });
            }
            drop(guard);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

/// 一条改写：用 inspect 的片段 `id`（`p{页}-t{序号}`）或按文本 `find` 定位，
/// 可以改文字内容（`text`）和 / 或样式（`font_size` / `color` / `weight`）。
struct TextEdit {
    id: Option<String>,
    find: Option<String>,
    /// 0 起页号（与 inspect 的 `page` 一致）；`find` 时可选，缺省全文档。
    page: Option<u32>,
    /// 新的文字内容；None = 不改内容。
    text: Option<String>,
    /// 新的字号（`Tf` 的 size）。
    font_size: Option<f64>,
    /// 新的文字颜色（r, g, b，0–1）。
    color: Option<[f32; 3]>,
    /// 新的字重；目前只接受 `bold`。
    weight: Option<String>,
}

impl TextEdit {
    fn wants_style(&self) -> bool {
        self.font_size.is_some() || self.color.is_some() || self.weight.is_some()
    }
}

/// 解析 `arguments.edits`：数组，每项
/// `{id|find, text?, page?, font_size?, color?, weight?}`；缺省/空 → 空列表。
/// 每条至少要有 `text` 或一个样式字段（`font_size` / `color` / `weight`）。
fn parse_text_edits(value: Option<&Value>) -> Result<Vec<TextEdit>, String> {
    let Some(value) = value else { return Ok(Vec::new()) };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let items = value.as_array().ok_or_else(|| "edits 必须是数组".to_string())?;
    let mut edits = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("edits[{i}] 必须是对象"))?;
        let text = obj.get("text").and_then(Value::as_str).map(str::to_string);
        let font_size = match obj.get("font_size") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_f64()
                    .filter(|n| n.is_finite() && *n > 0.0)
                    .ok_or_else(|| format!("edits[{i}] 的 font_size 必须是正数"))?,
            ),
        };
        let color = match obj.get("color") {
            None | Some(Value::Null) => None,
            Some(v) => Some(parse_color(v).map_err(|e| format!("edits[{i}] 的 color {e}"))?),
        };
        let weight = match obj.get("weight") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let w = v
                    .as_str()
                    .ok_or_else(|| format!("edits[{i}] 的 weight 必须是字符串"))?;
                if w != "bold" {
                    return Err(format!("edits[{i}] 的 weight 只接受 \"bold\""));
                }
                Some(w.to_string())
            }
        };
        let id = obj.get("id").and_then(Value::as_str).map(str::to_string);
        let find = obj.get("find").and_then(Value::as_str).map(str::to_string);
        let page = obj
            .get("page")
            .and_then(Value::as_u64)
            .map(|p| p.min(u32::MAX as u64) as u32);
        match (&id, &find) {
            (Some(_), Some(_)) => return Err(format!("edits[{i}] 只能给 id 或 find 之一")),
            (None, None) => return Err(format!("edits[{i}] 需要 id 或 find 之一")),
            _ => {}
        }
        if text.is_none() && font_size.is_none() && color.is_none() && weight.is_none() {
            return Err(format!(
                "edits[{i}] 至少要有 text、font_size、color、weight 之一"
            ));
        }
        edits.push(TextEdit { id, find, page, text, font_size, color, weight });
    }
    Ok(edits)
}

/// 颜色入参：`[r, g, b]`（0–1 浮点）或 `#rrggbb`。
fn parse_color(value: &Value) -> Result<[f32; 3], String> {
    if let Some(s) = value.as_str() {
        let hex = s
            .strip_prefix('#')
            .ok_or_else(|| "字符串要以 # 开头（#rrggbb）".to_string())?;
        if hex.len() != 6 {
            return Err("应为 #rrggbb".to_string());
        }
        let mut out = [0f32; 3];
        for (i, slot) in out.iter_mut().enumerate() {
            let part = &hex[i * 2..i * 2 + 2];
            let n = u8::from_str_radix(part, 16)
                .map_err(|_| "不是合法的十六进制颜色".to_string())?;
            *slot = n as f32 / 255.0;
        }
        Ok(out)
    } else if let Some(arr) = value.as_array() {
        if arr.len() != 3 {
            return Err("数组要正好 3 个数 [r,g,b]".to_string());
        }
        let mut out = [0f32; 3];
        for (i, v) in arr.iter().enumerate() {
            let n = v
                .as_f64()
                .ok_or_else(|| "数组元素必须是数字".to_string())?;
            if !(0.0..=1.0).contains(&n) {
                return Err("数组元素要在 0 到 1 之间".to_string());
            }
            out[i] = n as f32;
        }
        Ok(out)
    } else {
        Err("应为 [r,g,b]（0–1）或 #rrggbb".to_string())
    }
}

/// 应用一条改写（内容 + 样式）；返回命中的页数。找不到目标 → Err（调用方整批不写盘）。
fn apply_text_edit(
    doc: &mut lopdf::Document,
    path: &Path,
    index: usize,
    op: &TextEdit,
) -> Result<usize, String> {
    let (page0, old_text) = match (&op.id, &op.find) {
        (Some(id), _) => {
            resolve_id_line(path, id).map_err(|e| format!("edits[{index}]（id={id}）：{e}"))?
        }
        (None, Some(find)) => (op.page, find.clone()),
        (None, None) => return Err(format!("edits[{index}] 需要 id 或 find 之一")),
    };
    let new_text = op.text.as_deref().filter(|t| *t != old_text);
    if new_text.is_none() && !op.wants_style() {
        // 新旧一样、也没要改样式：没有可改的，但也不是「找不到目标」。
        return Ok(0);
    }
    let page_count = doc.get_pages().len() as u32;
    let pages: Vec<u32> = match page0 {
        Some(p0) => {
            if p0 >= page_count {
                return Err(format!(
                    "edits[{index}]：页 {p0} 超出总页数 {page_count}（页号 0 起）"
                ));
            }
            vec![p0 + 1]
        }
        None => (1..=page_count).collect(),
    };
    let mut hits = 0usize;
    for page_no in pages {
        let mut changed = false;
        let mut target_text = old_text.clone();
        if let Some(new_text) = new_text {
            let before = doc.extract_text(&[page_no]).unwrap_or_default();
            if before.contains(&old_text) {
                if let Err(e) = doc.replace_text(page_no, &old_text, new_text, Some("?")) {
                    return Err(format!("edits[{index}]：第 {page_no} 页改写失败：{e}"));
                }
                let after = doc.extract_text(&[page_no]).unwrap_or_default();
                if after != before {
                    changed = true;
                    target_text = new_text.to_string();
                }
            }
        }
        if op.wants_style() {
            let n = apply_styles_on_page(doc, page_no, &target_text, op)
                .map_err(|e| format!("edits[{index}]：{e}"))?;
            if n > 0 {
                changed = true;
            }
        }
        if changed {
            hits += 1;
        }
    }
    if hits == 0 {
        return Err(format!("edits[{index}]：找不到目标文本"));
    }
    Ok(hits)
}

/// 给这一页里「解码后的文本 == target」的 `Tj` / `TJ` 操作改样式；返回命中的操作数。
fn apply_styles_on_page(
    doc: &mut lopdf::Document,
    page_no: u32,
    target: &str,
    op: &TextEdit,
) -> Result<usize, String> {
    let Some(page_id) = doc.get_pages().get(&page_no).copied() else {
        return Ok(0);
    };
    let targets = find_target_ops(doc, page_id, target)?;
    if targets.is_empty() {
        return Ok(0);
    }
    let data = doc.get_page_content(page_id);
    let mut content = lopdf::content::Content::decode(&data)
        .map_err(|e| format!("第 {page_no} 页内容流解码失败：{e}"))?;

    // 字号 / 字重：找目标文字前面紧邻的 `Tf`。
    let mut weight_fonts: Vec<Vec<u8>> = Vec::new();
    for &idx in &targets {
        let tf_idx = (0..idx).rev().find(|&i| content.operations[i].operator == "Tf");
        let Some(tf_idx) = tf_idx else {
            if op.font_size.is_some() || op.weight.is_some() {
                return Err(format!("第 {page_no} 页：目标文字前没有 Tf，改不了字号/字重"));
            }
            continue;
        };
        if let Some(size) = op.font_size {
            let Some(operand) = content.operations[tf_idx].operands.get_mut(1) else {
                return Err(format!("第 {page_no} 页：Tf 没有字号操作数"));
            };
            *operand = lopdf::Object::Real(size);
        }
        if op.weight.is_some() {
            if let Some(name) = content.operations[tf_idx]
                .operands
                .first()
                .and_then(|o| o.as_name().ok())
            {
                weight_fonts.push(name.to_vec());
            }
        }
    }

    // 颜色：在目标文字前插 `q` + `r g b rg`，后补 `Q`，只影响这一行。
    if let Some(color) = op.color {
        let hit: HashSet<usize> = targets.iter().copied().collect();
        let original = std::mem::take(&mut content.operations);
        let mut ops = Vec::with_capacity(original.len() + targets.len() * 3);
        for (i, operation) in original.into_iter().enumerate() {
            if hit.contains(&i) {
                ops.push(lopdf::content::Operation::new("q", vec![]));
                ops.push(lopdf::content::Operation::new(
                    "rg",
                    vec![
                        lopdf::Object::Real(color[0] as f64),
                        lopdf::Object::Real(color[1] as f64),
                        lopdf::Object::Real(color[2] as f64),
                    ],
                ));
            }
            ops.push(operation);
            if hit.contains(&i) {
                ops.push(lopdf::content::Operation::new("Q", vec![]));
            }
        }
        content.operations = ops;
    }

    let encoded = content
        .encode()
        .map_err(|e| format!("第 {page_no} 页内容流编码失败：{e}"))?;
    doc.change_page_content(page_id, encoded)
        .map_err(|e| format!("第 {page_no} 页写回内容流失败：{e}"))?;

    if op.weight.is_some() {
        for name in weight_fonts {
            make_font_bold(doc, page_id, &name).map_err(|e| format!("第 {page_no} 页：{e}"))?;
        }
    }

    Ok(targets.len())
}

/// 找页面上「解码后的文本 == target」的 `Tj` / `TJ` 操作下标。
fn find_target_ops(
    doc: &lopdf::Document,
    page_id: lopdf::ObjectId,
    target: &str,
) -> Result<Vec<usize>, String> {
    let fonts = doc
        .get_page_fonts(page_id)
        .map_err(|e| format!("取页面字体失败：{e}"))?;
    let mut encodings: std::collections::BTreeMap<Vec<u8>, lopdf::Encoding> =
        std::collections::BTreeMap::new();
    for (name, font) in fonts {
        let encoding = font
            .get_font_encoding(doc)
            .map_err(|e| format!("取字体编码失败：{e}"))?;
        encodings.insert(name, encoding);
    }
    let data = doc.get_page_content(page_id);
    let content = lopdf::content::Content::decode(&data)
        .map_err(|e| format!("内容流解码失败：{e}"))?;
    let mut hits = Vec::new();
    let mut current: Option<&lopdf::Encoding> = None;
    for (i, operation) in content.operations.iter().enumerate() {
        match operation.operator.as_str() {
            "Tf" => {
                current = operation
                    .operands
                    .first()
                    .and_then(|o| o.as_name().ok())
                    .and_then(|name| encodings.get(name));
            }
            "Tj" | "TJ" => {
                if let Some(encoding) = current {
                    if op_text(encoding, operation)? == target {
                        hits.push(i);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(hits)
}

/// 解出 `Tj` / `TJ` 操作里的文字（与 lopdf 的 extract_text 同口径）。
fn op_text(enc: &lopdf::Encoding, operation: &lopdf::content::Operation) -> Result<String, String> {
    let mut out = String::new();
    for operand in &operation.operands {
        match operand {
            lopdf::Object::String(bytes, _) => enc
                .write_to_string(bytes, &mut out)
                .map_err(|e| format!("文字解码失败：{e}"))?,
            lopdf::Object::Array(items) => {
                for item in items {
                    match item {
                        lopdf::Object::String(bytes, _) => enc
                            .write_to_string(bytes, &mut out)
                            .map_err(|e| format!("文字解码失败：{e}"))?,
                        lopdf::Object::Integer(n) if *n < -100 => out.push(' '),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// 把引用或字典对象解析成字典的拷贝。
fn resolve_dict(doc: &lopdf::Document, obj: &lopdf::Object) -> Option<lopdf::Dictionary> {
    match obj {
        lopdf::Object::Dictionary(d) => Some(d.clone()),
        lopdf::Object::Reference(id) => doc.get_object(*id).ok()?.as_dict().ok().cloned(),
        _ => None,
    }
}

/// 把页面上名为 `name` 的字体的 `/BaseFont` 换成标准 14 的粗体变体。
fn make_font_bold(
    doc: &mut lopdf::Document,
    page_id: lopdf::ObjectId,
    name: &[u8],
) -> Result<(), String> {
    let page_dict = doc
        .get_dictionary(page_id)
        .map_err(|e| format!("取页面字典失败：{e}"))?
        .clone();
    let resources_obj = page_dict
        .get(b"Resources")
        .map_err(|_| "页面没有 Resources".to_string())?
        .clone();
    let resources = resolve_dict(doc, &resources_obj).ok_or_else(|| "Resources 不是字典".to_string())?;
    let font_obj = resources
        .get(b"Font")
        .map_err(|_| "Resources 里没有 Font".to_string())?
        .clone();
    let fonts = resolve_dict(doc, &font_obj).ok_or_else(|| "Font 不是字典".to_string())?;
    let entry = fonts
        .get(name)
        .map_err(|_| format!("字体资源里没有 {}", String::from_utf8_lossy(name)))?
        .clone();
    let font_id = match entry {
        lopdf::Object::Reference(id) => id,
        _ => return Err("字体字典不是间接对象，改不了字重".to_string()),
    };
    let base = {
        let dict = doc
            .get_dictionary(font_id)
            .map_err(|e| format!("取字体字典失败：{e}"))?;
        dict.get(b"BaseFont")
            .ok()
            .and_then(|o| o.as_name().ok())
            .map(|b| String::from_utf8_lossy(b).to_string())
    };
    let base = base.ok_or_else(|| "字体字典里没有 BaseFont".to_string())?;
    let bold = bold_variant(&base)
        .ok_or_else(|| format!("字重只支持标准 14 字体（当前 BaseFont={base}）"))?;
    let dict = doc
        .get_dictionary_mut(font_id)
        .map_err(|e| format!("取字体字典失败：{e}"))?;
    dict.set("BaseFont", lopdf::Object::Name(bold.as_bytes().to_vec()));
    Ok(())
}

/// 标准 14 字体 → 粗体变体；不是标准 14 → None。
fn bold_variant(base: &str) -> Option<&'static str> {
    match base {
        "Helvetica" => Some("Helvetica-Bold"),
        "Helvetica-Oblique" => Some("Helvetica-BoldOblique"),
        "Helvetica-Bold" => Some("Helvetica-Bold"),
        "Helvetica-BoldOblique" => Some("Helvetica-BoldOblique"),
        "Times-Roman" => Some("Times-Bold"),
        "Times-Italic" => Some("Times-BoldItalic"),
        "Times-Bold" => Some("Times-Bold"),
        "Times-BoldItalic" => Some("Times-BoldItalic"),
        "Courier" => Some("Courier-Bold"),
        "Courier-Oblique" => Some("Courier-BoldOblique"),
        "Courier-Bold" => Some("Courier-Bold"),
        "Courier-BoldOblique" => Some("Courier-BoldOblique"),
        _ => None,
    }
}

/// 把 inspect 的片段 id（`p{页}-t{序号}`）解析成「页（0 起）+ 该片段文本」。
fn resolve_id_line(path: &Path, id: &str) -> Result<(Option<u32>, String), String> {
    let rest = id.strip_prefix('p').ok_or_else(|| format!("片段 id 不合法：{id}"))?;
    let (page_text, index_text) = rest
        .split_once("-t")
        .ok_or_else(|| format!("片段 id 不合法：{id}（应为 p<页>-t<序号>）"))?;
    let page: usize = page_text.parse().map_err(|_| format!("片段 id 不合法：{id}"))?;
    let index: usize = index_text.parse().map_err(|_| format!("片段 id 不合法：{id}"))?;
    let mut editor = pdf_oxide::editor::DocumentEditor::open(path)
        .map_err(|e| format!("打开 PDF 失败：{e}"))?;
    let page_obj = editor
        .get_page(page)
        .map_err(|e| format!("读第 {page} 页失败：{e}"))?;
    let texts = page_obj.find_text(|_| true);
    let line = texts
        .get(index)
        .ok_or_else(|| format!("第 {page} 页没有第 {index} 个片段（共 {} 个）", texts.len()))?;
    Ok((Some(page as u32), line.text().to_string()))
}

/// 临时文件路径：目标旁边一个 `.tmp.<pid>.<nanos>`。
fn temp_sibling(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "out".to_string());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    target.with_file_name(format!("{name}.tmp.{}.{nanos}", std::process::id()))
}

struct PathLockGuard {
    key: PathBuf,
}

impl Drop for PathLockGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = PATH_LOCKS.lock() {
            if let Some(set) = guard.as_mut() {
                set.remove(&self.key);
            }
        }
    }
}

impl Plugin for PdfEdit {
    const CAPABILITIES: &'static [&'static str] = &[CAP_INSPECT, CAP_EDIT];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            CAP_INSPECT => self.inspect(arguments),
            CAP_EDIT => self.edit(arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

fn main() -> Exit {
    let context = Context::from_env();
    let app = PdfEdit::new(&context);
    serve(context, app)
}

#[cfg(test)]
mod tests;
