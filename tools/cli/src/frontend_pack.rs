//! QuickJS frontend planning around a project's existing `build.json`.
//!
//! Standard WebXUI backend build scripts all skip the frontend helper when
//! `WEBXUI_NO_WEB_UI=1` and build their own backend. When one is recognized we
//! run a temporary wrapper for this build: the standard backend script runs
//! without its frontend step, then the prebuilt QuickJS frontend is copied back.
//! Legacy Rust scripts keep their cargo-only wrapper. Every temporary file is
//! restored when the plan drops.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::frontend_build::build_frontend;
use crate::webxui_build::{
    build_script_kind, project_exposes_web_ui, scaffold_project_self_hosted_ui, BuildScriptKind,
    PREBUILT_BUILD_SH,
    PREBUILT_LEGACY_BUILD_SH,
};
use crate::TempStage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontendMode {
    Auto,
    QuickJs,
    Vite,
}

impl FrontendMode {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "auto" => Ok(Self::Auto),
            "quickjs" => Ok(Self::QuickJs),
            "vite" => Ok(Self::Vite),
            other => Err(format!(
                "frontend 必须是 auto、quickjs 或 vite，收到：{other}"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::QuickJs => "quickjs",
            Self::Vite => "vite",
        }
    }
}

/// Keeps the temporary build script and `build.json` override alive until the
/// build loop has finished; restores both on every exit path.
struct FrontendRecipeGuard {
    build_json_path: PathBuf,
    original_build_json: Vec<u8>,
    script_path: PathBuf,
}

impl Drop for FrontendRecipeGuard {
    fn drop(&mut self) {
        let _ = fs::write(&self.build_json_path, &self.original_build_json);
        let _ = fs::remove_file(&self.script_path);
    }
}

pub struct PreparedFrontend {
    mode: &'static str,
    _frontend: Option<TempStage>,
    _recipe: Option<FrontendRecipeGuard>,
}

impl PreparedFrontend {
    /// The frontend path actually selected for this build.
    pub fn mode(&self) -> &'static str {
        self.mode
    }

    fn plain(mode: &'static str) -> Self {
        Self {
            mode,
            _frontend: None,
            _recipe: None,
        }
    }
}

fn pretty_json(value: &Value) -> Result<Vec<u8>, String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    text.push('\n');
    Ok(text.into_bytes())
}

fn inject_prebuilt_recipe(
    root: &Path,
    prebuilt: Option<&Path>,
    script_kind: BuildScriptKind,
) -> Result<FrontendRecipeGuard, String> {
    if let Some(dir) = prebuilt {
        if !dir.join("index.html").is_file() {
            return Err(format!("预构建前端缺少 index.html：{}", dir.display()));
        }
    }
    let build_json_path = root.join("build.json");
    let original_build_json = fs::read(&build_json_path)
        .map_err(|error| format!("读取 {} 失败：{error}", build_json_path.display()))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let script_name = format!(".webxui-prebuilt-build-{}-{stamp}.sh", std::process::id());
    let script_path = root.join(&script_name);
    let script = match script_kind {
        BuildScriptKind::Legacy => PREBUILT_LEGACY_BUILD_SH,
        BuildScriptKind::Current => PREBUILT_BUILD_SH,
        BuildScriptKind::Custom => {
            return Err("项目 build.sh 不是标准生成脚本，不能启用预构建前端".to_string());
        }
    };
    fs::write(&script_path, script)
        .map_err(|error| format!("写入 {} 失败：{error}", script_path.display()))?;
    let guard = FrontendRecipeGuard {
        build_json_path: build_json_path.clone(),
        original_build_json,
        script_path,
    };
    let mut recipe: Value = serde_json::from_slice(&guard.original_build_json)
        .map_err(|error| format!("{} 不是 JSON：{error}", build_json_path.display()))?;
    let build = recipe
        .get_mut("build")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "build.json: 缺少 build 对象，无法启用预构建前端".to_string())?;
    build.insert(
        "command".to_string(),
        json!(["sh", script_name, "{name}", "{version}", "{platform}"]),
    );
    let env = build
        .entry("env")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| "build.json: build.env 必须是对象".to_string())?;
    let star = env
        .entry("*")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| "build.json: build.env.* 必须是对象".to_string())?;
    star.remove("WEBXUI_PREBUILT_WEB");
    star.remove("WEBXUI_NO_WEB_UI");
    if let Some(dir) = prebuilt {
        star.insert(
            "WEBXUI_PREBUILT_WEB".to_string(),
            Value::String(dir.to_string_lossy().replace('\\', "/")),
        );
    } else {
        star.insert(
            "WEBXUI_NO_WEB_UI".to_string(),
            Value::String("1".to_string()),
        );
    }
    let bytes = pretty_json(&recipe)?;
    fs::write(&build_json_path, bytes)
        .map_err(|error| format!("写入 {} 失败：{error}", build_json_path.display()))?;
    Ok(guard)
}

