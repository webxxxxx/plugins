// ocr - local OCR for svcd, powered by oar-ocr and the Indra model set.
//
// The service keeps one IndraOcr instance alive between calls; the tool mode
// (`ocr <capability>`) loads it for one call and exits. Both paths share the
// same capability body.
//
// Input is an image or a PDF. A PDF is rasterized page by page with `hayro`
// (pure-Rust CPU rasterizer, no pdfium/mupdf to ship) and each page is read
// like an image, so the `anydoc-to-markdown` flow can hand a scanned document
// straight to this plugin.

mod config;

use config::Config;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use image::RgbImage;
use oar_ocr::indra::{IndraOcr, IndraOcrBuilder};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use svcd_plugin::{log_info, serve, Context, Plugin, ToolOutcome};

const CAPABILITY: &str = "ocr";
const MODEL_SUBDIR: &str = "models/indra-ocr";

struct Ocr {
    config: Config,
    model_dir: PathBuf,
    plugin_dir: Option<PathBuf>,
    engine: Option<IndraOcr>,
}

impl Ocr {
    fn new(config: Config, plugin_dir: Option<PathBuf>) -> Self {
        let model_dir = resolve_model_dir(&config, plugin_dir.as_deref());
        Self {
            config,
            model_dir,
            plugin_dir,
            engine: None,
        }
    }

    /// Load the models once. A failed load is not cached: a user who fixes
    /// `models_dir` can retry without restarting the service.
    fn engine(&mut self) -> Result<&IndraOcr, String> {
        if self.engine.is_none() {
            log_info!(
                "loading Indra OCR models from {} (math={}, workers={})",
                self.model_dir.display(),
                self.config.math,
                self.config.workers
            );
            let engine = IndraOcrBuilder::new(&self.model_dir)
                .math(self.config.math)
                .keep_furniture(self.config.keep_furniture)
                .table_heads(self.config.table_heads)
                .workers(self.config.workers)
                .build()
                .map_err(|error| {
                    format!(
                        "加载 OCR 模型失败（{}）：{error}；请检查 models_dir 是否指向 datalab-to/indra-ocr 模型目录",
                        self.model_dir.display()
                    )
                })?;
            self.engine = Some(engine);
        }
        Ok(self.engine.as_ref().expect("engine was just loaded"))
    }

