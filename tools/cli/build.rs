//! 把仓库根 `templates/webxui/{common,frontends,backends}` 及各后端 vendor 的
//! SDK 文件编译进 plugin-tools。
//!
//! WebXUI 的已安装插件二进制不能依赖构建机上的仓库路径，因此模板元数据、
//! 工程文件、提示词与 SDK 运行时文件必须在编译期嵌入。新增模板只需增加
//! `templates/webxui/frontends/<id>/` 或 `backends/<id>/`；本脚本会自动收集
//! 并让 Cargo 重新运行。

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

const REQUIRED_COMMON_PROMPTS: &[&str] = &[
    "dev-ticket",
    "dev-ticket-headless",
    "dev-ticket-self-ui",
    "requirement-added",
    "requirement-added-headless",
    "requirement-added-self-ui",
    "requirement-initial",
    "requirement-initial-headless",
    "requirement-initial-self-ui",
    "spec-complete",
    "spec-complete-headless",
    "spec-complete-self-ui",
    "spec-review",
    "spec-review-headless",
    "spec-review-self-ui",
];
const REQUIRED_FRONTEND_PROMPTS: &[&str] = &["guidelines", "prototype"];
const REQUIRED_BACKEND_PROMPTS: &[&str] = &["guidelines", "guidelines-self-ui"];

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.join("..").join("..");
    let templates_root = repo_root.join("templates").join("webxui");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", templates_root.display());
    println!("cargo:rerun-if-changed={}", repo_root.join("sdk").display());

    assert!(
        templates_root.is_dir(),
        "missing {}: plugin-tools must be built from the plugins repository checkout",
        templates_root.display()
    );

    let common_prompts = collect_prompts(&templates_root.join("common").join("prompts"), "common");
    for required in REQUIRED_COMMON_PROMPTS {
        assert!(
            has_prompt(&common_prompts, required),
            "templates/webxui/common/prompts: missing {required}.md"
        );
    }

    let frontends = collect_templates(
        &templates_root.join("frontends"),
        "frontend.json",
        REQUIRED_FRONTEND_PROMPTS,
        false,
        &repo_root,
    );
    let backends = collect_templates(
        &templates_root.join("backends"),
        "backend.json",
        REQUIRED_BACKEND_PROMPTS,
        true,
        &repo_root,
    );

    let catalog = json!({
        "common": { "prompts": common_prompts },
        "frontends": frontends,
        "backends": backends,
    });
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rust_build_sh = templates_root
        .join("backends")
        .join("rust")
        .join("project")
        .join("build.sh");
    println!("cargo:rerun-if-changed={}", rust_build_sh.display());
    let standard_build_sh = fs::read_to_string(&rust_build_sh)
        .unwrap_or_else(|error| panic!("read {}: {error}", rust_build_sh.display()))
        .replace("\r\n", "\n");
    fs::write(
        out_dir.join("webxui_standard_build_sh.txt"),
        standard_build_sh,
    )
    .expect("write embedded WebXUI standard build script");
    let standard_build_scripts = collect_standard_build_scripts(&templates_root);
    fs::write(
        out_dir.join("webxui_standard_build_scripts.json"),
        serde_json::to_string(&standard_build_scripts)
            .expect("serialize standard WebXUI backend build scripts"),
    )
    .expect("write standard WebXUI backend build scripts");
    fs::write(
        out_dir.join("webxui_templates.json"),
        serde_json::to_string(&catalog).expect("serialize embedded WebXUI templates"),
    )
    .expect("write embedded WebXUI templates");
}

