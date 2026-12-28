//! Standard Svelte project archive (`.wxui`, format `webxui-svelte-project/1`).
//! Old A2UI snapshot documents are intentionally not compatible.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::components::Paths;
use crate::workbench::store;

pub const FORMAT: &str = "webxui-svelte-project/1";
const SKIP_DIRS: &[&str] = &[
    "node_modules", "dist", ".vite", ".cache", "coverage", "target", "out", ".git", ".workbench", ".scratch", "releases", "tests",
    "components", "shared", "styles", "lib",
];

fn safe_relative(path: &str) -> bool {
    let path = path.replace('\\', "/");
    if path.is_empty() || path.starts_with('/') || path.contains('\0') {
        return false;
    }
    path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let value = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((value >> 18) & 63) as usize] as char);
        out.push(TABLE[((value >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((value >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(value & 63) as usize] as char } else { '=' });
    }
    out
}

fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut values = Vec::new();
    for ch in text.chars() {
        if ch.is_ascii_whitespace() { continue; }
        let value = match ch {
            'A'..='Z' => ch as u8 - b'A',
            'a'..='z' => ch as u8 - b'a' + 26,
            '0'..='9' => ch as u8 - b'0' + 52,
            '+' => 62,
            '/' => 63,
            '=' => continue,
            other => return Err(format!("非法 base64 字符：{other}")),
        };
        values.push(value);
    }
    let mut out = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        if chunk.len() < 2 { return Err("base64 长度不合法".to_string()); }
        let b0 = chunk[0] as u32;
        let b1 = chunk[1] as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let b3 = *chunk.get(3).unwrap_or(&0) as u32;
        let value = (b0 << 18) | (b1 << 12) | (b2 << 6) | b3;
        out.push(((value >> 16) & 255) as u8);
        if chunk.len() > 2 { out.push(((value >> 8) & 255) as u8); }
        if chunk.len() > 3 { out.push((value & 255) as u8); }
    }
    Ok(out)
}

fn collect(root: &Path, dir: &Path, target: &mut BTreeMap<String, String>, total: &mut usize) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|error| format!("读取 {} 失败：{error}", dir.display()))?.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if path.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) { continue; }
            collect(root, &path, target, total)?;
        } else if path.is_file() {
            if *total > 64 * 1024 * 1024 { return Err("项目归档超过 64 MiB".to_string()); }
            let relative = path.strip_prefix(root).map_err(|error| error.to_string())?.to_string_lossy().replace('\\', "/");
            if !safe_relative(&relative) { continue; }
            let bytes = fs::read(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
            *total += bytes.len();
            target.insert(relative, base64_encode(&bytes));
        }
    }
    Ok(())
}

/// Export a standard Svelte workspace as `webxui-svelte-project/1` JSON.
pub fn export_bundle(project: &store::Project) -> Result<Value, String> {
    let root = &project.workspace;
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    for folder in ["webxui", "package", "src", ".webxui/assets"] {
        let dir = root.join(folder);
        if dir.is_dir() { collect(root, &dir, &mut files, &mut total)?; }
    }
    for name in ["Cargo.toml", "Cargo.lock", "build.sh", "build.json"] {
        let path = root.join(name);
        if path.is_file() {
            let bytes = fs::read(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
            total += bytes.len();
            files.insert(name.to_string(), base64_encode(&bytes));
        }
    }
    let meta = root.join(".webxui").join("project.json");
    if meta.is_file() {
        let bytes = fs::read(&meta).map_err(|error| format!("读取 {} 失败：{error}", meta.display()))?;
        total += bytes.len();
        files.insert(".webxui/project.json".to_string(), base64_encode(&bytes));
    }
    if total > 64 * 1024 * 1024 { return Err("项目归档超过 64 MiB".to_string()); }
    let safe_name: String = project.title.chars().map(|ch| {
        if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else if ch.is_whitespace() { '-' } else { ch }
    }).collect();
    let filename = format!("{}.wxui", safe_name.trim());
    Ok(json!({
        "project_id": project.id,
        "filename": if filename == ".wxui" { format!("{}.wxui", project.slug) } else { filename },
        "content": {
            "format": FORMAT,
            "id": project.id,
            "name": project.title,
            "app": { "id": project.slug, "name": project.title },
            "files": files,
        },
        "revision": project.updated_at_ms,
    }))
}

/// Import a `webxui-svelte-project/1` bundle into a new standard simple project.
pub fn import_bundle(paths: &Paths, document: &Value) -> Result<Value, String> {
    if document.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(format!("不兼容的项目文件格式；只支持 {FORMAT}（旧 A2UI 项目不再兼容）"));
    }
    let name = document.get("name").and_then(Value::as_str).filter(|value| !value.trim().is_empty()).unwrap_or("导入项目").trim().to_string();
    let files = document.get("files").and_then(Value::as_object).ok_or_else(|| "项目归档缺少 files 对象".to_string())?;
    if files.is_empty() { return Err("项目归档缺少文件".to_string()); }
    let created = store::create_project(paths, &json!({ "title": name, "kind": "simple" }))?;
    let project = created.get("project").ok_or_else(|| "创建导入项目没有返回 project".to_string())?;
    let id = project.get("id").and_then(Value::as_str).ok_or_else(|| "创建导入项目没有返回 id".to_string())?.to_string();
    let workspace = PathBuf::from(project.get("workspace").and_then(Value::as_str).ok_or_else(|| "创建导入项目没有返回 workspace".to_string())?);
    let mut count = 0usize;
    let mut bytes_total = 0usize;
    for (relative, encoded) in files {
        if !safe_relative(relative) { return Err(format!("项目归档包含非法路径：{relative}")); }
        let Some(text) = encoded.as_str() else { return Err(format!("文件 {relative} 必须是 base64 字符串")); };
        let bytes = base64_decode(text)?;
        bytes_total += bytes.len();
        if bytes_total > 64 * 1024 * 1024 { return Err("项目归档超过 64 MiB".to_string()); }
        let target = workspace.join(relative);
        if let Some(parent) = target.parent() { fs::create_dir_all(parent).map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?; }
        fs::write(&target, bytes).map_err(|error| format!("写入 {} 失败：{error}", target.display()))?;
        count += 1;
    }
    crate::standard_project::install_builtin_components(&workspace, paths)?;
    let doc = crate::files::get(paths, &id)?;
    let _ = count;
    Ok(doc)
}