    fn run(&mut self, arguments: &Value) -> ToolOutcome {
        let path = match image_argument(arguments, &self.config, self.plugin_dir.as_deref()) {
            Ok(path) => path,
            Err(error) => return ToolOutcome::error(error),
        };
        let format = match arguments.get("format") {
            None => "json",
            Some(Value::String(format)) => format.as_str(),
            Some(_) => return ToolOutcome::error("format 必须是字符串（json、text 或 markdown）"),
        };
        if !matches!(format, "json" | "text" | "markdown") {
            return ToolOutcome::error("format 只能是 json、text 或 markdown");
        }
        match is_pdf(&path) {
            Ok(true) => self.run_pdf(&path, format, arguments),
            Ok(false) => self.run_image(&path, format),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn run_image(&mut self, path: &Path, format: &str) -> ToolOutcome {
        let image = match oar_ocr::utils::load_image(path) {
            Ok(image) => image,
            Err(error) => {
                return ToolOutcome::error(format!("读取图片 {} 失败：{error}", path.display()))
            }
        };
        let engine = match self.engine() {
            Ok(engine) => engine,
            Err(error) => return ToolOutcome::error(error),
        };
        let mut pages = match engine.predict(vec![image]) {
            Ok(pages) => pages,
            Err(error) => return ToolOutcome::error(format!("OCR 失败：{error}")),
        };
        let Some(page) = pages.pop() else {
            return ToolOutcome::error("OCR 没有返回页面");
        };
        match format {
            "text" => ToolOutcome::text(page_text(&page)),
            "markdown" => ToolOutcome::text(page_markdown(&page)),
            _ => ToolOutcome::text(page_json(&page).to_string()),
        }
    }

    /// PDF input: render the selected pages, OCR each, and join them.
    fn run_pdf(&mut self, path: &Path, format: &str, arguments: &Value) -> ToolOutcome {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                return ToolOutcome::error(format!("读取 {} 失败：{error}", path.display()))
            }
        };
        let pdf = match Pdf::new(bytes) {
            Ok(pdf) => pdf,
            Err(error) => {
                return ToolOutcome::error(format!("解析 PDF {} 失败：{error}", path.display()))
            }
        };
        let total = pdf.pages().len();
        let selection = match page_selection(arguments, total, self.config.pdf_max_pages) {
            Ok(selection) => selection,
            Err(error) => return ToolOutcome::error(error),
        };
        let scale = self.config.pdf_dpi as f32 / 72.0;
        let cache = RenderCache::new();
        let mut read: Vec<(usize, oar_ocr::indra::IndraPage)> = Vec::with_capacity(selection.len());
        for number in selection {
            let image = match render_page(&pdf, &cache, number, scale) {
                Ok(image) => image,
                Err(error) => return ToolOutcome::error(error),
            };
            let engine = match self.engine() {
                Ok(engine) => engine,
                Err(error) => return ToolOutcome::error(error),
            };
            let mut pages = match engine.predict(vec![image]) {
                Ok(pages) => pages,
                Err(error) => {
                    return ToolOutcome::error(format!("第 {} 页 OCR 失败：{error}", number + 1))
                }
            };
            let Some(page) = pages.pop() else {
                return ToolOutcome::error(format!("第 {} 页 OCR 没有返回结果", number + 1));
            };
            read.push((number, page));
        }

        let text = read
            .iter()
            .map(|(_, page)| page_text(page))
            .collect::<Vec<_>>()
            .join("\n\n");
        let markdown = read
            .iter()
            .map(|(_, page)| page_markdown(page))
            .collect::<Vec<_>>()
            .join("\n\n");
        match format {
            "text" => ToolOutcome::text(text),
            "markdown" => ToolOutcome::text(markdown),
            _ => ToolOutcome::text(
                json!({
                    "text": text,
                    "markdown": markdown,
                    "pageCount": total,
                    "pages": read
                        .iter()
                        .map(|(number, page)| {
                            let mut value = page_json(page);
                            value["page"] = json!(number + 1);
                            value
                        })
                        .collect::<Vec<_>>(),
                })
                .to_string(),
            ),
        }
    }
}

impl Plugin for Ocr {
    const CAPABILITIES: &'static [&'static str] = &[CAPABILITY];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            CAPABILITY => self.run(arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        Some(format!(
            "Indra OCR; models={}; loaded={}; workers={}; pdf_dpi={}; pdf_max_pages={}",
            self.model_dir.display(),
            self.engine.is_some(),
            self.config.workers,
            self.config.pdf_dpi,
            self.config.pdf_max_pages
        ))
    }
}