fn collect_templates(
    root: &Path,
    meta_file: &str,
    required_prompts: &[&str],
    with_vendor: bool,
    repo_root: &Path,
) -> Vec<Value> {
    assert!(
        root.is_dir(),
        "missing template group {}",
        root.display()
    );
    let mut dirs = child_dirs(root);
    dirs.sort();
    let mut templates = Vec::new();
    let mut ids = BTreeSet::new();
    let mut defaults = 0usize;
    for dir in dirs {
        let dir_name = dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
            .to_string();
        let meta_path = dir.join(meta_file);
        let meta_text = fs::read_to_string(&meta_path)
            .unwrap_or_else(|error| panic!("read {}: {error}", meta_path.display()));
        let meta: Value = serde_json::from_str(&meta_text)
            .unwrap_or_else(|error| panic!("{}: {error}", meta_path.display()));
        let meta = meta
            .as_object()
            .unwrap_or_else(|| panic!("{}: metadata must be an object", meta_path.display()));
        let id = meta.get("id").and_then(Value::as_str).unwrap_or("");
        assert!(!id.is_empty(), "{}: missing id", meta_path.display());
        assert_eq!(id, dir_name, "{}: id must equal the directory name", meta_path.display());
        assert!(ids.insert(id.to_string()), "duplicate WebXUI template id: {id}");
        for field in ["label", "description"] {
            assert!(
                !meta
                    .get(field)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .is_empty(),
                "{}: missing {field}",
                meta_path.display()
            );
        }
        if with_vendor {
            for field in ["language", "runtime"] {
                assert!(
                    !meta
                        .get(field)
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .is_empty(),
                    "{}: missing {field}",
                    meta_path.display()
                );
            }
        } else {
            for field in ["frontend", "editor"] {
                assert!(
                    !meta
                        .get(field)
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .is_empty(),
                    "{}: missing {field}",
                    meta_path.display()
                );
            }
        }
        if meta.get("default").and_then(Value::as_bool) == Some(true) {
            defaults += 1;
        }
        let project_dir = dir.join("project");
        assert!(
            project_dir.is_dir(),
            "{}: missing project/ directory",
            dir.display()
        );
        let project = collect_files(&project_dir, &project_dir);
        assert!(
            !project.is_empty(),
            "{}: project/ must contain files",
            dir.display()
        );
        let prompts = collect_prompts(&dir.join("prompts"), id);
        for required in required_prompts {
            assert!(
                has_prompt(&prompts, required),
                "{}: missing required prompt {required}.md",
                dir.join("prompts").display()
            );
        }
        let vendor = if with_vendor {
            collect_vendor(meta, repo_root, id)
        } else {
            Vec::new()
        };
        templates.push(json!({
            "dir": dir_name,
            "meta": Value::Object(meta.clone()),
            "project": project,
            "prompts": prompts,
            "vendor": vendor,
        }));
    }
    assert!(!templates.is_empty(), "{} has no templates", root.display());
    assert_eq!(
        defaults, 1,
        "{} must contain exactly one template with \"default\": true",
        root.display()
    );
    templates
}

fn collect_vendor(
    meta: &serde_json::Map<String, Value>,
    repo_root: &Path,
    template_id: &str,
) -> Vec<Value> {
    let Some(items) = meta.get("vendor") else {
        return Vec::new();
    };
    let items = items
        .as_array()
        .unwrap_or_else(|| panic!("WebXUI backend {template_id}: vendor must be an array"));
    let mut files = Vec::new();
    for item in items {
        let source = item
            .get("source")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| panic!("WebXUI backend {template_id}: vendor item missing source"));
        let target = item
            .get("target")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| panic!("WebXUI backend {template_id}: vendor item missing target"));
        let path = repo_root.join(source);
        let content = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read vendor {}: {error}", path.display()))
            .replace("\r\n", "\n");
        files.push(json!({"source": source, "target": target, "content": content}));
    }
    files
}

/// 当前标准后端都接受 `WEBXUI_NO_WEB_UI=1`，并在有页面时调用前端 helper。
/// 这些脚本是 plugin-tools 选择 QuickJS 预构建 wrapper 的白名单。
fn collect_standard_build_scripts(templates_root: &Path) -> Vec<String> {
    let backends = templates_root.join("backends");
    let mut dirs = child_dirs(&backends);
    dirs.sort();
    let mut scripts = Vec::new();
    for dir in dirs {
        let path = dir.join("project").join("build.sh");
        if !path.is_file() {
            continue;
        }
        let content = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
            .replace("\r\n", "\n");
        assert!(
            content.contains("WEBXUI_NO_WEB_UI"),
            "{}: standard WebXUI backend build.sh must honor WEBXUI_NO_WEB_UI",
            path.display()
        );
        scripts.push(content);
    }
    assert!(
        !scripts.is_empty(),
        "{}: no standard WebXUI backend build.sh found",
        backends.display()
    );
    scripts
}

fn collect_prompts(dir: &Path, owner: &str) -> Vec<Value> {
    assert!(dir.is_dir(), "{owner}: missing prompts directory {}", dir.display());
    let mut prompt_paths: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("md")
        })
        .collect();
    prompt_paths.sort();
    let mut prompts = Vec::new();
    let mut names = BTreeSet::new();
    for path in prompt_paths {
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("")
            .to_string();
        assert!(
            names.insert(name.clone()),
            "{}: duplicate prompt {name}",
            dir.display()
        );
        let content = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
            .replace("\r\n", "\n");
        assert!(
            !content.trim().is_empty(),
            "{}: prompt {name} is empty",
            path.display()
        );
        prompts.push(json!({"name": name, "content": content}));
    }
    prompts
}

fn has_prompt(prompts: &[Value], name: &str) -> bool {
    prompts
        .iter()
        .any(|prompt| prompt.get("name").and_then(Value::as_str) == Some(name))
}

fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect()
}

fn collect_files(root: &Path, dir: &Path) -> Vec<Value> {
    let mut paths = Vec::new();
    visit_files(dir, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let content = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{} must be UTF-8 text: {error}", path.display()))
                .replace("\r\n", "\n");
            json!({"path": relative, "content": content})
        })
        .collect()
}

fn visit_files(dir: &Path, paths: &mut Vec<PathBuf>) {
    let entries =
        fs::read_dir(dir).unwrap_or_else(|error| panic!("read {}: {error}", dir.display()));
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            visit_files(&path, paths);
        } else if path.is_file() {
            paths.push(path);
        }
    }
}
