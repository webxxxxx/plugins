//! Node-free 前端生产构建：在 plugin-tools 里用 QuickJS 运行 WebXUI 生产编译器。
//!
//! 编译器与 Svelte 客户端 runtime 是 WebXUI 仓库生成的 IIFE 资产
//! （`tools/cli/assets/production-compiler.js` / `production-runtime.js`）。构建时只读取
//! 项目文本源码，把输出写进调用方给出的临时目录；public/ 里的静态文件由 Rust 复制。
//! 不运行 Node/pnpm/Vite，也不把项目运行时代码放进 QuickJS 执行。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use rquickjs::{Context, Ctx, Error as JsError, Runtime};
use serde_json::{json, Map, Value};

const COMPILER_JS: &str = include_str!("../assets/production-compiler.js");
const RUNTIME_JS: &str = include_str!("../assets/production-runtime.js");
const EXTENSIONS: &[&str] = &["svelte", "ts", "mts", "js", "mjs", "css", "json", "html"];
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    ".vite",
    ".git",
    "tests",
    "target",
    "out",
    ".workbench",
    ".scratch",
    "versions",
    "public",
];
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;
const MAX_FILES: usize = 4096;
const BUILD_TIMEOUT_SECS: u64 = 120;
const QUICKJS_MEMORY_LIMIT: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct FrontendBuildError {
    pub code: String,
    pub message: String,
    pub file: Option<String>,
}

impl FrontendBuildError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            file: None,
        }
    }

    pub fn is_unsupported(&self) -> bool {
        self.code == "UNSUPPORTED"
    }
}

impl std::fmt::Display for FrontendBuildError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(file) = &self.file {
            write!(formatter, "{}: {} ({})", self.code, self.message, file)
        } else {
            write!(formatter, "{}: {}", self.code, self.message)
        }
    }
}

pub struct FrontendBuild {
    pub dir: PathBuf,
    pub modules: Vec<String>,
}

fn allowed(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
        return false;
    };
    if name.ends_with(".d.ts") {
        return false;
    }
    path.extension()
        .and_then(|value| value.to_str())
        .map(|extension| EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
}

fn collect_sources(root: &Path) -> Result<BTreeMap<String, String>, FrontendBuildError> {
    fn walk(
        dir: &Path,
        root: &Path,
        out: &mut BTreeMap<String, String>,
        total: &mut usize,
        depth: usize,
    ) -> Result<(), FrontendBuildError> {
        if depth > 24 {
            return Err(FrontendBuildError::new(
                "INPUT_ERROR",
                format!("源码目录层级过深：{}", dir.display()),
            ));
        }
        let mut entries: Vec<_> = fs::read_dir(dir)
            .map_err(|error| {
                FrontendBuildError::new("INPUT_ERROR", format!("读取源码目录 {} 失败：{error}", dir.display()))
            })?
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let file_type = match entry.file_type() {
                Ok(value) => value,
                Err(_) => continue,
            };
            let path = entry.path();
            if file_type.is_dir() {
                let name = entry.file_name();
                if SKIP_DIRS.contains(&name.to_string_lossy().as_ref()) {
                    continue;
                }
                walk(&path, root, out, total, depth + 1)?;
                continue;
            }
            if !file_type.is_file() || !allowed(&path) {
                continue;
            }
            if out.len() >= MAX_FILES {
                return Err(FrontendBuildError::new(
                    "INPUT_ERROR",
                    format!("webxui 源码文件超过 {MAX_FILES} 个"),
                ));
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            if size > MAX_FILE_BYTES {
                continue;
            }
            let bytes = match fs::read(&path) {
                Ok(value) => value,
                Err(_) => continue,
            };
            let next_total = total.saturating_add(bytes.len());
            if next_total > MAX_TOTAL_BYTES {
                return Err(FrontendBuildError::new(
                    "INPUT_ERROR",
                    format!("webxui 源码总大小超过 {} MiB", MAX_TOTAL_BYTES / 1024 / 1024),
                ));
            }
            let Ok(source) = String::from_utf8(bytes) else {
                continue;
            };
            *total = next_total;
            out.insert(relative(root, &path), source);
        }
        Ok(())
    }
    if !root.is_dir() {
        return Err(FrontendBuildError::new(
            "INPUT_ERROR",
            format!("缺少 webxui 源码目录：{}", root.display()),
        ));
    }
    let mut out = BTreeMap::new();
    let mut total = 0usize;
    walk(root, root, &mut out, &mut total, 0)?;
    Ok(out)
}

fn describe(ctx: &Ctx<'_>, error: JsError) -> String {
    match error {
        JsError::Exception => {
            let value = ctx.catch();
            value
                .as_object()
                .and_then(|object| object.get::<_, String>("message").ok())
                .or_else(|| value.as_string().and_then(|text| text.to_string().ok()))
                .unwrap_or_else(|| "exception".to_string())
        }
        other => other.to_string(),
    }
}

