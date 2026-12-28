//! Project binary assets (images, fonts) stored next to a file's versions.
//!
//! Layout under $SVCD_DATA_DIR:
//!
//!   files/<id>/assets/<hash16>-<name>            live assets
//!   files/<id>/versions/<n>.resources/assets/    frozen copies per version
//!
//! A page stores a stable logical URL: /f/<id>/assets/<stored>. The preview
//! copies the referenced bytes to media/<stored>.
//!
//! Limits are on this layer: 8 MiB per file, 64 MiB total per project. Delete
//! only removes unreferenced assets. Version snapshots keep their own copy, so
//! restoring an old version can re-materialize a file deleted later.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use svcd_plugin::blob::BlobArg;

use crate::components::Paths;
use crate::files;

pub const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const HASH_PREFIX_CHARS: usize = 16;
const MAX_STEM_CHARS: usize = 64;
const TEMP_SUFFIX: &str = ".uploading";

/// 标准工程：<workspace>/webxui/public/assets；旧存储：<data>/files/<id>/assets。
pub fn assets_dir(paths: &Paths, id: &str) -> PathBuf {
    if let Ok(project) = crate::workbench::project_record(paths, id) {
        return project
            .workspace
            .join("webxui")
            .join("public")
            .join("assets");
    }
    files::file_root(paths, id).join("assets")
}

fn is_standard(paths: &Paths, id: &str) -> bool {
    crate::workbench::project_record(paths, id).is_ok()
}

/// Live asset path for a stored name. Callers validate stored first.
pub fn asset_path(paths: &Paths, id: &str, stored: &str) -> Option<PathBuf> {
    safe_name(stored)?;
    Some(assets_dir(paths, id).join(stored))
}

/// Version resource directory holding a frozen copy of referenced assets.
pub fn version_assets_dir(resources: &Path) -> PathBuf {
    resources.join("assets")
}

/// MIME whitelist: png / jpeg / webp / svg / woff2.
pub fn mime_for_name(name: &str) -> Option<&'static str> {
    let extension = Path::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "woff2" => Some("font/woff2"),
        _ => None,
    }
}

fn canonical_mime(raw: Option<&str>, name: &str) -> Result<&'static str, String> {
    let from_name = mime_for_name(name);
    let provided = raw
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|value| !value.is_empty())
        .map(|value| match value.as_str() {
            "image/jpg" => "image/jpeg".to_string(),
            other => other.to_string(),
        });
    let candidate = provided
        .as_deref()
        .or(from_name)
        .ok_or_else(|| "只允许 png/jpeg/webp/svg/woff2".to_string())?;
    let canonical = match candidate {
        "image/png" => "image/png",
        "image/jpeg" => "image/jpeg",
        "image/webp" => "image/webp",
        "image/svg+xml" => "image/svg+xml",
        "font/woff2" => "font/woff2",
        _ => return Err("只允许 png/jpeg/webp/svg/woff2".to_string()),
    };
    if let Some(from_name) = from_name {
        if from_name != canonical {
            return Err("文件扩展名与 MIME 类型不一致".to_string());
        }
    }
    Ok(canonical)
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "font/woff2" => "woff2",
        _ => "bin",
    }
}

pub fn valid_stored(name: &str) -> bool {
    safe_name(name).is_some()
}

