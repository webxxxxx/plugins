//! pdf-edit — 编辑 PDF 的 svcd 插件（tracer-bullet 第一片：inspect）。
//!
//! 第一版能力：`inspect` —— 打开一个 PDF，逐页给出「可编辑性」与文字行清单。
//! 其余能力（edit / 表单 / 图片）在后续 tracer-bullet 里加。

use serde_json::{json, Value};
use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};
use std::path::PathBuf;

const CAP_INSPECT: &str = "inspect";
const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;

struct PdfEdit {
    /// 读根目录（config.json 的 read_root；空表示不限制）。
    read_root: Option<PathBuf>,
    /// 单个 PDF 大小上限（config.json 的 max_bytes；默认 64 MiB）。
    max_bytes: u64,
}

impl PdfEdit {
    fn new(context: &Context) -> Self {
        let cfg = context.config_json().ok().flatten();
        let read_root = cfg
            .as_ref()
            .and_then(|c| c.get("read_root").and_then(Value::as_str).map(String::from))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let max_bytes = cfg
            .as_ref()
            .and_then(|c| c.get("max_bytes").and_then(Value::as_u64))
            .unwrap_or(DEFAULT_MAX_BYTES);
        Self { read_root, max_bytes }
    }

    /// 把 arguments.path 解析成真实路径：相对路径从 read_root 解析。
    fn resolve_path(&self, arguments: &Value) -> Result<PathBuf, String> {
        let raw = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "缺少参数 path".to_string())?;
        let p = PathBuf::from(raw);
        if p.is_absolute() {
            return Ok(p);
        }
        match &self.read_root {
            Some(root) => Ok(root.join(p)),
            None => Ok(p),
        }
    }

    fn inspect(&self, arguments: &Value) -> ToolOutcome {
        let path = match self.resolve_path(arguments) {
            Ok(p) => p,
            Err(e) => return ToolOutcome::error(e),
        };
        // 先看大小：超过 max_bytes 直接拒绝，不要把整个文件读进内存。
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

        // 用 pdf_oxide 的 DocumentEditor 读页面 DOM。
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
                    // 解析失败不是「不可编辑页」——它是硬错误，agent 不该把它当扫描页跳过。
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
}

impl Plugin for PdfEdit {
    const CAPABILITIES: &'static [&'static str] = &[CAP_INSPECT];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            CAP_INSPECT => self.inspect(arguments),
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
        let mut declared: Vec<String> = PdfEdit::CAPABILITIES.iter().map(|s| s.to_string()).collect();
        declared.sort();
        let mut manifest_names = names.clone();
        manifest_names.sort();
        assert_eq!(declared, manifest_names, "CAPABILITIES drift from manifest");
    }
}