fn compile_in_quickjs(input: &str) -> Result<String, String> {
    let input = input.to_string();
    std::thread::Builder::new()
        .name("webxui-frontend-build".to_string())
        .stack_size(32 * 1024 * 1024)
        .spawn(move || -> Result<String, String> {
            let runtime = Runtime::new().map_err(|error| format!("create QuickJS runtime: {error}"))?;
            runtime.set_max_stack_size(8 * 1024 * 1024);
            runtime.set_memory_limit(QUICKJS_MEMORY_LIMIT);
            let started = Instant::now();
            runtime.set_interrupt_handler(Some(Box::new(move || {
                started.elapsed() >= Duration::from_secs(BUILD_TIMEOUT_SECS)
            })));
            let context = Context::full(&runtime).map_err(|error| format!("create QuickJS context: {error}"))?;
            context.with(|ctx| {
                ctx.eval::<(), _>(COMPILER_JS)
                    .map_err(|error| format!("加载前端编译器失败：{}", describe(&ctx, error)))?;
                ctx.globals()
                    .set("__wx_frontend_input", input)
                    .map_err(|error| format!("写入前端构建输入失败：{}", describe(&ctx, error)))?;
                ctx.eval::<String, _>("WebxuiFrontendBuild.build(globalThis.__wx_frontend_input)")
                    .map_err(|error| format!("执行前端生产编译失败：{}", describe(&ctx, error)))
            })
        })
        .map_err(|error| format!("启动前端编译线程失败：{error}"))?
        .join()
        .map_err(|_| "前端编译线程异常退出".to_string())?
}

fn copy_public(source: &Path, target: &Path) -> Result<(), String> {
    if !source.is_dir() {
        return Ok(());
    }
    let mut stack = vec![(source.to_path_buf(), target.to_path_buf())];
    while let Some((src, dst)) = stack.pop() {
        fs::create_dir_all(&dst).map_err(|error| format!("创建 {} 失败：{error}", dst.display()))?;
        for entry in fs::read_dir(&src).map_err(|error| format!("读取 {} 失败：{error}", src.display()))? {
            let entry = entry.map_err(|error| error.to_string())?;
            let file_type = match entry.file_type() {
                Ok(value) => value,
                Err(_) => continue,
            };
            if file_type.is_dir() {
                stack.push((entry.path(), dst.join(entry.file_name())));
            } else if file_type.is_file() {
                fs::copy(entry.path(), dst.join(entry.file_name()))
                    .map_err(|error| format!("复制资源 {} 失败：{error}", entry.path().display()))?;
            }
        }
    }
    Ok(())
}

fn safe_output_path(name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return Err(format!("前端构建返回了非法输出路径：{name}"));
    }
    Ok(path.to_path_buf())
}