/// One page's plain text: line by line, blank lines dropped.
fn page_text(page: &oar_ocr::indra::IndraPage) -> String {
    page.lines
        .iter()
        .map(|line| line.text.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// One page's Markdown, falling back to plain text when the pipeline produced
/// no Markdown (an empty or almost empty page).
fn page_markdown(page: &oar_ocr::indra::IndraPage) -> String {
    if page.markdown.trim().is_empty() {
        page_text(page)
    } else {
        page.markdown.clone()
    }
}

/// The structured page projection shared by the single-image and PDF paths.
fn page_json(page: &oar_ocr::indra::IndraPage) -> Value {
    json!({
        "text": page_text(page),
        "markdown": page.markdown,
        "width": page.width,
        "height": page.height,
        "rotation": page.rotation,
        "skew": page.skew,
        "vertical": page.vertical,
        "lines": page
            .lines
            .iter()
            .map(|line| json!({
                "text": line.text,
                "bbox": line.bbox,
                "confidence": line.confidence,
            }))
            .collect::<Vec<_>>(),
        "blocks": page
            .blocks
            .iter()
            .map(|block| json!({
                "label": block.label,
                "bbox": block.bbox,
                "text": block.text,
            }))
            .collect::<Vec<_>>(),
    })
}

/// A PDF is recognized by its signature, not its extension: a `.pdf` that is
/// really a PNG still goes down the image path.
fn is_pdf(path: &Path) -> Result<bool, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    let mut head = [0u8; 5];
    match file.read_exact(&mut head) {
        Ok(()) => Ok(&head == b"%PDF-"),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(format!("读取 {} 失败：{error}", path.display())),
    }
}

/// Which pages to read, zero-based. Without `pages` every page is read, but a
/// document over `pdf_max_pages` is refused: each page is rasterized at
/// `pdf_dpi`, so the page count is the memory bound.
fn page_selection(arguments: &Value, total: usize, max_pages: usize) -> Result<Vec<usize>, String> {
    let selected = match arguments.get("pages") {
        None | Some(Value::Null) => (0..total).collect::<Vec<_>>(),
        Some(Value::String(spec)) => parse_pages(spec, total)?,
        Some(Value::Array(items)) => {
            let mut pages = Vec::with_capacity(items.len());
            for item in items {
                let number = item
                    .as_u64()
                    .ok_or_else(|| "pages 数组里只能是整数页码".to_string())?;
                pages.push(check_page(number, total)?);
            }
            pages
        }
        Some(_) => return Err("pages 必须是字符串（如 \"1-3,5\"）或整数数组".to_string()),
    };
    if selected.len() > max_pages {
        return Err(format!(
            "要读 {} 页，超过 pdf_max_pages={max_pages}；用 pages 缩小范围或调高配置",
            selected.len()
        ));
    }
    Ok(selected)
}

/// `"1-3,5"` → zero-based `[0,1,2,4]`. Whitespace and empty segments are
/// ignored so `"1, 3-4"` works too.
fn parse_pages(spec: &str, total: usize) -> Result<Vec<usize>, String> {
    let mut pages = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.split_once('-') {
            Some((start, end)) => {
                let start = start
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| format!("页码范围 {part:?} 不合法"))?;
                let end = end
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| format!("页码范围 {part:?} 不合法"))?;
                if start > end {
                    return Err(format!("页码范围 {part:?} 起点大于终点"));
                }
                for number in start..=end {
                    pages.push(check_page(number, total)?);
                }
            }
            None => {
                let number = part
                    .parse::<u64>()
                    .map_err(|_| format!("页码 {part:?} 不合法"))?;
                pages.push(check_page(number, total)?);
            }
        }
    }
    if pages.is_empty() {
        return Err("pages 没有给出任何页码".to_string());
    }
    Ok(pages)
}

/// 1-based user page number → 0-based index, bounded by the document.
fn check_page(number: u64, total: usize) -> Result<usize, String> {
    if number == 0 {
        return Err("页码从 1 开始".to_string());
    }
    let index = (number - 1) as usize;
    if index >= total {
        return Err(format!("页码 {number} 超出总页数 {total}"));
    }
    Ok(index)
}

