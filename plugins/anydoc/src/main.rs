// anydoc - local document conversion for svcd, powered by the anydoc crate.
//
// One capability: `convert` turns a document file into GitHub-Flavored
// Markdown. Scanned PDF pages are the one thing anydoc refuses to fake: the
// document errors with `NeedsOcr` instead of returning output that silently
// drops pages. We surface that as a normal result (`needsOcr` + page list) so a
// flow can route the same file to the `ocr` plugin, which rasterizes and reads
// it; the plugin itself never calls another plugin (the host has no such
// channel, see README).

mod config;

use config::Config;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use svcd_plugin::{log_info, oneshot, serve, Context, Plugin, ToolOutcome};

const CAPABILITY: &str = "convert";
const ASSEMBLE: &str = "assemble";

struct Anydoc {
    config: Config,
    plugin_dir: Option<PathBuf>,
}

impl Plugin for Anydoc {
    const CAPABILITIES: &'static [&'static str] = &["convert", "assemble"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            CAPABILITY => self.convert(arguments),
            ASSEMBLE => self.assemble(arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        Some(format!(
            "anydoc {}; read_root={}; max_bytes={}",
            env!("CARGO_PKG_VERSION"),
            self.config
                .read_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(none)".to_string()),
            self.config.max_bytes
        ))
    }
}

impl Anydoc {
    fn convert(&self, arguments: &Value) -> ToolOutcome {
        let path = match document_argument(arguments, &self.config, self.plugin_dir.as_deref()) {
            Ok(path) => path,
            Err(error) => return ToolOutcome::error(error),
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                return ToolOutcome::error(format!("读取 {} 失败：{error}", path.display()))
            }
        };
        if bytes.starts_with(b"%PDF-") {
            return self.convert_pdf(&path, &bytes);
        }
        self.whole_document(&path)
    }

    /// A PDF is read page by page: pages with a text layer keep anydoc's
    /// Markdown, pages anydoc cannot read are reported for the OCR plugin, and
    /// `assemble` puts the two back together in page order.
    ///
    /// Whole documents with no scanned page take the plain `anydoc::to_markdown`
    /// path, so their output is byte-for-byte what anydoc would produce.
    fn convert_pdf(&self, path: &Path, bytes: &[u8]) -> ToolOutcome {
        let process = match pdf_inspector::process_pdf_mem(bytes) {
            Ok(process) => process,
            Err(error) => {
                return ToolOutcome::error(format!("解析 PDF {} 失败：{error}", path.display()))
            }
        };
        if process.pages_needing_ocr.is_empty() {
            return self.whole_document(path);
        }
        // Detection samples content streams and over-reports short or
        // image-heavy text pages; extraction knows which of them yielded none.
        let flagged: Vec<u32> = process
            .pages_needing_ocr
            .iter()
            .map(|page| page.saturating_sub(1))
            .collect();
        let checked = match pdf_inspector::extract_pages_markdown_mem(bytes, Some(&flagged)) {
            Ok(checked) => checked,
            Err(error) => {
                return ToolOutcome::error(format!("解析 PDF {} 失败：{error}", path.display()))
            }
        };
        if checked.pages_needing_ocr.is_empty() {
            return self.whole_document(path);
        }
        let all = match pdf_inspector::extract_pages_markdown_mem(bytes, None) {
            Ok(all) => all,
            Err(error) => {
                return ToolOutcome::error(format!("解析 PDF {} 失败：{error}", path.display()))
            }
        };
        let text_pages: Vec<Value> = all
            .pages
            .iter()
            .filter(|page| !page.needs_ocr && !page.markdown.trim().is_empty())
            .map(|page| {
                json!({
                    "page": page.page + 1,
                    "markdown": page.markdown,
                })
            })
            .collect();
        ToolOutcome::text(
            json!({
                "markdown": "",
                "needsOcr": true,
                "pages": checked.pages_needing_ocr,
                "pageCount": process.page_count,
                "textPages": text_pages,
            })
            .to_string(),
        )
    }

    /// The plain anydoc path, kept in one place so both callers report the same
    /// shapes and errors.
    fn whole_document(&self, path: &Path) -> ToolOutcome {
        match anydoc::to_markdown(path) {
            Ok(markdown) => ToolOutcome::text(converted(markdown).to_string()),
            Err(error) => outcome(path, error),
        }
    }

    /// Put the document back together: every part is one page of Markdown, from
    /// anydoc (text pages) or from the OCR plugin (scanned pages). Parts are
    /// ordered by page number; a page that had no text at all is dropped.
    fn assemble(&self, arguments: &Value) -> ToolOutcome {
        let Some(parts) = arguments.get("parts").and_then(Value::as_array) else {
            return ToolOutcome::error("缺少参数 parts（[{page, markdown}]）");
        };
        let mut pages = std::collections::BTreeMap::<u32, String>::new();
        for part in parts {
            let Some(page) = part.get("page").and_then(Value::as_u64) else {
                return ToolOutcome::error("parts 里每一项都要有整数 page");
            };
            let Some(markdown) = part.get("markdown").and_then(Value::as_str) else {
                return ToolOutcome::error("parts 里每一项都要有字符串 markdown");
            };
            let markdown = markdown.trim();
            if markdown.is_empty() {
                continue;
            }
            if page > u32::MAX as u64 {
                return ToolOutcome::error("parts 里的 page 超出范围");
            }
            // 后写的覆盖先写的：OCR 段排在文字段后面。
            pages.insert(page as u32, markdown.to_string());
        }
        if pages.is_empty() {
            return ToolOutcome::error("parts 里没有可拼装的页面");
        }
        let numbers: Vec<u32> = pages.keys().copied().collect();
        let mut markdown = pages.values().cloned().collect::<Vec<_>>().join("\n\n");
        markdown.push('\n');
        ToolOutcome::text(
            json!({
                "markdown": markdown,
                "pages": numbers,
                "bytes": markdown.len(),
            })
            .to_string(),
        )
    }
}

