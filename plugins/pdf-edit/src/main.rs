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
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn declared_capabilities_match_manifest() {
        let manifest = include_str!("../package/manifest.json");
        let v: Value = serde_json::from_str(manifest).expect("manifest is JSON");
        let names: Vec<String> = v["capabilities"]
            .as_array()
            .expect("capabilities array")
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect();
        let mut declared: Vec<String> =
            PdfEdit::CAPABILITIES.iter().map(|s| s.to_string()).collect();
        declared.sort();
        let mut manifest_names = names.clone();
        manifest_names.sort();
        assert_eq!(declared, manifest_names, "CAPABILITIES drift from manifest");
    }

    // ---------- 02 的测试：写回边界与参数校验 ----------

    fn tmpdir(tag: &str) -> PathBuf {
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

    /// 最小 PDF（1 页 1 行文字）。
    fn write_min_pdf(path: &std::path::Path) {
        use lopdf::{dictionary, content::{Content, Operation}, Document, Object, Stream};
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


    fn show(out: &ToolOutcome) -> String {
        match out {
            ToolOutcome::Text(t) => format!("Text({t})"),
            ToolOutcome::Error(e) => format!("Error({e})"),
            ToolOutcome::Blob { name, .. } => format!("Blob({name})"),
        }
    }

    fn is_error(out: &ToolOutcome) -> bool {
        matches!(out, ToolOutcome::Error(_))
    }
    fn text_of(out: &ToolOutcome) -> String {
        match out {
            ToolOutcome::Text(t) => t.clone(),
            other => panic!("expected Text, got {}", show(other)),
        }
    }

    #[test]
    fn read_root_relative_path_is_resolved() {
        let root = tmpdir("readroot");
        write_min_pdf(&root.join("a.pdf"));
        let mut app = PdfEdit::from_config(Some(&json!({ "read_root": root.to_string_lossy() })))
            .expect("config");

        let out = app.call("inspect", &json!({ "path": "a.pdf" }));
        assert!(!is_error(&out), "read_root 相对路径应能解析: {}", show(&out));
        assert!(text_of(&out).contains("\"page_count\":1"));
    }

    #[test]
    fn read_root_escape_is_rejected() {
        let base = tmpdir("escape");
        let root = base.join("sub");
        fs::create_dir_all(&root).unwrap();
        let mut app = PdfEdit::from_config(Some(&json!({ "read_root": root.to_string_lossy() })))
            .expect("config");

        let out = app.call("inspect", &json!({ "path": "../escape.pdf" }));
        assert!(is_error(&out), "越界 (..) 应拒绝: {}", show(&out));
    }

    #[test]
    fn missing_path_is_error() {
        let mut app = PdfEdit::from_config(Some(&json!({}))).expect("config");
        let out = app.call("inspect", &json!({}));
        assert!(is_error(&out), "缺 path 应是 error: {}", show(&out));
    }

    #[test]
    fn oversize_file_is_rejected() {
        let root = tmpdir("maxbytes");
        write_min_pdf(&root.join("big.pdf"));
        let mut app = PdfEdit::from_config(Some(&json!({ "max_bytes": 1 }))).expect("config");

        let out = app.call("inspect", &json!({ "path": root.join("big.pdf").to_string_lossy() }));
        assert!(is_error(&out), "超过 max_bytes 应拒绝: {}", show(&out));
    }

    #[test]
    fn edit_default_saves_under_write_root() {
        let root = tmpdir("writeroot");
        let read_root = root.join("in");
        let write_root = root.join("out");
        fs::create_dir_all(&read_root).unwrap();
        fs::create_dir_all(&write_root).unwrap();
        write_min_pdf(&read_root.join("a.pdf"));

        let mut app = PdfEdit::from_config(Some(&json!({
            "read_root": read_root.to_string_lossy(),
            "write_root": write_root.to_string_lossy(),
        })))
        .expect("config");

        let out = app.call("edit", &json!({ "path": "a.pdf" }));
        assert!(!is_error(&out), "edit 应成功: {}", show(&out));
        assert!(write_root.join("a.pdf").exists(), "edit 默认另存到 write_root/a.pdf");
        assert!(read_root.join("a.pdf").exists(), "原文件保留");
    }

    #[test]
    fn edit_refuses_overwrite_by_default() {
        let root = tmpdir("overwrite");
        let read_root = root.join("in");
        let write_root = root.join("out");
        fs::create_dir_all(&read_root).unwrap();
        fs::create_dir_all(&write_root).unwrap();
        write_min_pdf(&read_root.join("a.pdf"));
        fs::write(write_root.join("a.pdf"), b"x").unwrap();

        let mut app = PdfEdit::from_config(Some(&json!({
            "read_root": read_root.to_string_lossy(),
            "write_root": write_root.to_string_lossy(),
        })))
        .expect("config");

        let out = app.call("edit", &json!({ "path": "a.pdf" }));
        assert!(is_error(&out), "目标已存在且未 overwrite 应报错: {}", show(&out));

        let out2 = app.call("edit", &json!({ "path": "a.pdf", "overwrite": true }));
        assert!(!is_error(&out2), "overwrite:true 应允许覆盖: {}", show(&out2));
    }

    #[test]
    fn edit_explicit_out_path_is_honoured() {
        let root = tmpdir("outpath");
        let read_root = root.join("in");
        fs::create_dir_all(&read_root).unwrap();
        write_min_pdf(&read_root.join("a.pdf"));
        let target = root.join("custom-out.pdf");

        let mut app = PdfEdit::from_config(Some(&json!({
            "read_root": read_root.to_string_lossy(),
        })))
        .expect("config");

        let out = app.call("edit", &json!({
            "path": "a.pdf",
            "out": target.to_string_lossy(),
        }));
        assert!(!is_error(&out), "显式 out 应可写: {}", show(&out));
        assert!(target.exists(), "out 路径应生成文件");
    }

    #[test]
    fn edit_writes_atomically_no_temp_leftover() {
        let root = tmpdir("atomic");
        let read_root = root.join("in");
        let write_root = root.join("out");
        fs::create_dir_all(&read_root).unwrap();
        fs::create_dir_all(&write_root).unwrap();
        write_min_pdf(&read_root.join("a.pdf"));

        let mut app = PdfEdit::from_config(Some(&json!({
            "read_root": read_root.to_string_lossy(),
            "write_root": write_root.to_string_lossy(),
        })))
        .expect("config");

        let out = app.call("edit", &json!({ "path": "a.pdf" }));
        assert!(!is_error(&out), "{}", show(&out));

        let leftovers: Vec<_> = fs::read_dir(&write_root)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "不应留下临时文件: {leftovers:?}");
    }

    #[test]
    fn edit_lock_serializes_same_path() {
        let root = tmpdir("lock");
        let read_root = root.join("in");
        let write_root = root.join("out");
        fs::create_dir_all(&read_root).unwrap();
        fs::create_dir_all(&write_root).unwrap();
        write_min_pdf(&read_root.join("a.pdf"));

        let app = std::sync::Arc::new(std::sync::Mutex::new(
            PdfEdit::from_config(Some(&json!({
                "read_root": read_root.to_string_lossy(),
                "write_root": write_root.to_string_lossy(),
            })))
            .expect("config"),
        ));

        let mut handles = Vec::new();
        for _ in 0..4 {
            let app = app.clone();
            handles.push(std::thread::spawn(move || {
                let mut a = app.lock().unwrap();
                a.call("edit", &json!({ "path": "a.pdf", "overwrite": true }))
            }));
        }
        for h in handles {
            let out = h.join().unwrap();
            assert!(!is_error(&out), "并发 edit 应成功: {}", show(&out));
        }
        assert!(write_root.join("a.pdf").exists());
    }
}