fn path_is_pnpm_dir(dir: &Path) -> bool {
    ["pnpm", "pnpm.exe", "pnpm.cmd"]
        .iter()
        .any(|name| dir.join(name).is_file())
}

fn pnpm_available(root: &Path) -> bool {
    let process = std::env::var_os("PATH")
        .as_deref()
        .map(std::env::split_paths)
        .map(|mut paths| paths.any(|dir| path_is_pnpm_dir(&dir)))
        .unwrap_or(false);
    process || recipe_pnpm_available(root)
}

fn recipe_pnpm_available(root: &Path) -> bool {
    let Ok(bytes) = fs::read(root.join("build.json")) else {
        return false;
    };
    let Ok(recipe) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    recipe
        .get("build")
        .and_then(|build| build.get("env"))
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|env| env.values())
        .filter_map(Value::as_object)
        .flat_map(|layer| layer.iter())
        .filter(|(key, _)| key.eq_ignore_ascii_case("PATH"))
        .filter_map(|(_, value)| value.as_str())
        .flat_map(|text| std::env::split_paths(OsStr::new(text)))
        .any(|dir| path_is_pnpm_dir(&dir))
}

fn quickjs_plan(
    root: &Path,
    web_ui: bool,
    script_kind: BuildScriptKind,
    allow_pnpm_fallback: bool,
    pnpm_ready: bool,
) -> Result<PreparedFrontend, String> {
    if !web_ui {
        let recipe = inject_prebuilt_recipe(root, None, script_kind)?;
        return Ok(PreparedFrontend {
            mode: "quickjs",
            _frontend: None,
            _recipe: Some(recipe),
        });
    }
    let frontend = TempStage::new()?;
    match build_frontend(root, frontend.path()) {
        Ok(_) => {
            let recipe = inject_prebuilt_recipe(root, Some(frontend.path()), script_kind)?;
            Ok(PreparedFrontend {
                mode: "quickjs",
                _frontend: Some(frontend),
                _recipe: Some(recipe),
            })
        }
        Err(error) if allow_pnpm_fallback && pnpm_ready => {
            eprintln!(
                "plugin-tools: QuickJS frontend build failed, falling back to Vite/Node: {error}"
            );
            Ok(PreparedFrontend::plain("vite"))
        }
        Err(error) if allow_pnpm_fallback => Err(format!(
            "WebXUI 前端生产构建失败，且当前环境没有 pnpm/Vite 回退：{error}"
        )),
        Err(error) => Err(format!("QuickJS 前端生产构建失败：{error}")),
    }
}

