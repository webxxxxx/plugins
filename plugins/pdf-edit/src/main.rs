//! pdf-edit — 编辑 PDF 的 svcd 插件。
//!
//! 能力：`inspect`（逐页可编辑性 + 文字行 + 表单字段清单 + 图片清单）、
//! `edit`（写回：文字内容 / 样式 / 表单字段值 / 图片替换与新增；另存 / 覆盖 / 原子替换 / 锁）、
//! `render`（单页渲染成 PNG，作为 blob 交回调用方）。

use pdf_oxide::editor::EditableDocument;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use svcd_plugin::{oneshot, serve, Context, Exit, Plugin, ToolOutcome};

mod forms;
mod guard;
mod images;
mod metrics;

const CAP_INSPECT: &str = "inspect";
const CAP_EDIT: &str = "edit";
const CAP_RENDER: &str = "render";
const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// `render` 的 dpi 缺省值。
const DEFAULT_RENDER_DPI: u32 = 144;
/// `render` 允许的最大 dpi（1..=300）。
const MAX_RENDER_DPI: u64 = 300;
/// `render` 单页允许的最大像素数（宽 × 高）。超过就明确报错让调用方降 dpi ——
/// pdf_oxide 自己会把 scale 压进预算、只打一条 warn 然后照样返回成功，那就是静默降采样。
const MAX_RENDER_PIXELS: u64 = 16_000_000;

struct PdfEdit {
    /// 读根目录（config.json 的 read_root；空表示不限制）。
    read_root: Option<PathBuf>,
    /// 写根目录（config.json 的 write_root；空表示不限制）。
    write_root: Option<PathBuf>,
    /// 单个 PDF 大小上限（config.json 的 max_bytes；默认 64 MiB）。
    max_bytes: u64,
    /// 宿主给的 temp 根（`$SVCD_TEMP_DIR`）：blob 结果落在 `<temp>/incoming/`。
    temp_dir: Option<PathBuf>,
}

/// 进程内的路径锁表：同一路径的写回串行化。
static PATH_LOCKS: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

impl PdfEdit {
    fn new(context: &Context) -> Self {
        let cfg = load_config_json(context);
        let mut app = Self::from_config(cfg.as_ref()).unwrap_or_else(|_| Self::empty());
        app.temp_dir = context.temp_dir().map(|p| p.to_path_buf());
        app
    }

    fn empty() -> Self {
        Self {
            read_root: None,
            write_root: None,
            max_bytes: DEFAULT_MAX_BYTES,
            temp_dir: None,
        }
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
        Ok(Self {
            read_root,
            write_root,
            max_bytes,
            temp_dir: None,
        })
    }

    /// 指定 blob 落盘的 temp 根（测试用；生产走 `new(context)` 里 `$SVCD_TEMP_DIR`）。
    #[cfg(test)]
    fn with_temp_dir(mut self, temp: &Path) -> Self {
        self.temp_dir = Some(temp.to_path_buf());
        self
    }

    /// 把 arguments.path 解析成真实路径（磁盘路径或宿主解析过的 blob 对象）。
    fn resolve_path(&self, arguments: &Value) -> Result<PathBuf, String> {
        let value = arguments
            .get("path")
            .filter(|v| !v.is_null())
            .ok_or_else(|| "缺少参数 path".to_string())?;
        self.resolve_read_arg(value)
    }

