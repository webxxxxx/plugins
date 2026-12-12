// ocr - local OCR for svcd, powered by oar-ocr and the Indra model set.
//
// The service keeps one IndraOcr instance alive between calls; the tool mode
// (`ocr <capability>`) loads it for one call and exits. Both paths share the
// same capability body.

mod config;

use config::Config;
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
        let image = match image_argument(arguments, &self.config, self.plugin_dir.as_deref()) {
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

        let image = match oar_ocr::utils::load_image(&image) {
            Ok(image) => image,
            Err(error) => {
                return ToolOutcome::error(format!("读取图片 {} 失败：{error}", image.display()))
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

        let text = page
            .lines
            .iter()
            .map(|line| line.text.trim())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        match format {
            "text" => ToolOutcome::text(text),
            "markdown" => {
                if page.markdown.trim().is_empty() {
                    ToolOutcome::text(text)
                } else {
                    ToolOutcome::text(page.markdown)
                }
            }
            _ => ToolOutcome::text(
                json!({
                    "text": text,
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
            "Indra OCR; models={}; loaded={}; workers={}",
            self.model_dir.display(),
            self.engine.is_some(),
            self.config.workers
        ))
    }
}

/// `image`: a path. With `read_root`, relative paths resolve below it and an
/// absolute path outside it is refused.
fn image_argument(
    arguments: &Value,
    config: &Config,
    plugin_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let raw = arguments
        .get("image")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "缺少参数 image（图片路径）".to_string())?;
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
}