/// 自带 UI：不走 Svelte 前端预构建。标准构建脚本先把现有 payload/web 暂存，
/// 用 no-web wrapper 跳过 Svelte 前端，再在构建结束后恢复暂存目录；
/// 自定义 build.sh 自行生成/保留 UI，不注入任何配方。
fn self_hosted_ui_plan(
    root: &Path,
    script_kind: BuildScriptKind,
) -> Result<PreparedFrontend, String> {
    if matches!(script_kind, BuildScriptKind::Custom) {
        return Ok(PreparedFrontend::plain("self-ui"));
    }
    let payload = root.join("package").join("payload").join("web");
    if !payload.join("index.html").is_file() {
        return Err(
            "自带 UI（self_hosted_ui）使用标准构建脚本时，需要先提供 package/payload/web/index.html；如需在构建期生成 UI，请使用自定义 build.sh".to_string(),
        );
    }
    let stage = TempStage::new()?;
    crate::copy_tree(&payload, stage.path())?;
    let recipe = inject_prebuilt_recipe(root, Some(stage.path()), script_kind)?;
    Ok(PreparedFrontend {
        mode: "self-ui",
        _frontend: Some(stage),
        _recipe: Some(recipe),
    })
}

/// Prepare frontend handling once for all build units of a project.
///
/// The returned guard must stay alive until every recipe command has finished.
pub fn prepare_frontend(root: &Path, mode: FrontendMode) -> Result<PreparedFrontend, String> {
    let script_kind = build_script_kind(root);
    if scaffold_project_self_hosted_ui(root) {
        return self_hosted_ui_plan(root, script_kind);
    }
    let standard = !matches!(script_kind, BuildScriptKind::Custom);
    let web_ui = project_exposes_web_ui(root);
    match mode {
        FrontendMode::Vite => Ok(PreparedFrontend::plain("vite")),
        FrontendMode::QuickJs if !standard => {
            Err("项目 build.sh 不是标准生成脚本，不能使用无 Node 的 QuickJS 预构建".to_string())
        }
        FrontendMode::QuickJs => quickjs_plan(root, web_ui, script_kind, false, false),
        FrontendMode::Auto => {
            if !standard {
                return Ok(PreparedFrontend::plain("vite"));
            }
            quickjs_plan(root, web_ui, script_kind, true, pnpm_available(root))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webxui_build::{STANDARD_BUILD_SH, STANDARD_BUILD_SH_LEGACY};

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "plugin-tools-frontend-pack-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn standard_project(root: &Path, headless: bool, with_page: bool) {
        fs::write(root.join("build.sh"), STANDARD_BUILD_SH).unwrap();
        fs::write(root.join("build.json"), r#"{"build":{"command":["sh","build.sh","{name}","{version}","{platform}"],"artifact":"out/{name}"}}"#).unwrap();
        fs::create_dir_all(root.join("webxui/pages")).unwrap();
        fs::create_dir_all(root.join("webxui/lib")).unwrap();
        fs::create_dir_all(root.join("webxui/public/assets")).unwrap();
        if with_page {
            fs::write(
                root.join("webxui/main.ts"),
                "import { mount } from \"svelte\";\nimport App from \"./lib/App.svelte\";\nimport \"./app.css\";\nmount(App, { target: document.getElementById(\"app\")! });\n",
            )
            .unwrap();
            fs::write(
                root.join("webxui/lib/App.svelte"),
                "<script lang=\"ts\">\n  import { pages } from \"./pages\";\n  const Page = $derived(pages[location.hash.slice(2) || \"home\"]);\n</script>\n<Page />\n",
            )
            .unwrap();
            fs::write(
                root.join("webxui/lib/pages.ts"),
                "import type { Component } from \"svelte\";\nconst modules = import.meta.glob(\"../pages/*.svelte\", { eager: true }) as Record<string, { default: Component }>;\nexport const pages: Record<string, Component> = Object.fromEntries(Object.entries(modules).map(([path, module]) => [path.replace(/^.*\\/pages\\//, \"\").replace(/\\.svelte$/, \"\"), module.default]));\n",
            )
            .unwrap();
            fs::write(
                root.join("webxui/pages/home.svelte"),
                "<main data-wx-id=\"root\"><h1>home</h1></main>\n",
            )
            .unwrap();
            fs::write(root.join("webxui/app.css"), "body { margin: 0; }\n").unwrap();
            fs::write(
                root.join("webxui/index.html"),
                "<!doctype html><html><head><title>Test</title></head><body><div id=\"app\"></div><script type=\"module\" src=\"/main.ts\"></script></body></html>\n",
            )
            .unwrap();
        }
        fs::create_dir_all(root.join(".workbench")).unwrap();
        fs::write(
            root.join(".workbench/project.json"),
            json!({"headless": headless, "kind": "complex"}).to_string(),
        )
        .unwrap();
    }

    fn backend_build_script(backend: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("templates")
            .join("webxui")
            .join("backends")
            .join(backend)
            .join("project")
            .join("build.sh");
        fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
    }

    #[test]
    fn parses_frontend_modes() {
        assert_eq!(FrontendMode::parse("auto").unwrap(), FrontendMode::Auto);
        assert_eq!(
            FrontendMode::parse("quickjs").unwrap(),
            FrontendMode::QuickJs
        );
        assert_eq!(FrontendMode::parse("vite").unwrap(), FrontendMode::Vite);
        assert!(FrontendMode::parse("node").is_err());
    }

    #[test]
    fn quickjs_plan_injects_then_restores_build_recipe() {
        let root = temp_root("quickjs");
        standard_project(&root, false, true);
        let before = fs::read(root.join("build.json")).unwrap();
        let prepared = prepare_frontend(&root, FrontendMode::QuickJs).expect("quickjs plan");
        assert_eq!(prepared.mode(), "quickjs");
        let recipe: Value =
            serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
        let command = recipe["build"]["command"].as_array().unwrap();
        assert_eq!(command[0], json!("sh"));
        assert!(command[1]
            .as_str()
            .unwrap()
            .starts_with(".webxui-prebuilt-build-"));
        let prebuilt = recipe["build"]["env"]["*"]["WEBXUI_PREBUILT_WEB"]
            .as_str()
            .expect("prebuilt env");
        assert!(Path::new(prebuilt).join("index.html").is_file());
        assert!(Path::new(prebuilt).join("assets/app.js").is_file());
        drop(prepared);
        assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
        let leftovers: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(".webxui-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn headless_standard_project_uses_no_web_recipe_without_quickjs() {
        let root = temp_root("headless");
        standard_project(&root, true, false);
        let prepared = prepare_frontend(&root, FrontendMode::Auto).expect("headless plan");
        assert_eq!(prepared.mode(), "quickjs");
        let recipe: Value =
            serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
        assert_eq!(recipe["build"]["env"]["*"]["WEBXUI_NO_WEB_UI"], json!("1"));
        assert!(recipe["build"]["env"]["*"]
            .get("WEBXUI_PREBUILT_WEB")
            .is_none());
        drop(prepared);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn self_hosted_ui_standard_project_preserves_payload_with_prebuilt_wrapper() {
        let root = temp_root("self-ui-standard");
        standard_project(&root, false, false);
        fs::create_dir_all(root.join(".workbench")).unwrap();
        fs::write(
            root.join(".workbench/project.json"),
            r#"{"headless":false,"self_hosted_ui":true}"#,
        )
        .unwrap();
        fs::create_dir_all(root.join("package/payload/web/assets")).unwrap();
        fs::write(root.join("package/payload/web/index.html"), "<title>WebASM</title>").unwrap();
        fs::write(root.join("package/payload/web/assets/self-ui.js"), "export {}").unwrap();
        let before = fs::read(root.join("build.json")).unwrap();
        {
            let prepared = prepare_frontend(&root, FrontendMode::Auto).expect("self-ui plan");
            assert_eq!(prepared.mode(), "self-ui");
            let recipe: Value =
                serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
            let env = &recipe["build"]["env"]["*"];
            assert!(env["WEBXUI_PREBUILT_WEB"].is_string(), "{recipe}");
            assert!(env.get("WEBXUI_NO_WEB_UI").is_none(), "{recipe}");
            assert!(
                recipe["build"]["command"][1]
                    .as_str()
                    .is_some_and(|script| script.starts_with(".webxui-prebuilt-build-")),
                "{recipe}"
            );
        }
        assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn self_hosted_ui_custom_build_runs_without_frontend_recipe() {
        let root = temp_root("self-ui-custom");
        standard_project(&root, false, false);
        fs::write(root.join("build.sh"), "#!/bin/sh\nmkdir -p out\n: > out/self-ui\n").unwrap();
        fs::create_dir_all(root.join(".workbench")).unwrap();
        fs::write(
            root.join(".workbench/project.json"),
            r#"{"headless":false,"self_hosted_ui":true}"#,
        )
        .unwrap();
        let before = fs::read(root.join("build.json")).unwrap();
        let prepared = prepare_frontend(&root, FrontendMode::Auto).expect("custom self-ui plan");
        assert_eq!(prepared.mode(), "self-ui");
        assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
        drop(prepared);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn self_hosted_ui_standard_project_requires_existing_web_entry() {
        let root = temp_root("self-ui-missing");
        standard_project(&root, false, false);
        fs::create_dir_all(root.join(".workbench")).unwrap();
        fs::write(
            root.join(".workbench/project.json"),
            r#"{"headless":false,"self_hosted_ui":true}"#,
        )
        .unwrap();
        let error = prepare_frontend(&root, FrontendMode::Auto)
            .err()
            .expect("missing self-hosted UI must fail");
        assert!(error.contains("package/payload/web/index.html"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_standard_scripts_are_recognized() {
        assert!(
            crate::webxui_build::normalized_build_script(STANDARD_BUILD_SH_LEGACY)
                .starts_with("#!/bin/sh")
        );
        let root = temp_root("legacy");
        standard_project(&root, false, true);
        fs::write(root.join("build.sh"), STANDARD_BUILD_SH_LEGACY).unwrap();
        let prepared = prepare_frontend(&root, FrontendMode::Auto).expect("legacy quickjs plan");
        assert_eq!(prepared.mode(), "quickjs");
        let recipe: Value =
            serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
        let command = recipe["build"]["command"][1].as_str().unwrap();
        let script = fs::read_to_string(root.join(command)).unwrap();
        assert!(script.contains("cargo build --release"), "{script}");
        assert!(!script.contains("sh \"$HERE/build.sh\""), "{script}");
        drop(prepared);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn quickjs_supports_all_current_standard_backends() {
        for backend in ["rust", "c", "powershell"] {
            let root = temp_root(&format!("quickjs-{backend}"));
            standard_project(&root, false, true);
            if backend != "rust" {
                fs::write(root.join("build.sh"), backend_build_script(backend)).unwrap();
            }
            assert_eq!(
                crate::webxui_build::build_script_kind(&root),
                BuildScriptKind::Current
            );
            let prepared = prepare_frontend(&root, FrontendMode::QuickJs).expect("quickjs plan");
            assert_eq!(prepared.mode(), "quickjs");
            let recipe: Value =
                serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
            let command = recipe["build"]["command"][1].as_str().unwrap();
            assert!(command.starts_with(".webxui-prebuilt-build-"), "{backend}: {command}");
            let script = fs::read_to_string(root.join(command)).unwrap();
            assert!(
                script.contains("WEBXUI_NO_WEB_UI=1 sh \"$HERE/build.sh\""),
                "{backend}: wrapper must run the backend build script: {script}"
            );
            let prebuilt = recipe["build"]["env"]["*"]["WEBXUI_PREBUILT_WEB"]
                .as_str()
                .expect("prebuilt env");
            assert!(Path::new(prebuilt).join("index.html").is_file());
            drop(prepared);
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn headless_c_and_powershell_standard_scripts_use_no_web_recipe() {
        for backend in ["c", "powershell"] {
            let root = temp_root(&format!("quickjs-headless-{backend}"));
            standard_project(&root, true, false);
            fs::write(root.join("build.sh"), backend_build_script(backend)).unwrap();
            let prepared = prepare_frontend(&root, FrontendMode::Auto).expect("headless plan");
            assert_eq!(prepared.mode(), "quickjs");
            let recipe: Value =
                serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
            assert_eq!(recipe["build"]["env"]["*"]["WEBXUI_NO_WEB_UI"], json!("1"));
            assert!(recipe["build"]["env"]["*"]
                .get("WEBXUI_PREBUILT_WEB")
                .is_none());
            drop(prepared);
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn node_dependency_pages_can_still_use_vite_for_c_and_powershell() {
        for backend in ["c", "powershell"] {
            let root = unsupported_frontend_project(&format!("{backend}-node-deps"));
            fs::write(root.join("build.sh"), backend_build_script(backend)).unwrap();
            let before = fs::read(root.join("build.json")).unwrap();
            let prepared = quickjs_plan(&root, true, BuildScriptKind::Current, true, true)
                .expect("auto vite fallback");
            assert_eq!(prepared.mode(), "vite");
            assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
            drop(prepared);
            let prepared =
                prepare_frontend(&root, FrontendMode::Vite).expect("explicit vite mode");
            assert_eq!(prepared.mode(), "vite");
            assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
            drop(prepared);
            let error = quickjs_plan(&root, true, BuildScriptKind::Current, false, true)
                .err()
                .expect("quickjs mode must not fall back");
            assert!(error.contains("QuickJS 前端生产构建失败"), "{error}");
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn nonstandard_script_stays_on_vite_or_errors() {
        let root = temp_root("custom");
        standard_project(&root, false, true);
        fs::write(root.join("build.sh"), "#!/bin/sh\necho custom\n").unwrap();
        let prepared = prepare_frontend(&root, FrontendMode::Auto).expect("custom auto");
        assert_eq!(prepared.mode(), "vite");
        drop(prepared);
        let error = prepare_frontend(&root, FrontendMode::QuickJs)
            .err()
            .expect("custom quickjs must fail");
        assert!(error.contains("不是标准生成脚本"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }

    fn unsupported_frontend_project(tag: &str) -> PathBuf {
        let root = temp_root(tag);
        standard_project(&root, false, true);
        fs::write(
            root.join("webxui/main.ts"),
            "import x from \"some-package\";\nconsole.log(x);\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn quickjs_failure_falls_back_to_vite_only_when_pnpm_is_allowed() {
        let root = unsupported_frontend_project("fallback");
        let before = fs::read(root.join("build.json")).unwrap();
        let prepared = quickjs_plan(&root, true, BuildScriptKind::Current, true, true)
            .expect("auto fallback");
        assert_eq!(prepared.mode(), "vite");
        assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
        drop(prepared);
        let error = quickjs_plan(&root, true, BuildScriptKind::Current, false, true)
            .err()
            .expect("quickjs mode must not fall back");
        assert!(error.contains("QuickJS 前端生产构建失败"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn quickjs_failure_without_pnpm_is_an_error() {
        let root = unsupported_frontend_project("no-pnpm");
        let before = fs::read(root.join("build.json")).unwrap();
        let error = quickjs_plan(&root, true, BuildScriptKind::Current, true, false)
            .err()
            .expect("no pnpm fallback must fail");
        assert!(error.contains("没有 pnpm/Vite 回退"), "{error}");
        assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recipe_pnpm_available_reads_recipe_env_path() {
        let root = temp_root("pnpm-path");
        let bin = root.join("tools-bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("pnpm.cmd"), "@echo off\r\n").unwrap();
        fs::write(bin.join("pnpm"), "#!/bin/sh\n").unwrap();
        let recipe = json!({
            "build": {
                "command": ["sh", "build.sh", "{name}", "{version}", "{platform}"],
                "artifact": "out/{name}",
                "env": {"*": {"PATH": bin.to_string_lossy()}}
            }
        });
        fs::write(root.join("build.json"), recipe.to_string()).unwrap();
        assert!(recipe_pnpm_available(&root));
        fs::remove_file(bin.join("pnpm")).unwrap();
        fs::remove_file(bin.join("pnpm.cmd")).unwrap();
        assert!(!recipe_pnpm_available(&root));
        let _ = fs::remove_dir_all(&root);
    }
}