/// Render one page onto a white background. The pixmap is premultiplied RGBA;
/// an opaque white background makes the RGB channels the final colors, so the
/// alpha channel can simply be dropped.
fn render_page<'a>(
    pdf: &'a Pdf,
    cache: &RenderCache<'a>,
    index: usize,
    scale: f32,
) -> Result<RgbImage, String> {
    let page = pdf
        .pages()
        .get(index)
        .ok_or_else(|| format!("PDF 没有第 {} 页", index + 1))?;
    let pixmap = render(
        page,
        cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let width = u32::from(pixmap.width());
    let height = u32::from(pixmap.height());
    if width == 0 || height == 0 {
        return Err(format!("第 {} 页渲染成空位图", index + 1));
    }
    let data = pixmap.data_as_u8_slice();
    let mut rgb = Vec::with_capacity(data.len() / 4 * 3);
    for pixel in data.as_chunks::<4>().0 {
        rgb.extend_from_slice(&pixel[..3]);
    }
    RgbImage::from_raw(width, height, rgb)
        .ok_or_else(|| format!("第 {} 页渲染尺寸不合法", index + 1))
}

/// `image`: a path to an image or a PDF. With `read_root`, relative paths
/// resolve below it and an absolute path outside it is refused.
fn image_argument(
    arguments: &Value,
    config: &Config,
    plugin_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    // 网页端上传/抓 URL 拿到的是 blob：宿主把 {"$blob": …} 解析成
    // {"$blob": …, "path": <temp 里的只读副本>}，这里直接用那个副本。
    // read_root 只约束调用方给的路径，不约束宿主自己落的这份。
    if let Some(object) = arguments.get("image").and_then(Value::as_object) {
        let Some(path) = object.get("path").and_then(Value::as_str) else {
            return Err(
                "image 对象缺少 path（网页端应传 {\"$blob\": \"sha256:…\"}，由宿主解析）"
                    .to_string(),
            );
        };
        let path = PathBuf::from(path);
        if !path.is_file() {
            return Err(format!("blob 文件 {} 不可用", path.display()));
        }
        return Ok(path);
    }
    let raw = arguments
        .get("image")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "缺少参数 image（图片或 PDF 路径）".to_string())?;
    let path = PathBuf::from(raw);
    let Some(root) = &config.read_root else {
        return Ok(path);
    };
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
        .map_err(|error| format!("图片 {} 不可用：{error}", candidate.display()))?;
    if !candidate.starts_with(&root) {
        return Err(format!(
            "图片 {} 不在 read_root {} 内",
            candidate.display(),
            root.display()
        ));
    }
    Ok(candidate)
}

/// Where the packaged models live. The installed layout is
/// `<plugin>/<version>/payload/bin/ocr.exe`, so the payload root is the
/// executable's parent's parent.
fn bundled_model_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(payload) = exe.parent().and_then(Path::parent) {
            let dir = payload.join(MODEL_SUBDIR);
            if dir.is_dir() {
                return Some(dir);
            }
        }
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join(MODEL_SUBDIR);
    dir.is_dir().then_some(dir)
}

fn resolve_model_dir(config: &Config, plugin_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = &config.models_dir {
        return if dir.is_absolute() {
            dir.clone()
        } else {
            plugin_dir.unwrap_or_else(|| Path::new(".")).join(dir)
        };
    }
    bundled_model_dir().unwrap_or_else(|| {
        plugin_dir
            .unwrap_or_else(|| Path::new("."))
            .join("data")
            .join(MODEL_SUBDIR)
    })
}