/// The success shape. `bytes` is the UTF-8 length, which is what the caller
/// pays for when the value travels through the journal.
fn converted(markdown: String) -> Value {
    json!({
        "markdown": markdown,
        "needsOcr": false,
        "bytes": markdown.len(),
    })
}

/// Map a failed conversion to what the caller sees.
///
/// `NeedsOcr` is a normal outcome, not an error: anydoc names the pages it
/// cannot read, and a flow turns that into the `ocr` plugin's input. Every
/// other variant is the document's (or our) problem and stays an error.
fn outcome(path: &Path, error: anydoc::ConvertError) -> ToolOutcome {
    match error {
        anydoc::ConvertError::NeedsOcr { pages, page_count } => ToolOutcome::text(
            json!({
                "markdown": "",
                "needsOcr": true,
                "pages": pages,
                "pageCount": page_count,
            })
            .to_string(),
        ),
        other => ToolOutcome::error(format!("转换 {} 失败：{other}", path.display())),
    }
}

/// `path`: a document path. With `read_root`, relative paths resolve below it,
/// an absolute path outside it is refused, and the file size cap is enforced
/// before any parser sees the bytes.
fn document_argument(
    arguments: &Value,
    config: &Config,
    plugin_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let raw = arguments
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "缺少参数 path（文档路径）".to_string())?;
    let path = PathBuf::from(raw);
    let candidate = match &config.read_root {
        None => path,
        Some(root) => {
            let root = if root.is_absolute() {
                root.clone()
            } else {
                plugin_dir.unwrap_or_else(|| Path::new(".")).join(root)
            };
            let root = root
                .canonicalize()
                .map_err(|error| format!("read_root {} 不可用：{error}", root.display()))?;
            let candidate = if path.is_absolute() {
                path
            } else {
                root.join(path)
            };
            let candidate = candidate
                .canonicalize()
                .map_err(|error| format!("文档 {} 不可用：{error}", candidate.display()))?;
            if !candidate.starts_with(&root) {
                return Err(format!(
                    "文档 {} 不在 read_root {} 内",
                    candidate.display(),
                    root.display()
                ));
            }
            candidate
        }
    };
    let metadata = std::fs::metadata(&candidate)
        .map_err(|error| format!("文档 {} 不可用：{error}", candidate.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} 不是文件", candidate.display()));
    }
    if metadata.len() > config.max_bytes {
        return Err(format!(
            "文档 {} 有 {} 字节，超过 max_bytes={}",
            candidate.display(),
            metadata.len(),
            config.max_bytes
        ));
    }
    Ok(candidate)
}

