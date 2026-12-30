//! 浏览器实时预览所需的只读项目源码。
//!
//! WebXUI ADR-0025 让编辑器在浏览器内编译 Svelte；这里只负责把
//! `<workspace>/webxui` 下的文本源码一次性交给编辑器，不执行 Node、不编译、不写文件。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::components::Paths;

const EXTENSIONS: &[&str] = &["svelte", "ts", "mts", "js", "mjs", "css", "json"];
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
];
/// 2 MiB 的单文件上限；项目页面/组件远小于此，遇到异常大文件直接跳过。
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;
const MAX_FILES: usize = 4096;
const DEFAULT_CHUNK_BYTES: usize = 250_000;
const MIN_CHUNK_BYTES: usize = 16_000;
const MAX_CHUNK_BYTES: usize = 1_000_000;

struct Collected {
    files: Vec<(String, String)>,
    skipped: Vec<String>,
    bytes: usize,
}

fn project_id(arguments: &Value) -> Result<String, String> {
    arguments
        .as_object()
        .ok_or_else(|| "svelte_preview_sources 需要 arguments 对象".to_string())?
        .get("project_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "svelte_preview_sources 需要 project_id".to_string())
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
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
        .map(|ext| EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn walk(
    dir: &Path,
    root: &Path,
    out: &mut Collected,
    depth: usize,
) -> Result<(), String> {
    if depth > 24 {
        return Err(format!("源码目录层级过深：{}", dir.display()));
    }
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|error| format!("读取源码目录 {} 失败：{error}", dir.display()))?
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
            let name = name.to_string_lossy();
            if SKIP_DIRS.contains(&name.as_ref()) {
                continue;
            }
            walk(&path, root, out, depth + 1)?;
            continue;
        }
        if !file_type.is_file() {
            // 不跟随符号链接，避免把项目外文件带进预览源码。
            continue;
        }
        if !allowed(&path) {
            continue;
        }
        if out.files.len() >= MAX_FILES {
            return Err(format!(
                "webxui 源码文件超过 {MAX_FILES} 个，无法一次性加载浏览器预览源码"
            ));
        }
        let rel = relative(root, &path);
        let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        if size > MAX_FILE_BYTES {
            out.skipped.push(rel);
            continue;
        }
        let bytes = match fs::read(&path) {
            Ok(value) => value,
            Err(_) => {
                out.skipped.push(rel);
                continue;
            }
        };
        let total = out.bytes.saturating_add(bytes.len());
        if total > MAX_TOTAL_BYTES {
            return Err(format!(
                "webxui 源码总大小超过 {} MiB，无法一次性加载浏览器预览源码",
                MAX_TOTAL_BYTES / 1024 / 1024
            ));
        }
        let source = match String::from_utf8(bytes) {
            Ok(value) => value,
            Err(_) => {
                out.skipped.push(rel);
                continue;
            }
        };
        out.bytes = total;
        out.files.push((rel, source));
    }
    Ok(())
}

pub(crate) fn collect(project_id: &str, workspace: &Path, root: &Path) -> Result<Value, String> {
    if !root.is_dir() {
        return Err(format!(
            "项目 {project_id} 缺少 webxui 源码目录：{}",
            root.display()
        ));
    }
    let mut collected = Collected {
        files: Vec::new(),
        skipped: Vec::new(),
        bytes: 0,
    };
    walk(root, root, &mut collected, 0)?;
    let mut files = Map::new();
    for (path, source) in collected.files {
        files.insert(path, Value::String(source));
    }
    Ok(json!({
        "project_id": project_id,
        "workspace": workspace.to_string_lossy(),
        "root": root.to_string_lossy(),
        "built": root.join("dist").join("index.html").is_file(),
        "files": files,
        "skipped": collected.skipped,
        "bytes": collected.bytes,
    }))
}

fn chunk_limit(arguments: &Value) -> Result<usize, String> {
    let Some(value) = arguments.get("limit_bytes") else {
        return Ok(DEFAULT_CHUNK_BYTES);
    };
    let Some(value) = value.as_u64() else {
        return Err("svelte_preview_sources 的 limit_bytes 必须是正整数".to_string());
    };
    Ok(value.clamp(MIN_CHUNK_BYTES as u64, MAX_CHUNK_BYTES as u64) as usize)
}