pub fn build_frontend(project_root: &Path, out_dir: &Path) -> Result<FrontendBuild, FrontendBuildError> {
    let sources = collect_sources(&project_root.join("webxui"))?;
    let mut files = Map::new();
    for (path, source) in sources {
        files.insert(path, Value::String(source));
    }
    let input = json!({ "files": files, "entry": "main.ts" });
    let raw = compile_in_quickjs(&input.to_string())
        .map_err(|message| FrontendBuildError::new("QUICKJS_ERROR", message))?;
    let result: Value = serde_json::from_str(&raw)
        .map_err(|error| FrontendBuildError::new("QUICKJS_ERROR", format!("前端编译器返回非法 JSON：{error}")))?;
    if result.get("ok").and_then(Value::as_bool) != Some(true) {
        let code = result
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("COMPILE_ERROR")
            .to_string();
        let message = result
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("前端生产构建失败")
            .to_string();
        let file = result.get("file").and_then(Value::as_str).map(str::to_string);
        return Err(FrontendBuildError { code, message, file });
    }
    let outputs = result
        .get("files")
        .and_then(Value::as_object)
        .ok_or_else(|| FrontendBuildError::new("QUICKJS_ERROR", "前端编译器没有返回 files"))?;
    if !outputs.contains_key("index.html") || !outputs.contains_key("assets/app.js") {
        return Err(FrontendBuildError::new(
            "QUICKJS_ERROR",
            "前端编译器输出缺少 index.html 或 assets/app.js",
        ));
    }
    fs::create_dir_all(out_dir)
        .map_err(|error| FrontendBuildError::new("IO_ERROR", format!("创建 {} 失败：{error}", out_dir.display())))?;
    copy_public(&project_root.join("webxui").join("public"), out_dir)
        .map_err(|message| FrontendBuildError::new("IO_ERROR", message))?;
    for (name, value) in outputs {
        let Some(content) = value.as_str() else {
            return Err(FrontendBuildError::new("QUICKJS_ERROR", format!("输出 {name} 不是字符串")));
        };
        let relative = safe_output_path(name).map_err(|message| FrontendBuildError::new("QUICKJS_ERROR", message))?;
        let target = out_dir.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                FrontendBuildError::new("IO_ERROR", format!("创建 {} 失败：{error}", parent.display()))
            })?;
        }
        fs::write(&target, content).map_err(|error| {
            FrontendBuildError::new("IO_ERROR", format!("写入 {} 失败：{error}", target.display()))
        })?;
    }
    let runtime_path = out_dir.join("assets").join("svelte-runtime.js");
    if let Some(parent) = runtime_path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            FrontendBuildError::new("IO_ERROR", format!("创建 {} 失败：{error}", parent.display()))
        })?;
    }
    fs::write(&runtime_path, RUNTIME_JS).map_err(|error| {
        FrontendBuildError::new("IO_ERROR", format!("写入 {} 失败：{error}", runtime_path.display()))
    })?;
    let modules = result
        .get("modules")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(FrontendBuild { dir: out_dir.to_path_buf(), modules })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!(
                "frontend-build-{tag}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or(0)
            ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn quickjs_builds_a_small_standard_app() {
        let root = temp_root("app");
        let web = root.join("webxui");
        fs::create_dir_all(web.join("lib")).unwrap();
        fs::create_dir_all(web.join("pages")).unwrap();
        fs::create_dir_all(web.join("public/assets")).unwrap();
        fs::write(
            web.join("main.ts"),
            "import { mount } from \"svelte\";\nimport App from \"./lib/App.svelte\";\nimport \"./app.css\";\nmount(App, { target: document.getElementById(\"app\")! });\n",
        )
        .unwrap();
        fs::write(
            web.join("lib/App.svelte"),
            "<script lang=\"ts\">\n  import { pages } from \"./pages\";\n  const Page = $derived(pages[location.hash.slice(2) || \"home\"]);\n</script>\n<Page />\n",
        )
        .unwrap();
        fs::write(
            web.join("lib/pages.ts"),
            "import type { Component } from \"svelte\";\nconst modules = import.meta.glob(\"../pages/*.svelte\", { eager: true }) as Record<string, { default: Component }>;\nexport const pages: Record<string, Component> = Object.fromEntries(Object.entries(modules).map(([path, module]) => [path.replace(/^.*\\/pages\\//, \"\").replace(/\\.svelte$/, \"\"), module.default]));\n",
        )
        .unwrap();
        fs::write(
            web.join("pages/home.svelte"),
            "<script>let name = $state(\"WebXUI\");</script>\n<main data-wx-id=\"root\"><h1 class=\"title\">{name}</h1></main>\n<style>.title { color: #123456; }</style>\n",
        )
        .unwrap();
        fs::write(web.join("app.css"), "body { margin: 0; }\n").unwrap();
        fs::write(
            web.join("index.html"),
            "<!doctype html>\n<html><head><title>Test</title></head><body><div id=\"app\"></div><script type=\"module\" src=\"/main.ts\"></script></body></html>\n",
        )
        .unwrap();
        fs::write(web.join("public/assets/logo.txt"), "asset").unwrap();
        let out = root.join("out");
        let built = build_frontend(&root, &out).expect("quickjs frontend build");
        assert!(built.modules.iter().any(|module| module == "main.ts"));
        assert!(built.modules.iter().any(|module| module == "pages/home.svelte"));
        assert!(out.join("index.html").is_file());
        assert!(out.join("assets/app.js").is_file());
        assert!(out.join("assets/app.css").is_file());
        assert!(out.join("assets/svelte-runtime.js").is_file());
        assert!(out.join("assets/logo.txt").is_file());
        let html = fs::read_to_string(out.join("index.html")).unwrap();
        assert!(html.contains("./assets/app.js"));
        assert!(html.contains("./assets/svelte-runtime.js"));
        assert!(!html.contains("/main.ts"));
        let js = fs::read_to_string(out.join("assets/app.js")).unwrap();
        assert!(js.contains("__WEBXUI_PRODUCTION_RUNTIME__"));
        assert!(js.contains("pages/home.svelte"));
        assert!(!js.contains("import.meta.glob"));
        let css = fs::read_to_string(out.join("assets/app.css")).unwrap();
        assert!(css.contains("#123456"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unsupported_package_import_reports_code() {
        let root = temp_root("unsupported");
        let web = root.join("webxui");
        fs::create_dir_all(web.join("lib")).unwrap();
        fs::write(web.join("main.ts"), "import x from \"some-package\";\nconsole.log(x);\n").unwrap();
        fs::write(
            web.join("index.html"),
            "<!doctype html><html><head></head><body><div id=\"app\"></div><script type=\"module\" src=\"/main.ts\"></script></body></html>",
        )
        .unwrap();
        let error = match build_frontend(&root, &root.join("out")) {
            Ok(_) => panic!("unsupported import must fail"),
            Err(error) => error,
        };
        assert_eq!(error.code, "UNSUPPORTED");
        assert!(error.message.contains("包 import"), "{}", error.message);
        let _ = fs::remove_dir_all(&root);
    }
}