    /// 读入文件的入参解析：既可以是磁盘路径字符串（相对路径从 read_root 解析、越界拒绝），
    /// 也可以是宿主解析过的 blob 对象 `{"$blob": id, "path": <临时只读副本>}` —— 这时直接用
    /// 那个副本，**不套 read_root**（read_root 只约束调用方给的路径，不约束宿主自己落的这份）。
    /// 对象必须带 `$blob`：没有它就不是宿主解析过的 blob，不能拿它绕过规则直取 `path`。
    /// （不用 `svcd_plugin::blob::blob_argument`：它按顶层 `arguments` 的字段名取值，而
    /// `edit.images[].path` 是数组元素里的字段；两处要同一套规则与同一套报错。）
    fn resolve_read_arg(&self, value: &Value) -> Result<PathBuf, String> {
        match value {
            Value::String(raw) => self.resolve_read_file(raw),
            Value::Object(obj) => {
                if !obj.contains_key("$blob") {
                    return Err(
                        "blob 对象缺少 $blob（网页端应传 {\"$blob\": \"sha256:…\"}）".to_string(),
                    );
                }
                let path = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "blob 对象缺少 path（网页端应传 {\"$blob\": \"sha256:…\"}，由宿主解析）"
                            .to_string()
                    })?;
                Ok(PathBuf::from(path))
            }
            other => Err(format!("path 必须是路径字符串或 blob 对象，收到 {other}")),
        }
    }

    /// `resolve_path` 的通用版：任意一个读入文件的相对/绝对路径，规则与 `path` 入参一致
    /// （相对路径从 read_root 解析；read_root 非空时拒绝越界）。
    fn resolve_read_file(&self, raw: &str) -> Result<PathBuf, String> {
        let p = PathBuf::from(raw);
        let candidate = match &self.read_root {
            Some(root) if !p.is_absolute() => root.join(&p),
            _ => p,
        };
        if let Some(root) = &self.read_root {
            // 越界检查：解析后必须在 root 之内。
            let root_canon =
                std::fs::canonicalize(root).map_err(|e| format!("read_root 不可用：{e}"))?;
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
        let target =
            match explicit {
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
                        // 没有 write_root 就没有「默认落点」：再往下猜只能猜回源文件自己（那份已存在，
                        // 要么报「目标已存在」要么把源盖了），所以直接说清楚要 out。
                        None => return Err(
                            "另存要给 out：write_root 未配置，没有默认落点（也不会写回源文件自己）"
                                .to_string(),
                        ),
                    }
                }
            };
        if let Some(wr) = &self.write_root {
            let wr_canon =
                std::fs::canonicalize(wr).map_err(|e| format!("write_root 不可用：{e}"))?;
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

    /// 三个读能力（`inspect` / `edit` / `render`）共用的读前闸门：解析路径 + 大小上限 +
    /// 加密 / 权限拒绝。放在一处，好让「过同一道闸门」由代码保证而不是靠人记得改三遍。
    fn checked_target(&self, arguments: &Value) -> Result<(PathBuf, u64), String> {
        let path = self.resolve_path(arguments)?;
        let size = std::fs::metadata(&path)
            .map(|m| m.len())
            .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
        if size > self.max_bytes {
            // 稳定短语开头，页面 / 调用方按短语认，不按中文句子认（句子会改写）。
            return Err(format!(
                "[too_large] {} 超过大小上限（{} > {} 字节）",
                path.display(),
                size,
                self.max_bytes
            ));
        }
        // 票 09：加密 / 权限受限 → 拒绝并给出原因（User Story 14：不去绕安全）。
        if let Some(msg) = guard::rejection(&path) {
            return Err(msg);
        }
        Ok((path, size))
    }

    fn inspect(&self, arguments: &Value) -> ToolOutcome {
        let (path, size) = match self.checked_target(arguments) {
            Ok(v) => v,
            Err(e) => return ToolOutcome::error(e),
        };

        let mut editor = match pdf_oxide::editor::DocumentEditor::open(&path) {
            Ok(e) => e,
            Err(e) => return ToolOutcome::error(format!("打开 PDF 失败：{e}")),
        };

        let page_count = editor.current_page_count();
        // 表单字段清单与图片清单都从 lopdf 侧读：字段按每页 /Annots 里 Widget 的出现顺序
        // （id = p{页}-f{序号}），图片按内容流里图片 Do 的出现顺序（id = p{页}-i{序号}）。
        // lopdf 句柄留着：`lines[].bbox` 要按该页的页 box 翻成左上原点。
        let (lopdf_doc, form_slots, image_slots) = match lopdf::Document::load(&path) {
            Ok(d) => {
                let fields = forms::collect_fields(&d);
                let images = images::collect_images(&d);
                (Some(d), fields, images)
            }
            Err(_) => (None, Vec::new(), Vec::new()),
        };
        let mut pages = Vec::new();
        for page_index in 0..page_count {
            // 字段/图片清单只依赖 lopdf 侧，先算好：无文字层的页要靠图片判「扫描页」。
            let page_fields: Vec<Value> = form_slots
                .iter()
                .filter(|s| s.page == page_index as u32)
                .map(|s| s.to_json())
                .collect();
            let page_images: Vec<Value> = image_slots
                .iter()
                .filter(|s| s.page == page_index as u32)
                .map(|s| s.to_json())
                .collect();
            let mut lines = Vec::new();
            let mut editable = false;
            let mut no_text_layer = false;
            let mut reason = String::new();
            let page_area = lopdf_doc
                .as_ref()
                .and_then(|d| page_box_of(d, page_index as u32));
            // 票 04：页尺寸（pt）取自与 `bbox` 同一个页 box —— 页面靠它把 `bbox` 换算成
            // 渲染图上的百分比位置。缺页 box → None → JSON 里是 null（不拿 0 或猜的尺寸糊弄）。
            let page_size = page_area.map(PageSize::of_box);
            // 票 08：`/Rotate` ≠ 0 的页，页面标警告并关掉叠框点选（bbox 未归一化，见规格已知缺口）。
            let rotate = lopdf_doc
                .as_ref()
                .and_then(|d| page_rotate_of(d, page_index as u32));
            match editor.get_page(page_index) {
                Ok(page) => {
                    let texts = page.find_text(|_| true);
                    if texts.is_empty() {
                        no_text_layer = true;
                        // 没有文字层：有图 = 扫描页，指引调用方先跑 ocr 插件（票 09 只预留口子，
                        // 插件自己不调别的插件、也不内嵌 OCR）；没图 = 保留原来的文案。
                        reason = if page_images.is_empty() {
                            "no text layer (scanned page?)".to_string()
                        } else {
                            "无文字层（扫描页）：需要 OCR，请先用 ocr 插件把本页图片转成文字行，\
                             再把文字行交给 edit"
                                .to_string()
                        };
                    } else {
                        editable = true;
                        for (i, t) in texts.iter().enumerate() {
                            let b = t.bbox();
                            // pdf_oxide 的 `Rect` 是 PDF 下原点（y = 行盒下沿）：
                            // 翻成左上原点，y' = 页高 − (y + height)，与 images[]/fields[] 同口径。
                            // /Rotate 未归一化（已知缺口）：旋转页仍按未旋转的页 box 换算。
                            let y_top = top_left_y(page_area, b.y, b.height);
                            lines.push(json!({
                                "id": format!("p{}-t{}", page_index, i),
                                "page": page_index,
                                "text": t.text(),
                                "font": t.font_name(),
                                "font_size": t.font_size(),
                                "bbox": [b.x, y_top, b.width, b.height],
                            }));
                        }
                    }
                }
                Err(e) => {
                    // 票 09：页级解析失败不再让整个 inspect 失败 —— 该页标不可编辑 + 原因，
                    // 其余页照常返回。拿不到该页的文字层，所以不按扫描页建议 OCR。
                    reason = format!("页解析失败：{e}");
                }
            }
            // 扫描页 = 没有文字层但有图片（建议调用方先跑 ocr 插件）。
            let ocr_suggested = no_text_layer && !page_images.is_empty();
            pages.push(json!({
                "page": page_index,
                "width": page_size.map(|s| s.width),
                "height": page_size.map(|s| s.height),
                "rotate": rotate,
                "editable": editable,
                "reason": reason,
                "ocr_suggested": ocr_suggested,
                "lines": lines,
                "fields": page_fields,
                "images": page_images,
            }));
        }

        ToolOutcome::text(
            json!({
                "page_count": page_count,
                "bytes": size,
                // 票 11：页面要知道 `write_root` 配没配 —— 「另存」的边界靠它；未配置时照写，
                // 但页面顶部要显式提示「另存可写到任意路径」。null = 未配置。
                "write_root": self
                    .write_root
                    .as_ref()
                    .map(|root| root.display().to_string()),
                "pages": pages,
            })
            .to_string(),
        )
    }

    /// `edit`：把输入 PDF 改完写回（文字 / 表单 / 图片；无改动时是原样另存）。
    /// `output: "blob"`（票 03）时产物落到宿主 `incoming` 并返回 `$blob`，不写调用方给的磁盘路径。
    fn edit(&self, arguments: &Value) -> ToolOutcome {
        // 票 09：加密 / 权限受限 → 在拿到锁、检查 overwrite 之前就拒绝（一个字节都不写盘）。
        let (path, size) = match self.checked_target(arguments) {
            Ok(v) => v,
            Err(e) => return ToolOutcome::error(e),
        };
        let output = match parse_edit_output(arguments) {
            Ok(o) => o,
            Err(e) => return ToolOutcome::error(e),
        };
        if output == EditOutput::Blob {
            let clashes: Vec<&str> = ["out", "overwrite"]
                .into_iter()
                .filter(|key| arguments.get(*key).is_some_and(|v| !v.is_null()))
                .collect();
            if !clashes.is_empty() {
                return ToolOutcome::error(format!(
                    "output: \"blob\" 与 {} 互斥：blob 模式不写磁盘路径（要写盘就用 output: \"file\"）",
                    clashes.join(" / ")
                ));
            }
        }
        let (target, sink) = match output {
            EditOutput::File => {
                let target = match self.resolve_out(arguments, &path) {
                    Ok(t) => t,
                    Err(e) => return ToolOutcome::error(e),
                };
                (target, EditSink::File)
            }
            // blob 模式不碰调用方的路径：产物先落在 temp 里，交付时读进 blob 并删掉。
            EditOutput::Blob => {
                let temp = match &self.temp_dir {
                    Some(t) => t,
                    None => {
                        return ToolOutcome::error(
                            "SVCD_TEMP_DIR 未设置：output:\"blob\" 只在宿主里能用".to_string(),
                        )
                    }
                };
                let target = temp.join(format!(
                    "pdf-edit-out-{}-{}.pdf",
                    std::process::id(),
                    nanos_now()
                ));
                (
                    target,
                    EditSink::Blob {
                        temp,
                        name: blob_name_of(&path),
                    },
                )
            }
        };
        let overwrite = arguments
            .get("overwrite")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        // 先拿锁，再检查目标是否存在 —— 避免两个并发 edit 都通过检查后再都写。
        // blob 模式的产物路径是本次调用独有的，不需要锁，也不存在「已存在」。
        let _guard = match sink {
            EditSink::File => match Self::lock_path(&target) {
                Ok(g) => Some(g),
                Err(e) => return ToolOutcome::error(e),
            },
            EditSink::Blob { .. } => None,
        };
        if matches!(sink, EditSink::File) && target.exists() && !overwrite {
            return ToolOutcome::error(format!(
                "目标 {} 已存在（需要 overwrite: true 才覆盖）",
                target.display()
            ));
        }

        // 03/07：带 edits 或 fields 时用 lopdf 原地改 Tj/TJ 字符串与字段值；
        // 任何一条失败 → 整批不写盘（先全部算完，再一次性落盘）。
        let text_edits = match parse_text_edits(arguments.get("edits")) {
            Ok(e) => e,
            Err(e) => return ToolOutcome::error(e),
        };
        let field_edits = match forms::parse_field_edits(arguments.get("fields")) {
            Ok(e) => e,
            Err(e) => return ToolOutcome::error(e),
        };
        let image_edits = match images::parse_image_edits(arguments.get("images")) {
            Ok(e) => e,
            Err(e) => return ToolOutcome::error(e),
        };
        if !text_edits.is_empty() || !field_edits.is_empty() || !image_edits.is_empty() {
            let tmp = temp_sibling(&target);
            if let Err(e) = std::fs::create_dir_all(target.parent().unwrap_or(Path::new("."))) {
                return ToolOutcome::error(format!("创建输出目录失败：{e}"));
            }
            let mut doc = match lopdf::Document::load(&path) {
                Ok(d) => d,
                Err(e) => return ToolOutcome::error(format!("打开 PDF 失败：{e}")),
            };
            let mut errors: Vec<Value> = Vec::new();
            let mut warnings: Vec<String> = Vec::new();
            let mut hits = 0usize;
            for (i, op) in text_edits.iter().enumerate() {
                match apply_text_edit(&mut doc, &path, i, op, &mut warnings) {
                    Ok(n) => hits += n,
                    Err(e) => errors.push(edit_error(ErrorKind::Edits, i, op.id.as_deref(), e)),
                }
            }
            let mut field_hits = 0usize;
            for (i, op) in field_edits.iter().enumerate() {
                match forms::apply_field_edit(&mut doc, i, op) {
                    Ok(()) => field_hits += 1,
                    Err(e) => errors.push(edit_error(ErrorKind::Fields, i, op.id.as_deref(), e)),
                }
            }
            let mut image_hits = 0usize;
            for (i, op) in image_edits.iter().enumerate() {
                let applied = match self.resolve_read_arg(&op.path) {
                    Ok(src) => images::decode_raster(&src)
                        .and_then(|raster| images::apply_image_edit(&mut doc, op, &raster)),
                    Err(e) => Err(e),
                };
                match applied {
                    Ok(()) => image_hits += 1,
                    Err(e) => errors.push(edit_error(
                        ErrorKind::Images,
                        i,
                        op.id.as_deref(),
                        format!("images[{i}]：{e}"),
                    )),
                }
            }
            if !errors.is_empty() {
                // 整批不写盘：一个字节都不落。
                return ToolOutcome::error(json!({ "errors": errors }).to_string());
            }
            if field_hits > 0 {
                if let Err(e) = forms::mark_need_appearances(&mut doc) {
                    return ToolOutcome::error(e);
                }
            }
            if let Err(e) = doc.save(&tmp) {
                let _ = std::fs::remove_file(&tmp);
                return ToolOutcome::error(format!("写临时文件失败：{e}"));
            }
            if let Err(e) = std::fs::rename(&tmp, &target) {
                let _ = std::fs::remove_file(&tmp);
                return ToolOutcome::error(format!("替换目标失败：{e}"));
            }
            return Self::deliver(
                sink,
                &target,
                json!({
                    "out": target.display().to_string(),
                    "bytes": size,
                    "edits": hits,
                    "fields": field_hits,
                    "images": image_hits,
                    "warnings": warnings,
                }),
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

        Self::deliver(
            sink,
            &target,
            json!({
                "out": target.display().to_string(),
                "bytes": size,
                "edits": 0,
                "fields": 0,
                "images": 0,
                "warnings": [],
            }),
        )
    }

    /// 交付 `edit` 的产物：`File` 原样返回那份 JSON 结果；`Blob` 把产物读进宿主 `incoming`
    /// 并返回 `$blob`（中间产物用完即删——读失败也删，不在 temp 里留一份改好的 PDF）。
    fn deliver(sink: EditSink, produced: &Path, result: Value) -> ToolOutcome {
        match sink {
            EditSink::File => ToolOutcome::text(result.to_string()),
            EditSink::Blob { temp, name } => {
                let bytes = std::fs::read(produced);
                let _ = std::fs::remove_file(produced);
                let bytes = match bytes {
                    Ok(b) => b,
                    Err(e) => {
                        return ToolOutcome::error(format!(
                            "读产物 {} 失败：{e}",
                            produced.display()
                        ))
                    }
                };
                let mut writer = match svcd_plugin::blob::BlobWriter::create_in(
                    temp,
                    &name,
                    "application/pdf",
                ) {
                    Ok(w) => w,
                    Err(e) => return ToolOutcome::error(format!("创建 blob 失败：{e}")),
                };
                if let Err(e) = writer.write_all(&bytes) {
                    return ToolOutcome::error(format!("写 blob 失败：{e}"));
                }
                writer.finish()
            }
        }
    }

    /// `render`：把第 `page`（0 起）页渲染成 PNG，作为 blob 交回调用方。
    /// 与 `inspect` / `edit` 过同一道拒绝闸门（`checked_target`）与同一份 `read_root` /
    /// `max_bytes` 边界。
    fn render(&self, arguments: &Value) -> ToolOutcome {
        let (path, _size) = match self.checked_target(arguments) {
            Ok(v) => v,
            Err(e) => return ToolOutcome::error(e),
        };

        let (page, dpi) = match parse_render_args(arguments) {
            Ok(v) => v,
            Err(e) => return ToolOutcome::error(e),
        };
        let temp = match &self.temp_dir {
            Some(t) => t,
            None => {
                return ToolOutcome::error(
                    "SVCD_TEMP_DIR 未设置：render 只在宿主里能返回 blob".to_string(),
                )
            }
        };

        let doc = match pdf_oxide::PdfDocument::open(&path) {
            Ok(d) => d,
            Err(e) => return ToolOutcome::error(format!("打开 PDF 失败：{e}")),
        };
        let page_count = match doc.page_count() {
            Ok(n) => n,
            Err(e) => return ToolOutcome::error(format!("读页数失败：{e}")),
        };
        if page >= page_count {
            return ToolOutcome::error(format!(
                "page {page} 越界：这份 PDF 只有 {page_count} 页（0 起）"
            ));
        }
        let page_info = match doc.get_page_info(page) {
            Ok(i) => i,
            Err(e) => return ToolOutcome::error(format!("读第 {page} 页失败：{e}")),
        };
        // 先算这一页在 `dpi` 下要出多少像素：超上限就明确报错让调用方降 dpi，
        // 而不是让 pdf_oxide 悄悄把 scale 压到预算内（它只打一条 warn、照样返回成功）。
        let (want_w, want_h) = render_pixels(&page_info, dpi);
        if u64::from(want_w) * u64::from(want_h) > MAX_RENDER_PIXELS {
            // `[render_too_many_pixels]` 是稳定短语：页面靠它决定给不给「降 dpi 重试」的入口。
            return ToolOutcome::error(format!(
                "[render_too_many_pixels] 第 {page} 页在 {dpi} dpi 下要 {want_w}×{want_h} 像素，\
                 超过渲染上限 {MAX_RENDER_PIXELS} 像素：请降低 dpi"
            ));
        }

        let mut options = pdf_oxide::rendering::RenderOptions::with_dpi(dpi);
        // 显式写死格式与像素预算，不靠第三方默认值（默认恰好也是 PNG / 16 MP）。
        options.format = pdf_oxide::rendering::ImageFormat::Png;
        options.max_output_pixels = MAX_RENDER_PIXELS;
        let image = match pdf_oxide::rendering::render_page(&doc, page, &options) {
            Ok(i) => i,
            Err(e) => return ToolOutcome::error(format!("渲染第 {page} 页失败：{e}")),
        };
        if (image.width, image.height) != (want_w, want_h) {
            return ToolOutcome::error(format!(
                "第 {page} 页渲染出 {}×{} 像素，与预期 {want_w}×{want_h} 不符\
                 （pdf_oxide 的页 box 或缩放口径变了，或偷偷降了采样）",
                image.width, image.height
            ));
        }

        let mut writer = match svcd_plugin::blob::BlobWriter::create_in(
            temp,
            &format!("page-{page}.png"),
            "image/png",
        ) {
            Ok(w) => w,
            Err(e) => return ToolOutcome::error(format!("创建 blob 失败：{e}")),
        };
        if let Err(e) = writer.write_all(image.as_bytes()) {
            return ToolOutcome::error(format!("写 PNG 失败：{e}"));
        }
        writer.finish()
    }

    /// 同一路径的写回锁（进程内）。
    fn lock_path(target: &Path) -> Result<PathLockGuard, String> {
        let key = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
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

/// `edit` 的一条失败属于哪一组入参 —— 页面按 `kind` + `index` 把失败标红到对应草稿项上。
#[derive(Clone, Copy)]
enum ErrorKind {
    /// `edits[i]` 里的那一条文字改写。
    Edits,
    /// `fields[i]` 里的那一条字段改写。
    Fields,
    /// `images[i]` 里的那一条图片替换 / 新增。
    Images,
}

impl ErrorKind {
    /// 入参数组的名字（`edits` / `fields` / `images`），与入参里的键同名。
    fn label(self) -> &'static str {
        match self {
            ErrorKind::Edits => "edits",
            ErrorKind::Fields => "fields",
            ErrorKind::Images => "images",
        }
    }
}

/// 一条结构化错误：`{message, kind, index, id?}`。
/// `message` 是原有中文原因说明（缺字 / 越界 / 互斥等，措辞不变）；
/// `id` 只在入参点名了目标 id 时给（按 `find` / `name` 定位、或只给 `bbox` 新增的那种没有 id）。
fn edit_error(kind: ErrorKind, index: usize, id: Option<&str>, message: String) -> Value {
    let mut err = json!({
        "message": message,
        "kind": kind.label(),
        "index": index,
    });
    if let Some(id) = id {
        err["id"] = json!(id);
    }
    err
}

/// 一条改写：用 inspect 的片段 `id`（`p{页}-t{序号}`）或按文本 `find` 定位，
/// 可以改文字内容（`text`）和 / 或样式（`font_size` / `color` / `weight`）。
/// `insert` 入参：在原行文本的第 `at` 个字符（0 起，缺省 = 行尾）处插入 `text`。
struct InsertSpec {
    at: Option<usize>,
    text: String,
}

/// `delete` 入参：从第 `from` 个字符起删掉 `len` 个字符。
struct DeleteSpec {
    from: usize,
    len: usize,
}

struct TextEdit {
    id: Option<String>,
    find: Option<String>,
    /// 0 起页号（与 inspect 的 `page` 一致）；`find` 时可选，缺省全文档。
    page: Option<u32>,
    /// 新的文字内容；None = 不改内容。
    text: Option<String>,
    /// 插入字符（与 `text` / `delete` 三选一）。
    insert: Option<InsertSpec>,
    /// 删除字符（与 `text` / `insert` 三选一）。
    delete: Option<DeleteSpec>,
    /// 该行的可用行宽（pt）；None = `页宽 − 2 × 本行起点 x`。
    line_width: Option<f64>,
    /// 内容变长时是否按行宽重算断行（默认 true）。
    reflow: bool,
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
/// `{id|find, text|insert|delete, page?, font_size?, color?, weight?, line_width?, reflow?}`；
/// 缺省/空 → 空列表。每条至少要有内容改写（`text` / `insert` / `delete` 三选一）
/// 或一个样式字段（`font_size` / `color` / `weight`）。
fn parse_text_edits(value: Option<&Value>) -> Result<Vec<TextEdit>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| "edits 必须是数组".to_string())?;
    let mut edits = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| format!("edits[{i}] 必须是对象"))?;
        let text = obj.get("text").and_then(Value::as_str).map(str::to_string);
        let insert = match obj.get("insert") {
            None | Some(Value::Null) => None,
            Some(v) => Some(parse_insert(v).map_err(|e| format!("edits[{i}] 的 insert {e}"))?),
        };
        let delete = match obj.get("delete") {
            None | Some(Value::Null) => None,
            Some(v) => Some(parse_delete(v).map_err(|e| format!("edits[{i}] 的 delete {e}"))?),
        };
        let content_fields = [text.is_some(), insert.is_some(), delete.is_some()]
            .iter()
            .filter(|b| **b)
            .count();
        if content_fields > 1 {
            return Err(format!("edits[{i}] 的 text / insert / delete 只能给一个"));
        }
        let line_width = match obj.get("line_width") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_f64()
                    .filter(|n| n.is_finite() && *n > 0.0)
                    .ok_or_else(|| format!("edits[{i}] 的 line_width 必须是正数"))?,
            ),
        };
        let reflow = obj.get("reflow").and_then(Value::as_bool).unwrap_or(true);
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
        if text.is_none()
            && insert.is_none()
            && delete.is_none()
            && font_size.is_none()
            && color.is_none()
            && weight.is_none()
        {
            return Err(format!(
                "edits[{i}] 至少要有 text、insert、delete、font_size、color、weight 之一"
            ));
        }
        edits.push(TextEdit {
            id,
            find,
            page,
            text,
            insert,
            delete,
            line_width,
            reflow,
            font_size,
            color,
            weight,
        });
    }
    Ok(edits)
}