fn safe_name(name: &str) -> Option<&str> {
    if name.is_empty() || name.len() > 180 {
        return None;
    }
    let first = name.chars().next()?;
    if !first.is_ascii_alphanumeric() {
        return None;
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
    {
        return None;
    }
    if name.contains("..") || name.contains('/') || name.contains('\\') {
        return None;
    }
    Some(name)
}

fn clean_stem(name: &str) -> String {
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("asset");
    let mut clean = String::new();
    for ch in stem.chars() {
        let mapped = if ch.is_ascii_alphanumeric() {
            ch.to_ascii_lowercase()
        } else if matches!(ch, '-' | '_') {
            ch
        } else {
            '-'
        };
        if mapped == '-' && clean.ends_with('-') {
            continue;
        }
        clean.push(mapped);
    }
    let clean = clean.trim_matches('-').replace("--", "-");
    let clean = clean.trim_matches('-');
    if clean.is_empty() {
        "asset".to_string()
    } else {
        clean.chars().take(MAX_STEM_CHARS).collect()
    }
}

fn hash_of(blob: &BlobArg) -> Result<String, String> {
    let raw = blob
        .id
        .strip_prefix("sha256:")
        .ok_or_else(|| "blob 缺少 sha256 内容 id".to_string())?;
    if raw.len() < HASH_PREFIX_CHARS
        || !raw
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
    {
        return Err("blob 内容 id 不是 sha256".to_string());
    }
    Ok(raw[..HASH_PREFIX_CHARS].to_string())
}

fn stored_name(blob: &BlobArg, name: &str, mime: &str) -> Result<String, String> {
    let hash = hash_of(blob)?;
    Ok(format!(
        "{}-{}.{}",
        hash,
        clean_stem(name),
        extension_for(mime)
    ))
}

/// All live assets, with current-document reference counts.
pub fn list(paths: &Paths, id: &str) -> Result<Value, String> {
    let file = files::get(paths, id)?;
    let pages = file
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let standard = is_standard(paths, id);
    let refs = if standard {
        svelte_references(paths, id)?
    } else {
        references_for_file(&pages, file.get("app"), id)
    };
    let dir = assets_dir(paths, id);
    let mut assets = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.filter_map(Result::ok) {
            let stored = entry.file_name().to_string_lossy().into_owned();
            if stored.ends_with(TEMP_SUFFIX) || !entry.path().is_file() {
                continue;
            }
            if let Some(entry) = describe(
                &entry.path(),
                id,
                &stored,
                refs.get(&stored).copied().unwrap_or(0),
                standard,
            ) {
                assets.push(entry);
            }
        }
    }
    assets.sort_by(|left, right| {
        let key = |value: &Value| {
            value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        key(left).cmp(&key(right))
    });
    let bytes: u64 = assets
        .iter()
        .filter_map(|asset| asset.get("bytes").and_then(Value::as_u64))
        .sum();
    Ok(json!({
        "assets": assets,
        "bytes": bytes,
        "limit": MAX_TOTAL_BYTES,
    }))
}

fn describe(
    path: &Path,
    id: &str,
    stored: &str,
    referenced: usize,
    standard: bool,
) -> Option<Value> {
    let bytes = fs::metadata(path).ok()?.len();
    let mime = mime_for_name(stored).unwrap_or("application/octet-stream");
    let name = stored
        .split_once('-')
        .map(|(_, rest)| rest)
        .unwrap_or(stored)
        .to_string();
    let hash = stored.split_once('-').map(|(head, _)| head).unwrap_or("");
    let kind = if mime.starts_with("image/") {
        "image"
    } else if mime.starts_with("font/") {
        "font"
    } else {
        "other"
    };
    Some(json!({
        "stored": stored,
        "name": name,
        "mime": mime,
        "bytes": bytes,
        "hash": hash,
        "kind": kind,
        "url": if standard {
            format!("assets/{stored}")
        } else {
            asset_url(id, stored)
        },
        "referenced": referenced,
        "unused": referenced == 0,
    }))
}

pub fn asset_url(id: &str, stored: &str) -> String {
    format!("/f/{id}/assets/{stored}")
}

/// Copy one host blob into the project and return its asset entry.
pub fn upload(
    paths: &Paths,
    id: &str,
    blob: &BlobArg,
    name: Option<&str>,
    mime: Option<&str>,
) -> Result<Value, String> {
    files::get(paths, id)?;
    let standard = is_standard(paths, id);
    let name = name
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("asset");
    let mime = canonical_mime(mime, name)?;
    if blob.size == 0 {
        return Err("不能上传空文件".to_string());
    }
    if blob.size > MAX_ASSET_BYTES {
        return Err(format!(
            "单个资源不能超过 {} MiB",
            MAX_ASSET_BYTES / 1024 / 1024
        ));
    }
    let stored = stored_name(blob, name, mime)?;
    let used = total_bytes(paths, id)?;
    let existing = assets_dir(paths, id).join(&stored);
    if !existing.is_file() && used + blob.size > MAX_TOTAL_BYTES {
        return Err(format!(
            "项目资源总量不能超过 {} MiB",
            MAX_TOTAL_BYTES / 1024 / 1024
        ));
    }

    let dir = assets_dir(paths, id);
    fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    if !existing.is_file() {
        let temp = dir.join(format!("{stored}{TEMP_SUFFIX}"));
        let mut source = blob.open()?;
        let mut target = fs::File::create(&temp)
            .map_err(|error| format!("create {}: {error}", temp.display()))?;
        let copied = std::io::copy(&mut source, &mut target)
            .map_err(|error| format!("copy {}: {error}", blob.path.display()))?;
        target
            .flush()
            .map_err(|error| format!("flush {}: {error}", temp.display()))?;
        drop(target);
        if copied == 0 || copied > MAX_ASSET_BYTES {
            let _ = fs::remove_file(&temp);
            return Err("资源写入失败或超过大小上限".to_string());
        }
        fs::rename(&temp, &existing)
            .map_err(|error| format!("rename {}: {error}", existing.display()))?;
    }

    describe(&existing, id, &stored, 0, standard).ok_or_else(|| "资源写入后无法读取".to_string())
}

pub fn delete(paths: &Paths, id: &str, stored: &str) -> Result<Value, String> {
    let file = files::get(paths, id)?;
    let pages = file
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let refs = if is_standard(paths, id) {
        svelte_references(paths, id)?
    } else {
        references_for_file(&pages, file.get("app"), id)
    };
    let count = refs.get(stored).copied().unwrap_or(0);
    if count > 0 {
        return Err(format!("资源仍被 {count} 处引用，先在页面里移除"));
    }
    let path = asset_path(paths, id, stored).ok_or_else(|| "资源名不合法".to_string())?;
    if !path.is_file() {
        return Err("资源不存在".to_string());
    }
    fs::remove_file(&path).map_err(|error| format!("delete {}: {error}", path.display()))?;
    Ok(json!({ "stored": stored, "deleted": true }))
}

pub fn total_bytes(paths: &Paths, id: &str) -> Result<u64, String> {
    let dir = assets_dir(paths, id);
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.filter_map(Result::ok) {
            if !entry.path().is_file() {
                continue;
            }
            if let Ok(metadata) = entry.metadata() {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    Ok(total)
}

/// Freeze referenced assets into versions/<n>.resources/assets.
pub fn snapshot(
    paths: &Paths,
    id: &str,
    resources: &Path,
    pages: &[Value],
) -> Result<Vec<String>, String> {
    let refs = references(pages, id);
    if refs.is_empty() {
        return Ok(Vec::new());
    }
    let source = assets_dir(paths, id);
    let target = version_assets_dir(resources);
    let mut names = Vec::new();
    for stored in refs.keys() {
        let from = source.join(stored);
        if !from.is_file() {
            continue;
        }
        fs::create_dir_all(&target)
            .map_err(|error| format!("create {}: {error}", target.display()))?;
        let to = target.join(stored);
        fs::copy(&from, &to).map_err(|error| format!("copy {}: {error}", from.display()))?;
        names.push(stored.clone());
    }
    names.sort();
    Ok(names)
}

/// Re-materialize a version's frozen assets into the live project.
pub fn restore(resources: &Path, paths: &Paths, id: &str) -> Result<usize, String> {
    let source = version_assets_dir(resources);
    if !source.is_dir() {
        return Ok(0);
    }
    let target = assets_dir(paths, id);
    fs::create_dir_all(&target).map_err(|error| format!("create {}: {error}", target.display()))?;
    let mut restored = 0;
    for entry in fs::read_dir(&source)
        .map_err(|error| format!("read {}: {error}", source.display()))?
        .filter_map(Result::ok)
    {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if safe_name(&name).is_none() {
            continue;
        }
        let to = target.join(&name);
        if !to.is_file() {
            fs::copy(&path, &to).map_err(|error| format!("copy {}: {error}", path.display()))?;
            restored += 1;
        }
    }
    Ok(restored)
}

/// Assets referenced by pages, with per-stored occurrence counts.
fn app_icon_stored(app: Option<&Value>) -> Option<String> {
    let raw = app?.get("icon")?.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let stored = raw.rsplit("/assets/").next().unwrap_or(raw).trim_matches('/');
    if stored.is_empty() || safe_name(stored).is_none() {
        return None;
    }
    Some(stored.to_string())
}

/// 标准 Svelte 工程：扫描 pages/components 源码里 `assets/<stored>` 引用。
fn svelte_references(paths: &Paths, id: &str) -> Result<BTreeMap<String, usize>, String> {
    let mut refs: BTreeMap<String, usize> = BTreeMap::new();
    let Ok(project) = crate::workbench::project_record(paths, id) else {
        return Ok(refs);
    };
    let mut texts = Vec::new();
    for folder in ["pages", "components"] {
        collect_source_text(
            &project.workspace.join("webxui").join(folder),
            &mut texts,
        );
    }
    for text in texts {
        let mut rest = text.as_str();
        while let Some(index) = rest.find("assets/") {
            let tail = &rest[index + "assets/".len()..];
            let end = tail
                .char_indices()
                .find(|(_, ch)| {
                    matches!(
                        ch,
                        '"' | '\'' | ' ' | ')' | '(' | '?' | '#' | ',' | '\n' | '\r' | '\t'
                    )
                })
                .map(|(index, _)| index)
                .unwrap_or(tail.len());
            let stored = &tail[..end];
            if safe_name(stored).is_some() {
                *refs.entry(stored.to_string()).or_insert(0) += 1;
            }
            rest = &tail[end..];
            if rest.is_empty() {
                break;
            }
            // 跳过当前字符，避免空指针/死循环。
            let mut chars = rest.chars();
            if chars.next().is_some() {
                rest = chars.as_str();
            }
        }
    }
    Ok(refs)
}

fn collect_source_text(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            collect_source_text(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("svelte") {
            if let Ok(text) = fs::read_to_string(&path) {
                out.push(text);
            }
        }
    }
}

/// 页面引用 + 应用图标引用（app.icon），避免把正在用的图标当未使用资源删掉。
fn references_for_file(
    pages: &[Value],
    app: Option<&Value>,
    id: &str,
) -> BTreeMap<String, usize> {
    let mut refs = references(pages, id);
    if let Some(stored) = app_icon_stored(app) {
        *refs.entry(stored).or_insert(0) += 1;
    }
    refs
}

pub fn references(pages: &[Value], id: &str) -> BTreeMap<String, usize> {
    let prefix = format!("/f/{id}/assets/");
    let mut found = HashMap::new();
    for page in pages {
        walk_strings(page, &mut |text| {
            let mut rest = text;
            while let Some(index) = rest.find(&prefix) {
                let tail = &rest[index + prefix.len()..];
                let end = tail
                    .char_indices()
                    .find(|(_, ch)| {
                        matches!(
                            ch,
                            '"' | '\''
                                | ' '
                                | ')'
                                | '('
                                | '?'
                                | '#'
                                | '\n'
                                | '\r'
                                | '\t'
                                | '<'
                                | '>'
                        )
                    })
                    .map(|(offset, _)| offset)
                    .unwrap_or(tail.len());
                let stored = &tail[..end];
                if safe_name(stored).is_some() {
                    *found.entry(stored.to_string()).or_insert(0) += 1;
                }
                rest = &tail[end..];
            }
        });
    }
    found.into_iter().collect()
}

fn walk_strings(value: &Value, visit: &mut impl FnMut(&str)) {
    match value {
        Value::String(text) => visit(text),
        Value::Array(items) => {
            for item in items {
                walk_strings(item, visit);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                walk_strings(item, visit);
            }
        }
        _ => {}
    }
}

/// Read referenced assets for export. Returns (stored, bytes) sorted by name.
pub fn read_referenced(
    paths: &Paths,
    id: &str,
    pages: &[Value],
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let refs = references(pages, id);
    let mut out = Vec::new();
    for stored in refs.keys() {
        let path = assets_dir(paths, id).join(stored);
        let mut bytes = Vec::new();
        fs::File::open(&path)
            .and_then(|mut file| file.read_to_end(&mut bytes))
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        out.push((stored.clone(), bytes));
    }
    Ok(out)
}

/// Write asset bytes under a fresh project id while importing an archive.
pub fn write_imported(paths: &Paths, id: &str, stored: &str, bytes: &[u8]) -> Result<(), String> {
    let safe = safe_name(stored).ok_or_else(|| format!("非法资源名 {stored}"))?;
    if bytes.len() as u64 > MAX_ASSET_BYTES {
        return Err(format!("资源 {stored} 超过 8 MiB"));
    }
    let used = total_bytes(paths, id)?;
    let target = assets_dir(paths, id).join(safe);
    if !target.is_file() && used + bytes.len() as u64 > MAX_TOTAL_BYTES {
        return Err("导入资源总量超过 64 MiB".to_string());
    }
    fs::create_dir_all(assets_dir(paths, id)).map_err(|error| format!("create assets: {error}"))?;
    fs::write(&target, bytes).map_err(|error| format!("write {}: {error}", target.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn paths() -> Paths {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        Paths {
            web: PathBuf::new(),
            data: std::env::temp_dir().join(format!(
                "webxui-assets-{}-{nanos}-{unique}",
                std::process::id()
            )),
        }
    }

    fn page(src: &str) -> Value {
        json!({
            "name": "home",
            "title": "首页",
            "snapshot": {
                "surfaceId": "home",
                "dataModel": {},
                "components": [
                    { "id": "root", "component": "Column", "children": ["img"] },
                    { "id": "img", "component": "Image", "src": src }
                ]
            }
        })
    }

    fn blob(path: &Path, size: u64) -> BlobArg {
        let id = format!("sha256:{}", "a".repeat(64));
        BlobArg {
            id,
            path: path.to_path_buf(),
            size,
        }
    }
}