/// 把完整源码快照切成小页；宿主控制通道不适合一次传输约 1 MiB 的结果。
fn paginate(full: Value, after: Option<&str>, limit_bytes: usize) -> Value {
    let mut entries: Vec<(String, String)> = full["files"]
        .as_object()
        .map(|files| {
            files
                .iter()
                .filter_map(|(path, value)| {
                    value.as_str().map(|source| (path.clone(), source.to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    if let Some(cursor) = after {
        entries.retain(|(path, _)| path.as_str() > cursor);
    }
    let mut chunk = Map::new();
    let mut bytes = 0usize;
    let mut next: Option<String> = None;
    for (index, (path, source)) in entries.iter().enumerate() {
        let size = source.len();
        if !chunk.is_empty() && bytes.saturating_add(size) > limit_bytes {
            let previous = entries[index - 1].0.clone();
            next = Some(previous);
            break;
        }
        bytes = bytes.saturating_add(size);
        chunk.insert(path.clone(), Value::String(source.clone()));
    }
    let mut result = full;
    result["files"] = Value::Object(chunk);
    result["next"] = next.map(Value::String).unwrap_or(Value::Null);
    result["chunk_bytes"] = json!(bytes);
    result
}

/// 完整源码快照（blob 分支使用）；不调用 Node、不做编译。
pub(crate) fn bundle(arguments: &Value, paths: &Paths) -> Result<Value, String> {
    let project_id = project_id(arguments)?;
    let workspace = crate::workbench::project_workspace(paths, &project_id)?;
    let root: PathBuf = workspace.join("webxui");
    collect(&project_id, &workspace, &root)
}

/// 供编辑器浏览器预览读取项目源码；纯读取，不依赖 Node。
/// 单页结果限制在约 250 KB 源码，由编辑器按 `next` 游标拉取完整映射；大结果优先走 blob。
pub fn sources(arguments: &Value, paths: &Paths) -> Result<Value, String> {
    let full = bundle(arguments, paths)?;
    let after = arguments.get("after").and_then(Value::as_str);
    let limit = chunk_limit(arguments)?;
    Ok(paginate(full, after, limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_workspace(tag: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!(
                "svelte-preview-{tag}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        fs::create_dir_all(root.join("webxui/pages")).unwrap();
        fs::create_dir_all(root.join("webxui/components")).unwrap();
        fs::create_dir_all(root.join("webxui/node_modules/pkg")).unwrap();
        fs::create_dir_all(root.join("webxui/dist/islands")).unwrap();
        root
    }

    #[test]
    fn collects_text_sources_and_skips_dependency_dirs() {
        let workspace = temp_workspace("collect");
        let root = workspace.join("webxui");
        fs::write(root.join("pages/home.svelte"), "<div/>").unwrap();
        fs::write(root.join("components/Button.svelte"), "<button/>").unwrap();
        fs::write(root.join("components/layout.ts"), "export const x = 1;").unwrap();
        fs::write(root.join("components/icon.png"), [0u8, 1, 2]).unwrap();
        fs::write(root.join("components/types.d.ts"), "export interface X {}").unwrap();
        fs::write(root.join("app.css"), "@import './styles/tokens.css';").unwrap();
        fs::write(root.join("node_modules/pkg/index.js"), "ignored").unwrap();
        fs::write(root.join("dist/islands/island.js"), "ignored").unwrap();
        let result = collect("p1", &workspace, &root).unwrap();
        let files = result["files"].as_object().unwrap();
        assert!(files.contains_key("pages/home.svelte"));
        assert!(files.contains_key("components/Button.svelte"));
        assert!(files.contains_key("components/layout.ts"));
        assert!(files.contains_key("app.css"));
        assert!(!files.contains_key("components/icon.png"));
        assert!(!files.contains_key("components/types.d.ts"));
        assert!(!files.keys().any(|path| path.starts_with("node_modules/")));
        assert!(!files.keys().any(|path| path.starts_with("dist/")));
        assert_eq!(result["built"], json!(false));
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn built_flag_tracks_dist_index() {
        let workspace = temp_workspace("built");
        let root = workspace.join("webxui");
        fs::write(root.join("pages/home.svelte"), "<div/>").unwrap();
        let before = collect("p1", &workspace, &root).unwrap();
        assert_eq!(before["built"], json!(false));
        fs::write(root.join("dist/index.html"), "<!doctype html>").unwrap();
        let after = collect("p1", &workspace, &root).unwrap();
        assert_eq!(after["built"], json!(true));
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn rejects_missing_webxui_dir() {
        let workspace = temp_workspace("missing");
        let root = workspace.join("webxui");
        fs::remove_dir_all(&root).unwrap();
        let error = collect("p1", &workspace, &root).unwrap_err();
        assert!(error.contains("缺少 webxui"));
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn paginates_without_losing_or_duplicating_files() {
        let workspace = temp_workspace("pages");
        let root = workspace.join("webxui");
        fs::write(root.join("pages/home.svelte"), "0123456789").unwrap();
        fs::write(root.join("pages/search.svelte"), "abcdefghij").unwrap();
        fs::write(root.join("app.css"), "body{}").unwrap();
        let full = collect("p1", &workspace, &root).unwrap();
        let first = paginate(full.clone(), None, 12);
        assert!(first["next"].is_string());
        assert!(first["files"].as_object().unwrap().contains_key("app.css"));
        assert_eq!(first["next"], json!("app.css"));
        let second = paginate(full, first["next"].as_str(), 12);
        assert!(second["files"].as_object().unwrap().contains_key("pages/home.svelte"));
        assert_eq!(second["next"], json!("pages/home.svelte"));
        let third = paginate(collect("p1", &workspace, &root).unwrap(), second["next"].as_str(), 12);
        assert!(third["files"].as_object().unwrap().contains_key("pages/search.svelte"));
        assert_eq!(third["next"], json!(null));
        let _ = fs::remove_dir_all(&workspace);
    }
}