/// `insert` 入参：`{ at?: 整数 ≥ 0, text: 字符串 }`。
fn parse_insert(value: &Value) -> Result<InsertSpec, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "必须是对象 { at?, text }".to_string())?;
    let text = obj
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| "需要 text 字符串".to_string())?
        .to_string();
    let at = match obj.get("at") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .ok_or_else(|| "at 必须是非负整数".to_string())?
                .min(usize::MAX as u64) as usize,
        ),
    };
    Ok(InsertSpec { at, text })
}

/// `delete` 入参：`{ from: 整数 ≥ 0, len: 整数 ≥ 1 }`。
fn parse_delete(value: &Value) -> Result<DeleteSpec, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| "必须是对象 { from, len }".to_string())?;
    let from = obj
        .get("from")
        .and_then(Value::as_u64)
        .ok_or_else(|| "需要 from（非负整数）".to_string())?
        .min(usize::MAX as u64) as usize;
    let len = obj
        .get("len")
        .and_then(Value::as_u64)
        .ok_or_else(|| "需要 len（正整数）".to_string())?
        .min(usize::MAX as u64) as usize;
    if len == 0 {
        return Err("len 必须大于 0".to_string());
    }
    Ok(DeleteSpec { from, len })
}

/// 颜色入参：`[r, g, b]`（0–1 浮点）或 `#rrggbb`。
fn parse_color(value: &Value) -> Result<[f32; 3], String> {
    if let Some(s) = value.as_str() {
        let hex = s
            .strip_prefix('#')
            .ok_or_else(|| "字符串要以 # 开头（#rrggbb）".to_string())?;
        if hex.len() != 6 || !hex.is_ascii() {
            return Err("应为 #rrggbb".to_string());
        }
        let mut out = [0f32; 3];
        for (i, slot) in out.iter_mut().enumerate() {
            let part = &hex[i * 2..i * 2 + 2];
            let n =
                u8::from_str_radix(part, 16).map_err(|_| "不是合法的十六进制颜色".to_string())?;
            *slot = n as f32 / 255.0;
        }
        Ok(out)
    } else if let Some(arr) = value.as_array() {
        if arr.len() != 3 {
            return Err("数组要正好 3 个数 [r,g,b]".to_string());
        }
        let mut out = [0f32; 3];
        for (i, v) in arr.iter().enumerate() {
            let n = v.as_f64().ok_or_else(|| "数组元素必须是数字".to_string())?;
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
/// 降级（字体没有可用度量 → 只改内容不重排）写进 `warnings`，不算错误。
fn apply_text_edit(
    doc: &mut lopdf::Document,
    path: &Path,
    index: usize,
    op: &TextEdit,
    warnings: &mut Vec<String>,
) -> Result<usize, String> {
    let (page0, old_text) = match (&op.id, &op.find) {
        (Some(id), _) => {
            resolve_id_line(path, id).map_err(|e| format!("edits[{index}]（id={id}）：{e}"))?
        }
        (None, Some(find)) => (op.page, find.clone()),
        (None, None) => return Err(format!("edits[{index}] 需要 id 或 find 之一")),
    };
    let new_text_owned =
        resolve_new_text(&old_text, op).map_err(|e| format!("edits[{index}]：{e}"))?;
    let new_text = new_text_owned.as_deref().filter(|t| *t != old_text);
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
                // 超宽时按行宽在本行内重排（改写内容流）；不超宽就走原地改。
                let page_id = doc.get_pages().get(&page_no).copied();
                let reflowed = match page_id {
                    Some(page_id) => {
                        rewrite_line_ops(doc, page_no, page_id, &old_text, new_text, op, index)?
                    }
                    None => Reflow::NotNeeded,
                };
                match reflowed {
                    Reflow::Rewritten => {
                        // 重排把这一行拆成了多个 Tj：样式按整段文本找不到单个目标，
                        // apply_styles_on_page 会返回 0 并把样式悄悄跳过。按票 04 的约定
                        // （样式找不到目标 → 整批不写盘 + errors[]），这里直接报错。
                        if op.wants_style() {
                            return Err(format!(
                                "edits[{index}]：第 {page_no} 页这一行被重排成多行，样式（font_size / color / weight）无法定位；请把内容重排与样式改动分开调用 edit"
                            ));
                        }
                        changed = true;
                        target_text = new_text.to_string();
                    }
                    // 没有度量来源 → 只改内容不重排，并给一条提示。
                    other => {
                        if let Reflow::NoMetrics(font) = other {
                            warnings.push(format!(
                                "edits[{index}]：第 {page_no} 页的字体 {font} 没有可用度量，已降级为只改内容不重排"
                            ));
                        }
                        replace_line_text(doc, page_no, &old_text, new_text, index)?;
                        let after = doc.extract_text(&[page_no]).unwrap_or_default();
                        if after != before {
                            changed = true;
                            target_text = new_text.to_string();
                        }
                    }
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

/// 用目标 `Tj`/`TJ` 当前生效字体的编码把 `new_text` 写回内容流：原地改字符串操作数，
/// 不动操作序列（`Tj` 仍是一个 `Tj`，`TJ` 的字距数字原样留着）。
/// 有编不出来的字 → Err（逐字列出缺的字 + 字体名），一个字节都不改。
fn replace_line_text(
    doc: &mut lopdf::Document,
    page_no: u32,
    old_text: &str,
    new_text: &str,
    index: usize,
) -> Result<(), String> {
    let Some(page_id) = doc.get_pages().get(&page_no).copied() else {
        return Err(format!("edits[{index}]：第 {page_no} 页不存在"));
    };
    // 第一段（只读 doc）：先把每条命中要写进去的字节算出来 —— 缺字在这里就报错。
    let planned: Vec<(usize, Vec<u8>)> = {
        let hits = find_target_ops_meta(doc, page_id, old_text)?;
        if hits.is_empty() {
            // 页面上没有整段 == old_text 的 Tj/TJ：不改内容（调用方按 before/after 判定没命中）。
            return Ok(());
        }
        let encodings = page_font_encodings(doc, page_id)?;
        let mut planned = Vec::with_capacity(hits.len());
        for hit in &hits {
            let (encoding, label) = encodings.get(&hit.font_name).ok_or_else(|| {
                format!(
                    "edits[{index}]：第 {page_no} 页的字体资源里没有 {}",
                    String::from_utf8_lossy(&hit.font_name)
                )
            })?;
            check_encodable(encoding, label, new_text, index)?;
            planned.push((hit.index, encoding.string_to_bytes(new_text)));
        }
        planned
    };

    // 第二段（要改 doc）：把字节写回对应的操作，其余操作原样保留。
    let data = doc.get_page_content(page_id);
    let mut content = lopdf::content::Content::decode(&data)
        .map_err(|e| format!("第 {page_no} 页内容流解码失败：{e}"))?;
    for (op_index, bytes) in planned {
        let Some(operation) = content.operations.get_mut(op_index) else {
            return Err(format!(
                "edits[{index}]：第 {page_no} 页第 {op_index} 个操作不存在"
            ));
        };
        write_op_text(operation, &bytes);
    }
    let encoded = content
        .encode()
        .map_err(|e| format!("第 {page_no} 页内容流编码失败：{e}"))?;
    doc.change_page_content(page_id, encoded)
        .map_err(|e| format!("第 {page_no} 页写回内容流失败：{e}"))
}

/// 把一个 `Tj`/`TJ` 的整段文字换成给定字节：整段写进第一个字符串槽，其余字符串槽清空
/// （`TJ` 里的字距数字不动）—— 与 lopdf `replace_text` 的口径一致。
fn write_op_text(operation: &mut lopdf::content::Operation, bytes: &[u8]) {
    let mut placed = false;
    for operand in operation.operands.iter_mut() {
        match operand {
            lopdf::Object::String(b, _) => {
                *b = if placed { Vec::new() } else { bytes.to_vec() };
                placed = true;
            }
            lopdf::Object::Array(items) => {
                for item in items.iter_mut() {
                    if let lopdf::Object::String(b, _) = item {
                        *b = if placed { Vec::new() } else { bytes.to_vec() };
                        placed = true;
                    }
                }
            }
            _ => {}
        }
    }
}

/// 页面上每个字体资源名 → (编码, 展示名)；展示名优先 `/BaseFont`，取不到退回资源名。
fn page_font_encodings(
    doc: &lopdf::Document,
    page_id: lopdf::ObjectId,
) -> Result<std::collections::BTreeMap<Vec<u8>, (lopdf::Encoding<'_>, String)>, String> {
    let fonts = doc
        .get_page_fonts(page_id)
        .map_err(|e| format!("取页面字体失败：{e}"))?;
    let mut out = std::collections::BTreeMap::new();
    for (name, font) in fonts {
        let encoding = font
            .get_font_encoding(doc)
            .map_err(|e| format!("取字体编码失败：{e}"))?;
        let label = match font.get(b"BaseFont").and_then(lopdf::Object::as_name) {
            Ok(base) => String::from_utf8_lossy(base).to_string(),
            Err(_) => String::from_utf8_lossy(&name).to_string(),
        };
        out.insert(name, (encoding, label));
    }
    Ok(out)
}

/// `new_text` 里这个字体「编不出来的字」→ Err，消息里逐字列出缺的字与字体名。
/// 判据是编码往返：`string_to_bytes(单字)` 非空，且这些字节解得回同一个字。
fn check_encodable(
    encoding: &lopdf::Encoding,
    font: &str,
    text: &str,
    index: usize,
) -> Result<(), String> {
    let missing = missing_glyphs(encoding, text);
    if missing.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = missing.iter().map(|ch| ch.to_string()).collect();
    Err(format!(
        "edits[{index}]：字体 {font} 的子集里没有这些字的字形：{}",
        list.join("、")
    ))
}

/// 逐字往返校验：编不出字节、或字节解不回同一个字的 → 记入缺字（按出现顺序去重）。
fn missing_glyphs(encoding: &lopdf::Encoding, text: &str) -> Vec<char> {
    let mut missing: Vec<char> = Vec::new();
    for ch in text.chars() {
        let mut buf = [0u8; 4];
        let one: &str = ch.encode_utf8(&mut buf);
        let bytes = encoding.string_to_bytes(one);
        let round_trips = !bytes.is_empty()
            && encoding
                .bytes_to_string(&bytes)
                .map(|back| back == one)
                .unwrap_or(false);
        if !round_trips && !missing.contains(&ch) {
            missing.push(ch);
        }
    }
    missing
}

/// 这一条 edit 要写进去的新文本：`text` / `insert` / `delete` 三选一；都没有 → None。
/// 下标按原行文本的**字符**（不是字节）算。
fn resolve_new_text(old_text: &str, op: &TextEdit) -> Result<Option<String>, String> {
    let chars: Vec<char> = old_text.chars().collect();
    if let Some(text) = &op.text {
        return Ok(Some(text.clone()));
    }
    if let Some(ins) = &op.insert {
        let at = ins.at.unwrap_or(chars.len());
        if at > chars.len() {
            return Err(format!(
                "insert.at={at} 越界：这一行只有 {} 个字符（下标 0 起）",
                chars.len()
            ));
        }
        let mut out: String = chars[..at].iter().collect();
        out.push_str(&ins.text);
        out.extend(chars[at..].iter());
        return Ok(Some(out));
    }
    if let Some(del) = &op.delete {
        if del.from >= chars.len() {
            return Err(format!(
                "delete.from={} 越界：这一行只有 {} 个字符（下标 0 起）",
                del.from,
                chars.len()
            ));
        }
        let end = del
            .from
            .checked_add(del.len)
            .filter(|e| *e <= chars.len())
            .ok_or_else(|| {
                format!(
                    "delete 越界：from={} + len={} 超过这一行的 {} 个字符",
                    del.from,
                    del.len,
                    chars.len()
                )
            })?;
        let mut out: String = chars[..del.from].iter().collect();
        out.extend(chars[end..].iter());
        return Ok(Some(out));
    }
    Ok(None)
}

/// 一个 `Tj` / `TJ` 命中的上下文（重排要用）：操作下标、字体资源名、字号、行起点 x。
struct TextOpHit {
    index: usize,
    font_name: Vec<u8>,
    font_size: f64,
    start_x: f64,
}

/// 找页面上「解码后的文本 == target」的 `Tj` / `TJ` 操作，并带出重排要用的上下文。
fn find_target_ops_meta(
    doc: &lopdf::Document,
    page_id: lopdf::ObjectId,
    target: &str,
) -> Result<Vec<TextOpHit>, String> {
    let encodings: std::collections::BTreeMap<Vec<u8>, lopdf::Encoding> =
        page_font_encodings(doc, page_id)?
            .into_iter()
            .map(|(name, (encoding, _))| (name, encoding))
            .collect();
    let data = doc.get_page_content(page_id);
    let content =
        lopdf::content::Content::decode(&data).map_err(|e| format!("内容流解码失败：{e}"))?;
    let mut hits = Vec::new();
    // (编码, 字体资源名, 字号)；行起点 x 由最近一次 Td/TD/Tm 推出来（BT 归零）。
    let mut current: Option<(&lopdf::Encoding, Vec<u8>, f64)> = None;
    let mut start_x = 0.0f64;
    for (i, operation) in content.operations.iter().enumerate() {
        match operation.operator.as_str() {
            "BT" => start_x = 0.0,
            "Tf" => {
                let name = operation
                    .operands
                    .first()
                    .and_then(|o| o.as_name().ok())
                    .map(|n| n.to_vec());
                let size = operation
                    .operands
                    .get(1)
                    .and_then(|o| o.as_float_f64().ok())
                    .unwrap_or(0.0);
                current = match name {
                    Some(name) => encodings.get(&name).map(|e| (e, name, size)),
                    None => None,
                };
            }
            "Td" | "TD" => {
                if let Some(x) = operation
                    .operands
                    .first()
                    .and_then(|o| o.as_float_f64().ok())
                {
                    start_x = x;
                }
            }
            "Tm" => {
                if let Some(x) = operation
                    .operands
                    .get(4)
                    .and_then(|o| o.as_float_f64().ok())
                {
                    start_x = x;
                }
            }
            "Tj" | "TJ" => {
                if let Some((encoding, name, size)) = &current {
                    if op_text(encoding, operation)? == target {
                        hits.push(TextOpHit {
                            index: i,
                            font_name: name.clone(),
                            font_size: *size,
                            start_x,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(hits)
}

/// 第 `page_index`（0 起）页的页 box `[x0, y0, x1, y1]`；页面缺 `/CropBox`/`/MediaBox` → None。
/// 复用 `images::page_box`（同一套 CropBox → MediaBox → 沿 `/Parent` 继承的逻辑），不另造一套。
fn page_box_of(doc: &lopdf::Document, page_index: u32) -> Option<[f64; 4]> {
    let page_id = *doc.get_pages().get(&(page_index + 1))?;
    images::page_box(doc, page_id)
}

/// 第 `page_index`（0 起）页的 `/Rotate`（0 / 90 / 180 / 270）；读不到页结构 → `None`
/// （与 `width` / `height` 同一条纪律：不知道就报 `null`，不拿 `0` 冒充）。
fn page_rotate_of(doc: &lopdf::Document, page_index: u32) -> Option<i64> {
    let page_id = *doc.get_pages().get(&(page_index + 1))?;
    images::page_rotate(doc, page_id)
}

/// PDF 下原点的 `(y, height)` → 左上原点的 y（页顶为 0、向下增大）：`page[3] − (y + height)`。
/// 换成 `images::top_left_y` 那一个式子（`f32` 的 `Rect` 结果也留在 f32 里，
/// `x`/`width`/`height` 的类型与数值都不动）。`/Rotate` 未归一化（已知缺口）；缺页 box → 保持原值。
fn top_left_y(page: Option<[f64; 4]>, y_pdf: f32, height: f32) -> f32 {
    match page {
        Some(page) => images::top_left_y(page, y_pdf as f64, height as f64) as f32,
        None => y_pdf,
    }
}

/// 页尺寸（pt）：页 box 的宽与高。`inspect` 的 `pages[].width` / `height` 与重排用的页宽
/// 都从这一个类型出，别再各自算一遍 `page[2] − page[0]`。
#[derive(Clone, Copy)]
struct PageSize {
    width: f64,
    height: f64,
}

impl PageSize {
    /// 页 box `[x0, y0, x1, y1]`（见 `page_box_of`）→ 宽高。
    fn of_box(page: [f64; 4]) -> Self {
        Self {
            width: page[2] - page[0],
            height: page[3] - page[1],
        }
    }
}

/// 页面宽度（pt）：`/CropBox` → `/MediaBox`（沿 `/Parent` 继承链）那一块页 box 的宽度。
/// 直接用 `images::page_box`，与 `inspect` 的 bbox 换算同源，不另造一套继承逻辑。
fn page_width(doc: &lopdf::Document, page_id: lopdf::ObjectId) -> Option<f64> {
    Some(PageSize::of_box(images::page_box(doc, page_id)?).width)
}

/// CJK 字符：字与字之间可以断行。
fn is_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x1100..=0x11FF | 0x2E80..=0x302F | 0x3040..=0x30FF | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFF60)
}

/// 贪心断行：拉丁文在空格处断（断行处的空格丢弃），CJK 字之间可断。
/// 任意一行自己就超宽（不可断的长词）→ Err（带行号、所需宽度、行宽上限）。
fn wrap_text(
    text: &str,
    metrics: &metrics::Metrics,
    font_size: f64,
    line_width: f64,
) -> Result<Vec<String>, String> {
    if text.is_empty() {
        return Ok(vec![String::new()]);
    }
    // 切成不可再分的单元：(单元文本, 它前面原本有空格)。
    let mut tokens: Vec<(String, bool)> = Vec::new();
    let mut pending_space = false;
    let mut word = String::new();
    let mut word_space_before = false;
    let flush = |word: &mut String, space_before: &mut bool, tokens: &mut Vec<(String, bool)>| {
        if !word.is_empty() {
            tokens.push((std::mem::take(word), *space_before));
            *space_before = false;
        }
    };
    for ch in text.chars() {
        if ch.is_whitespace() {
            flush(&mut word, &mut word_space_before, &mut tokens);
            pending_space = true;
        } else if is_cjk(ch) {
            flush(&mut word, &mut word_space_before, &mut tokens);
            tokens.push((ch.to_string(), pending_space));
            pending_space = false;
        } else if word.is_empty() {
            word.push(ch);
            word_space_before = pending_space;
            pending_space = false;
        } else {
            word.push(ch);
        }
    }
    flush(&mut word, &mut word_space_before, &mut tokens);

    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for (token, space_before) in tokens {
        let glued = if line.is_empty() {
            token.clone()
        } else if space_before {
            format!(" {token}")
        } else {
            token.clone()
        };
        let candidate = format!("{line}{glued}");
        if metrics.width(&candidate, font_size) <= line_width {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        let needed = metrics.width(&token, font_size);
        if needed > line_width {
            return Err(format!(
                "断行后第 {} 行仍超宽：需要 {needed:.1}pt，行宽上限 {line_width:.1}pt（{token:?} 不可断）",
                lines.len() + 1
            ));
        }
        line = token;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.is_empty() {
        // 全是空白字符：断不出任何一行。绝不能返回空列表 —— 调用方要拿第一行写 Tj。
        return Err(format!(
            "重排后没有任何一行可写：这段文本全是空白（{} 个字符），断不出内容",
            text.chars().count()
        ));
    }
    Ok(lines)
}

/// 重排的三种结果：改写了内容流 / 不用重排 / 没有度量来源（调用方降级 + 提示）。
enum Reflow {
    Rewritten,
    NotNeeded,
    /// 退化的字体展示名（`/BaseFont`，取不到就用资源名）。
    NoMetrics(String),
}

/// 超宽时把命中的那一个 `Tj`/`TJ` 改写成多行（`TL 行高` + `T*` + `Tj` …）；
/// 不超宽（或 `reflow: false`）→ `NotNeeded`，调用方继续原地改；
/// 字体既没有 `/Widths`、也没有嵌入字体程序、也不是标准 14 → `NoMetrics`（降级只改内容）。
fn rewrite_line_ops(
    doc: &mut lopdf::Document,
    page_no: u32,
    page_id: lopdf::ObjectId,
    old_text: &str,
    new_text: &str,
    op: &TextEdit,
    index: usize,
) -> Result<Reflow, String> {
    if !op.reflow {
        return Ok(Reflow::NotNeeded);
    }
    let hits = find_target_ops_meta(doc, page_id, old_text)?;
    if hits.is_empty() {
        return Ok(Reflow::NotNeeded);
    }
    // 内容流先解码成自有数据：后面既要用它算上一处 `TL`，又要按它拼新序列。
    let data = doc.get_page_content(page_id);
    let mut content = lopdf::content::Content::decode(&data)
        .map_err(|e| format!("第 {page_no} 页内容流解码失败：{e}"))?;
    // 第一段（只借 doc）：量宽度、断行，并把替换用的新操作序列准备好。
    let plans = {
        let page_w = page_width(doc, page_id);
        let encodings = page_font_encodings(doc, page_id)?;
        let mut plans: Vec<(usize, Vec<lopdf::content::Operation>)> = Vec::new();
        let mut any_wrap = false;
        for hit in &hits {
            if hit.font_size <= 0.0 {
                return Err(format!(
                    "edits[{index}]：第 {page_no} 页的这一行没有可用字号"
                ));
            }
            let font_name = String::from_utf8_lossy(&hit.font_name).to_string();
            let (encoding, label) = encodings.get(&hit.font_name).ok_or_else(|| {
                format!("edits[{index}]：第 {page_no} 页的字体资源里没有 {font_name}")
            })?;
            // 缺字先报：编不出来的字不许静默变成 `?` 或空（重排也一样）。
            check_encodable(encoding, label, new_text, index)?;
            // 行宽：给了就用；没给 = 页宽 − 2 × 本行起点 x。
            let line_width = match op.line_width {
                Some(w) => w,
                None => {
                    let page_w = page_w.ok_or_else(|| {
                        format!(
                            "edits[{index}]：第 {page_no} 页没有可用页宽（CropBox/MediaBox），也没给 line_width"
                        )
                    })?;
                    let w = page_w - 2.0 * hit.start_x;
                    if w <= 0.0 {
                        return Err(format!(
                            "edits[{index}]：第 {page_no} 页这一行的可用行宽 ≤ 0（页宽 {page_w:.1}pt，行起点 x={:.1}pt）",
                            hit.start_x
                        ));
                    }
                    w
                }
            };
            let metrics = match metrics::metrics_for(doc, page_id, &hit.font_name) {
                Some(m) => m,
                // 没有度量来源：不报错，交回调用方走「只改内容不重排」并提示。
                None => return Ok(Reflow::NoMetrics(label.clone())),
            };
            let lines = if metrics.width(new_text, hit.font_size) <= line_width {
                vec![new_text.to_string()]
            } else {
                any_wrap = true;
                wrap_text(new_text, &metrics, hit.font_size, line_width)
                    .map_err(|e| format!("edits[{index}]：第 {page_no} 页{e}"))?
            };
            // 重排要用 `TL` 设行距：记下这一行之前的行距，写完还回去，别污染后续 `T*`/`'`。
            let prev_leading = content.operations[..hit.index]
                .iter()
                .rev()
                .find(|o| o.operator == "TL")
                .and_then(|o| o.operands.first())
                .and_then(|o| o.as_float_f64().ok())
                .unwrap_or(0.0);
            plans.push((
                hit.index,
                line_ops(encoding, &lines, hit.font_size, prev_leading)
                    .map_err(|e| format!("edits[{index}]：第 {page_no} 页{e}"))?,
            ));
        }
        if !any_wrap {
            // 一条都不超宽 → 调用方原地改（不动操作序列）。
            return Ok(Reflow::NotNeeded);
        }
        plans
    };

    // 第二段（要改 doc）：把命中的操作换成新序列，其余操作原样保留。
    let mut by_index: std::collections::BTreeMap<usize, Vec<lopdf::content::Operation>> =
        plans.into_iter().collect();
    let mut ops = Vec::with_capacity(content.operations.len() + 8);
    for (i, operation) in content.operations.into_iter().enumerate() {
        match by_index.remove(&i) {
            Some(replacement) => ops.extend(replacement),
            None => ops.push(operation),
        }
    }
    content.operations = ops;
    let encoded = content
        .encode()
        .map_err(|e| format!("第 {page_no} 页内容流编码失败：{e}"))?;
    doc.change_page_content(page_id, encoded)
        .map_err(|e| format!("第 {page_no} 页写回内容流失败：{e}"))?;
    Ok(Reflow::Rewritten)
}

/// 一条命中的新操作序列：原位置放第一行 `Tj`，后面每行用 `T*` + `Tj`（行距由 `TL` 给出）。
/// `T*` 走文本行距（与 `Td(0, -行高)` 等价），并且让 `extract_text` 认出行断；
/// 写完把 `TL` 还原成重排前的值（`restore_leading`），不污染后续 `T*`/`'` 操作。
/// `lines` 空 → Err（不 panic、也不悄悄丢掉这一行的内容）。
fn line_ops(
    encoding: &lopdf::Encoding,
    lines: &[String],
    font_size: f64,
    restore_leading: f64,
) -> Result<Vec<lopdf::content::Operation>, String> {
    let show = |text: &str| {
        lopdf::content::Operation::new(
            "Tj",
            vec![lopdf::Object::String(
                encoding.string_to_bytes(text),
                lopdf::StringFormat::Literal,
            )],
        )
    };
    let Some((first, rest)) = lines.split_first() else {
        return Err("重排后没有任何一行可写（这一段文本可能全是空白）".to_string());
    };
    let mut ops = vec![show(first)];
    if !rest.is_empty() {
        ops.push(lopdf::content::Operation::new(
            "TL",
            vec![lopdf::Object::Real(font_size * 1.2)],
        ));
        for line in rest {
            ops.push(lopdf::content::Operation::new("T*", vec![]));
            ops.push(show(line));
        }
        ops.push(lopdf::content::Operation::new(
            "TL",
            vec![lopdf::Object::Real(restore_leading)],
        ));
    }
    Ok(ops)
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
        let tf_idx = (0..idx)
            .rev()
            .find(|&i| content.operations[i].operator == "Tf");
        let Some(tf_idx) = tf_idx else {
            if op.font_size.is_some() || op.weight.is_some() {
                return Err(format!(
                    "第 {page_no} 页：目标文字前没有 Tf，改不了字号/字重"
                ));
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
    let content =
        lopdf::content::Content::decode(&data).map_err(|e| format!("内容流解码失败：{e}"))?;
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
    let resources =
        resolve_dict(doc, &resources_obj).ok_or_else(|| "Resources 不是字典".to_string())?;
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

/// 标准 14 字体 → 粗体变体的整张表。网页端「粗体开关能不能点」靠同一张表预判
/// （`package/payload/web/pdf-edit.mjs` 的 `STANDARD_14`），`tests::ui` 有 drift 断言 —— 加字体只改这里。
const BOLD_VARIANTS: &[(&str, &str)] = &[
    ("Helvetica", "Helvetica-Bold"),
    ("Helvetica-Oblique", "Helvetica-BoldOblique"),
    ("Helvetica-Bold", "Helvetica-Bold"),
    ("Helvetica-BoldOblique", "Helvetica-BoldOblique"),
    ("Times-Roman", "Times-Bold"),
    ("Times-Italic", "Times-BoldItalic"),
    ("Times-Bold", "Times-Bold"),
    ("Times-BoldItalic", "Times-BoldItalic"),
    ("Courier", "Courier-Bold"),
    ("Courier-Oblique", "Courier-BoldOblique"),
    ("Courier-Bold", "Courier-Bold"),
    ("Courier-BoldOblique", "Courier-BoldOblique"),
];

/// 标准 14 字体 → 粗体变体；不是标准 14 → None。
fn bold_variant(base: &str) -> Option<&'static str> {
    BOLD_VARIANTS
        .iter()
        .find(|(name, _)| *name == base)
        .map(|(_, bold)| *bold)
}

/// 把 inspect 的片段 id（`p{页}-t{序号}`）解析成「页（0 起）+ 该片段文本」。
fn resolve_id_line(path: &Path, id: &str) -> Result<(Option<u32>, String), String> {
    let rest = id
        .strip_prefix('p')
        .ok_or_else(|| format!("片段 id 不合法：{id}"))?;
    let (page_text, index_text) = rest
        .split_once("-t")
        .ok_or_else(|| format!("片段 id 不合法：{id}（应为 p<页>-t<序号>）"))?;
    let page: usize = page_text
        .parse()
        .map_err(|_| format!("片段 id 不合法：{id}"))?;
    let index: usize = index_text
        .parse()
        .map_err(|_| format!("片段 id 不合法：{id}"))?;
    let mut editor =
        pdf_oxide::editor::DocumentEditor::open(path).map_err(|e| format!("打开 PDF 失败：{e}"))?;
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
    target.with_file_name(format!("{name}.tmp.{}.{}", std::process::id(), nanos_now()))
}

/// 当前时间的纳秒数（临时文件名去重用）。
fn nanos_now() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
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

/// `edit` 的输出落点：`file`（缺省，写盘）或 `blob`（写宿主 `incoming`、返回 `$blob`）。
#[derive(Clone, Copy, PartialEq)]
enum EditOutput {
    File,
    Blob,
}

/// 解析 `edit.output`：缺省 `file`；只认 `"file"` 与 `"blob"`。
fn parse_edit_output(arguments: &Value) -> Result<EditOutput, String> {
    match arguments.get("output") {
        None | Some(Value::Null) => Ok(EditOutput::File),
        Some(Value::String(s)) if s == "file" => Ok(EditOutput::File),
        Some(Value::String(s)) if s == "blob" => Ok(EditOutput::Blob),
        Some(other) => Err(format!("output 只能是 \"file\" 或 \"blob\"，收到 {other}")),
    }
}

/// `edit` 产物的交付方式。`Blob` 带着它需要的东西（temp 根与结果名），
/// 省得交付那一步再回头猜一次配置。
enum EditSink<'a> {
    /// 写盘：原样返回一份 JSON 结果。
    File,
    /// 交回调用方：落宿主 `incoming` 并返回 `$blob`。
    Blob { temp: &'a Path, name: String },
}

/// `output: "blob"` 的结果名：沿用输入 PDF 的文件名（下载时能认出是哪份），取不到就 `edited.pdf`。
fn blob_name_of(input: &Path) -> String {
    input
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "edited.pdf".to_string())
}

/// 解析 `render` 的两个参数：`page`（必填，0 起整数）与 `dpi`（缺省 144，1..=300）。
fn parse_render_args(arguments: &Value) -> Result<(usize, u32), String> {
    let page = match arguments.get("page") {
        None | Some(Value::Null) => return Err("缺少参数 page".to_string()),
        Some(v) => {
            v.as_u64()
                .ok_or_else(|| format!("page 必须是 0 起的整数，收到 {v}"))? as usize
        }
    };
    let dpi = match arguments.get("dpi") {
        None | Some(Value::Null) => DEFAULT_RENDER_DPI,
        Some(v) => match v.as_u64() {
            Some(n) if (1..=MAX_RENDER_DPI).contains(&n) => n as u32,
            _ => {
                return Err(format!(
                    "dpi 必须是 1..={MAX_RENDER_DPI} 之间的整数，收到 {v}"
                ))
            }
        },
    };
    Ok((page, dpi))
}

/// 这一页在 `dpi` 下应渲染出的像素尺寸：与 pdf_oxide 的算法同口径 ——
/// 先把 `/CropBox` 与 `/MediaBox` 求交（不重叠就退回 MediaBox），`/Rotate` 是 90/270 就交换轴，
/// 再 `ceil(边 × dpi / 72)`。
fn render_pixels(page_info: &pdf_oxide::document::PageInfo, dpi: u32) -> (u32, u32) {
    let media = &page_info.media_box;
    let (box_w, box_h) = match &page_info.crop_box {
        None => (media.width, media.height),
        Some(crop) => {
            let x0 = crop.x.max(media.x);
            let y0 = crop.y.max(media.y);
            let x1 = (crop.x + crop.width).min(media.x + media.width);
            let y1 = (crop.y + crop.height).min(media.y + media.height);
            if x1 <= x0 || y1 <= y0 {
                (media.width, media.height)
            } else {
                (x1 - x0, y1 - y0)
            }
        }
    };
    let quarter_turn = matches!(page_info.rotation.rem_euclid(360), 90 | 270);
    let (w, h) = if quarter_turn {
        (box_h, box_w)
    } else {
        (box_w, box_h)
    };
    let scale = dpi as f32 / 72.0;
    (
        ((w * scale).ceil() as u32).max(1),
        ((h * scale).ceil() as u32).max(1),
    )
}

impl Plugin for PdfEdit {
    const CAPABILITIES: &'static [&'static str] = &[CAP_INSPECT, CAP_EDIT, CAP_RENDER];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            CAP_INSPECT => self.inspect(arguments),
            CAP_EDIT => self.edit(arguments),
            CAP_RENDER => self.render(arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

/// 活动配置从哪读 —— 两条投递方式给的东西不一样。
///
/// - 协议通道（`serve`，宿主给 `SVCD_CONFIG`）与 `configCheck`：就是那个环境变量指的路径；
/// - **一次性 hook**（`modes: ["tool"]` 的无通道插件，宿主只给 `SVCD_PLUGIN_DIR`、**不给**
///   `SVCD_CONFIG`）：活动配置在 `<SVCD_PLUGIN_DIR>/config`（一个文件）——这是宿主自己的契约
///   （README §8.6）。这一条漏了，hook 里的 `read_root` / `write_root` 会静默变成默认值。
fn load_config_json(context: &Context) -> Option<Value> {
    let path = context.config_path().map(PathBuf::from).or_else(|| {
        std::env::var_os("SVCD_PLUGIN_DIR")
            .filter(|value| !value.is_empty())
            .map(|dir| PathBuf::from(dir).join("config"))
    })?;
    let text = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str(&text).ok()
}

/// 一次 hook 调用的**失败**也走结果通道：`{"ok":false,…}` 打到 stdout、退出 0。
///
/// 宿主的 hook 契约里 stdout 原文就是这次调用的结果，非零退出只回一句 `the hook exited …`
/// （原因只进 `<id>-hooks.log`）—— 所以插件自己的失败（逐项报错、参数不合法、打不开文件）得
/// 作为**结果**交回去，网页端 / MCP 客户端才认得出是什么错。逐项失败的 `{"errors":[…]}` 原样
/// 保留（网页端按 `kind` + 下标标红），其余收成一条 `{"ok":false,"message":"…"}`。
fn failure_envelope(error: &str) -> String {
    let errors = serde_json::from_str::<Value>(error)
        .ok()
        .and_then(|parsed| parsed.get("errors").filter(|list| list.is_array()).cloned());
    match errors {
        Some(errors) => json!({ "ok": false, "errors": errors }).to_string(),
        None => json!({ "ok": false, "message": error }).to_string(),
    }
}

fn main() -> Exit {
    let context = Context::from_env();
    let app = PdfEdit::new(&context);
    // 看宿主怎么起这个进程，两条入口：
    // - `modes: ["tool"]` 的无通道插件由宿主当**一次性 hook** 起：`<exec> <能力名>`，arguments 是
    //   stdin 上的一个 JSON 对象，stdout 就是这次调用的文本结果（README §8.8）；失败也是一次
    //   结果（`failure_envelope`），非零退出留给「这次调用没跑成」；
    // - 没有参数才是协议 1 的读循环（宿主当通道对端用 / 本机手跑）。
    match std::env::args().nth(1) {
        Some(capability) => {
            if let Err(error) = oneshot(app, &capability) {
                println!("{}", failure_envelope(&error));
            }
        }
        None => serve(context, app),
    }
}

#[cfg(test)]
mod tests;