fn check_config() -> ExitCode {
    let Some(path) = std::env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("ocr: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    match Config::check(Path::new(&path)) {
        Ok(config) => {
            println!("{}", config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ocr: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Point `ort` at the runtime shipped beside the executable. On Windows the
/// loader finds a DLL next to the exe; Linux and macOS do not search the
/// executable's directory, so set the path `ort` reads before the first model
/// session. If the file is absent, leave the default search in place.
fn configure_ort() {
    let Some(exe) = std::env::current_exe().ok() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let name = format!(
        "{}onnxruntime{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let library = dir.join(name);
    if library.is_file() {
        std::env::set_var("ORT_DYLIB_PATH", library);
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }
    configure_ort();

    let context = Context::from_env();
    let config = match Config::load(context.config_path()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("ocr: {error}");
            return ExitCode::FAILURE;
        }
    };
    let plugin_dir = context.plugin_dir().map(PathBuf::from);
    let ocr = Ocr::new(config, plugin_dir);

    // Dual-mode hook entry. The host runs `<exec> ocr` with the caller's
    // arguments on stdin; anything else starts the long-lived service.
    if let Some(capability) = args.first() {
        if capability == CAPABILITY {
            return match svcd_plugin::oneshot(ocr, CAPABILITY) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    let line = format!("ocr.{CAPABILITY}: {error}");
                    println!("{line}");
                    eprintln!("ocr: {line}");
                    ExitCode::FAILURE
                }
            };
        }
    }

    log_info!("starting OCR service");
    serve(context, ocr);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("read the manifest");
        declared.sort();

        let mut implemented: Vec<String> = Ocr::CAPABILITIES
            .iter()
            .map(|name| name.to_string())
            .collect();
        implemented.sort();

        assert_eq!(
            declared, implemented,
            "manifest and code disagree on capabilities"
        );
    }

    #[test]
    fn a_missing_image_is_reported() {
        let error = image_argument(&json!({}), &Config::default(), Some(Path::new(".")))
            .expect_err("image is required");
        assert!(error.contains("image"), "{error}");
    }

    #[test]
    fn a_blob_argument_uses_the_host_path_and_skips_read_root() {
        let dir = std::env::temp_dir().join(format!("ocr-blob-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("9977");
        std::fs::write(&file, b"png-ish").unwrap();
        let config = Config {
            read_root: Some(dir.join("only-this")),
            ..Config::default()
        };
        let arguments = json!({ "image": { "$blob": "sha256:99", "path": file, "size": 7 } });
        let resolved = image_argument(&arguments, &config, None).expect("blob path wins");
        assert_eq!(resolved, file);
        let missing = json!({ "image": { "$blob": "sha256:99" } });
        let error = image_argument(&missing, &config, None).unwrap_err();
        assert!(error.contains("path"), "{error}");
    }

    #[test]
    fn read_root_refuses_an_outside_path() {
        let root = std::env::temp_dir().join(format!("ocr-read-root-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&root);
        let outside = std::env::temp_dir().join(format!(
            "ocr-outside-{}-{}.txt",
            std::process::id(),
            root.file_name().unwrap().to_string_lossy()
        ));
        std::fs::write(&outside, b"x").unwrap();
        let config = Config {
            read_root: Some(root.clone()),
            ..Config::default()
        };
        let error = image_argument(
            &json!({ "image": outside.to_string_lossy() }),
            &config,
            Some(Path::new(".")),
        )
        .expect_err("outside path is refused");
        assert!(error.contains("read_root"), "{error}");
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pdf_is_recognized_by_its_signature() {
        let dir = std::env::temp_dir().join(format!("ocr-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let pdf = dir.join("scan.pdf");
        std::fs::write(&pdf, b"%PDF-1.7\n%...\n").expect("write pdf");
        assert!(is_pdf(&pdf).expect("signature"));
        let fake = dir.join("really-a-png.pdf");
        std::fs::write(&fake, b"\x89PNG\r\n\x1a\n").expect("write png");
        assert!(
            !is_pdf(&fake).expect("signature"),
            "extension is not the signal"
        );
        let tiny = dir.join("tiny.bin");
        std::fs::write(&tiny, b"%PD").expect("write tiny");
        assert!(!is_pdf(&tiny).expect("short file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_spec_is_one_based_and_inclusive() {
        assert_eq!(parse_pages("1-3,5", 6).expect("pages"), vec![0, 1, 2, 4]);
        assert_eq!(parse_pages(" 2 , 4-4 ", 4).expect("pages"), vec![1, 3]);
        assert_eq!(parse_pages("4", 4).expect("pages"), vec![3]);
    }

    #[test]
    fn an_out_of_range_or_reversed_spec_is_refused() {
        assert!(parse_pages("0", 3).is_err(), "pages start at 1");
        assert!(parse_pages("5", 3).is_err(), "past the end");
        assert!(parse_pages("3-1", 3).is_err(), "reversed range");
        assert!(parse_pages("", 3).is_err(), "empty selection");
    }

    #[test]
    fn without_a_spec_every_page_is_selected() {
        assert_eq!(
            page_selection(&json!({}), 3, 10).expect("all"),
            vec![0, 1, 2]
        );
        assert_eq!(
            page_selection(&json!({"pages": [2, 1]}), 3, 10).expect("list"),
            vec![1, 0]
        );
    }

    #[test]
    fn a_document_over_the_page_cap_is_refused_with_a_hint() {
        let error = page_selection(&json!({}), 50, 10).expect_err("too many pages");
        assert!(error.contains("pdf_max_pages"), "{error}");
        assert!(error.contains("pages"), "{error}");
    }
}