fn check_config() -> ExitCode {
    let Some(path) = std::env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("anydoc: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    match Config::check(Path::new(&path)) {
        Ok(config) => {
            println!("{}", config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("anydoc: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }

    let context = Context::from_env();
    let config = match Config::load(context.config_path()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("anydoc: {error}");
            return ExitCode::FAILURE;
        }
    };
    let plugin_dir = context.plugin_dir().map(PathBuf::from);
    let app = Anydoc { config, plugin_dir };

    // Dual-mode hook entry. The host runs `<exec> convert` with the caller's
    // arguments on stdin; anything else starts the long-lived service.
    if let Some(capability) = args.first() {
        if capability == CAPABILITY {
            return match oneshot(app, CAPABILITY) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    let line = format!("anydoc.{CAPABILITY}: {error}");
                    println!("{line}");
                    eprintln!("anydoc: {line}");
                    ExitCode::FAILURE
                }
            };
        }
    }

    log_info!("starting anydoc service");
    serve(context, app);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        dir.push(format!("anydoc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join(name)
    }

    /// The tests only ever expect one of the two text outcomes; anything else
    /// names what happened instead of panicking on a missing `Debug`.
    fn text_of(outcome: ToolOutcome) -> String {
        match outcome {
            ToolOutcome::Text(text) => text,
            ToolOutcome::Error(text) => panic!("unexpected error: {text}"),
            ToolOutcome::Blob { name, .. } => panic!("unexpected blob: {name}"),
        }
    }

    fn error_of(outcome: ToolOutcome) -> String {
        match outcome {
            ToolOutcome::Error(text) => text,
            ToolOutcome::Text(text) => panic!("unexpected text: {text}"),
            ToolOutcome::Blob { name, .. } => panic!("unexpected blob: {name}"),
        }
    }

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("read the manifest");
        declared.sort();

        let mut implemented: Vec<String> = Anydoc::CAPABILITIES
            .iter()
            .map(|name| name.to_string())
            .collect();
        implemented.sort();

        assert_eq!(
            declared, implemented,
            "package/manifest.json and Anydoc::CAPABILITIES drifted apart"
        );
    }

    #[test]
    fn a_csv_document_becomes_a_markdown_table() {
        let path = temp_path("numbers.csv");
        std::fs::write(&path, "name,count\nalpha,1\nbeta,2\n").expect("write csv");
        let app = Anydoc {
            config: Config::default(),
            plugin_dir: None,
        };
        let text = text_of(app.convert(&json!({"path": path.to_string_lossy()})));
        let value: Value = serde_json::from_str(&text).expect("json result");
        assert_eq!(value["needsOcr"], json!(false));
        let markdown = value["markdown"].as_str().expect("markdown");
        assert!(markdown.contains("alpha"), "{markdown}");
        assert!(markdown.contains("|"), "a csv becomes a table: {markdown}");
    }

    #[test]
    fn a_scanned_pdf_is_reported_as_needs_ocr() {
        let error = anydoc::ConvertError::NeedsOcr {
            pages: vec![2, 3],
            page_count: 5,
        };
        let text = text_of(outcome(Path::new("scan.pdf"), error));
        let value: Value = serde_json::from_str(&text).expect("json result");
        assert_eq!(value["needsOcr"], json!(true));
        assert_eq!(value["pages"], json!([2, 3]));
        assert_eq!(value["pageCount"], json!(5));
        assert_eq!(value["markdown"], json!(""));
    }

    #[test]
    fn an_unknown_format_is_an_error() {
        let path = temp_path("blob.unknown");
        std::fs::write(&path, b"\x00\x01not a document").expect("write");
        let app = Anydoc {
            config: Config::default(),
            plugin_dir: None,
        };
        let text = error_of(app.convert(&json!({"path": path.to_string_lossy()})));
        assert!(text.contains("失败"), "{text}");
    }

    fn app() -> Anydoc {
        Anydoc {
            config: Config::default(),
            plugin_dir: None,
        }
    }

    #[test]
    fn assemble_orders_parts_by_page_number() {
        let text = text_of(app().assemble(&json!({
            "parts": [
                {"page": 3, "markdown": "## 第三页"},
                {"page": 1, "markdown": "# 第一页"},
                {"page": 2, "markdown": "扫描页 OCR"},
            ]
        })));
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(
            value["markdown"],
            json!("# 第一页\n\n扫描页 OCR\n\n## 第三页\n")
        );
        assert_eq!(value["pages"], json!([1, 2, 3]));
    }

    #[test]
    fn assemble_lets_the_ocr_page_win_and_skips_empty_pages() {
        let text = text_of(app().assemble(&json!({
            "parts": [
                {"page": 2, "markdown": "text layer,"},
                {"page": 2, "markdown": "OCR wins"},
                {"page": 3, "markdown": "   "}
            ]
        })));
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["markdown"], json!("OCR wins\n"));
        assert_eq!(value["pages"], json!([2]));
    }

    #[test]
    fn assemble_without_pages_is_an_error() {
        let text = error_of(app().assemble(&json!({"parts": []})));
        assert!(text.contains("parts"), "{text}");
        let text = error_of(app().assemble(&json!({"parts": [{"page": 1}]})));
        assert!(text.contains("markdown"), "{text}");
    }

    #[test]
    fn a_missing_path_is_a_clear_error() {
        let app = Anydoc {
            config: Config::default(),
            plugin_dir: None,
        };
        let text = error_of(app.convert(&json!({})));
        assert!(text.contains("path"), "{text}");
    }

    #[test]
    fn a_document_over_max_bytes_is_refused_before_parsing() {
        let path = temp_path("big.csv");
        std::fs::write(&path, "x".repeat(4096)).expect("write");
        let config = Config {
            read_root: None,
            max_bytes: 1024,
        };
        let app = Anydoc {
            config,
            plugin_dir: None,
        };
        let text = error_of(app.convert(&json!({"path": path.to_string_lossy()})));
        assert!(text.contains("max_bytes"), "{text}");
    }
}
