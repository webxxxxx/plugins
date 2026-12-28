//! 标准 Svelte UI Pack（`webxui.ui-pack/1`）的发现、校验与安装。
//!
//! 包根目录是已安装插件 `uiPacks` 指向的 manifest 所在目录：`manifest.json`
//! 声明 `format/id/version/components`，每个组件目录是标准 Svelte 5 组件 +
//! schema v1 `component.json` + 可选 assets（见 ADR-0075 第 5 节）。
//! 旧 A2UI `webxui-ui-pack/1|2` 不再兼容，只进入 `rejected` 并提示重建；
//! 安装把选定组件目录复制到目标项目 `webxui/components/<Name>/`，构建交给项目 Vite。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::path::Path as StdPath;

use serde_json::{json, Value};

use crate::svelte_components::{valid_component_name, validate_manifest};

pub const PACK_FORMAT: &str = "webxui.ui-pack/1";

/// WebXUI 插件目录是 `<plugins_root>/<plugin-id>`；宿主通过 SVCD_PLUGIN_DIR 注入。
pub fn plugins_root_from_env() -> Option<PathBuf> {
    let plugin_dir = std::env::var_os("SVCD_PLUGIN_DIR")?;
    PathBuf::from(plugin_dir).parent().map(StdPath::to_path_buf)
}
const PACK_KEYS: &[&str] = &["format", "id", "version", "title", "description", "components"];
const MAX_COMPONENT_FILES: usize = 1024;
const MAX_COMPONENT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct PackComponent {
    pub name: String,
    pub rel_text: String,
    pub rel: PathBuf,
    pub manifest: Value,
    pub entry: String,
}

#[derive(Clone, Debug)]
pub struct Pack {
    pub plugin_id: String,
    pub pack_id: String,
    pub pack_version: String,
    pub manifest: Value,
    pub root: PathBuf,
    pub components: Vec<PackComponent>,
}

pub struct RejectedPack {
    pub plugin_id: String,
    pub manifest_path: PathBuf,
    pub pack_id: Option<String>,
    pub pack_version: Option<String>,
    pub reason: String,
}

fn is_safe_relative(rel: &str) -> bool {
    if rel.is_empty() || rel.contains('\\') || rel.starts_with('/') || rel.contains(':') {
        return false;
    }
    if rel.chars().any(|ch| (ch as u32) < 0x20 || ch == '\u{7f}') {
        return false;
    }
    !rel.split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
}

fn valid_pack_ident(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        && value.len() <= 128
}

/// 校验 pack manifest 与它引用的组件目录；返回可索引/可安装的 pack。
pub fn validate_pack(root: &Path, manifest: &Value) -> Result<Pack, String> {
    let Some(object) = manifest.as_object() else {
        return Err("UI Pack manifest 必须是 JSON 对象".to_string());
    };
    let format = object.get("format").and_then(Value::as_str).unwrap_or("");
    if format.starts_with("webxui-ui-pack/") || object.contains_key("catalog") || object.contains_key("platforms") {
        return Err(format!(
            "旧 A2UI UI Pack 已不兼容（format={format:?}）：请按 webxui.ui-pack/1 用 component.json + .svelte + assets 重建"
        ));
    }
    for key in object.keys() {
        if !PACK_KEYS.contains(&key.as_str()) {
            return Err(format!("UI Pack manifest 不支持字段：{key}"));
        }
    }
    if format != PACK_FORMAT {
        return Err(format!("UI Pack manifest 的 format 必须是 {PACK_FORMAT}，收到 {format:?}"));
    }
    let Some(id) = object.get("id").and_then(Value::as_str) else {
        return Err("UI Pack manifest 缺 id".to_string());
    };
    if !valid_pack_ident(id) {
        return Err(format!("UI Pack id 不合法：{id}"));
    }
    let Some(version) = object.get("version").and_then(Value::as_str) else {
        return Err("UI Pack manifest 缺 version".to_string());
    };
    if !valid_pack_ident(version) {
        return Err(format!("UI Pack version 不合法：{version}"));
    }
    for field in ["title", "description"] {
        if object.get(field).is_some_and(|value| !value.is_string()) {
            return Err(format!("UI Pack manifest 的 {field} 必须是字符串"));
        }
    }
    let Some(entries) = object.get("components").and_then(Value::as_array) else {
        return Err("UI Pack manifest 的 components 必须是数组".to_string());
    };
    let mut components = Vec::new();
    let mut names: HashMap<String, ()> = HashMap::new();
    for entry in entries {
        let Some(rel_text) = entry.as_str() else {
            return Err("UI Pack components 的元素必须是组件目录相对路径".to_string());
        };
        if !is_safe_relative(rel_text) {
            return Err(format!("UI Pack 组件目录不安全：{rel_text}"));
        }
        let dir = root.join(rel_text.replace('/', &std::path::MAIN_SEPARATOR.to_string()));
        if !dir.is_dir() {
            return Err(format!("UI Pack 组件目录不存在：{rel_text}"));
        }
        let manifest_path = dir.join("component.json");
        let text = fs::read_to_string(&manifest_path)
            .map_err(|error| format!("读取 {} 失败：{error}", manifest_path.display()))?;
        let component_manifest: Value = serde_json::from_str(&text)
            .map_err(|error| format!("{} 不是有效 JSON：{error}", manifest_path.display()))?;
        let Some(name) = rel_text.rsplit('/').next().map(str::to_string) else {
            return Err(format!("UI Pack 组件目录没有名字：{rel_text}"));
        };
        if !valid_component_name(&name) {
            return Err(format!("UI Pack 组件目录名必须是 PascalCase：{rel_text}"));
        }
        let errors = validate_manifest(&component_manifest, Some(&name));
        if !errors.is_empty() {
            return Err(format!("{rel_text}/component.json 校验失败：{}", errors.join("；")));
        }
        let Some(entry_name) = component_manifest
            .get("entry")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return Err(format!("{rel_text}/component.json 缺 entry"));
        };
        let entry_source = dir.join(entry_name.replace('/', &std::path::MAIN_SEPARATOR.to_string()));
        if !entry_source.is_file() {
            return Err(format!("{rel_text} 的 entry 文件不存在：{entry_name}"));
        }
        if names.insert(name.clone(), ()).is_some() {
            return Err(format!("UI Pack 组件名重复：{name}"));
        }
        components.push(PackComponent {
            name,
            rel_text: rel_text.to_string(),
            rel: PathBuf::from(rel_text.replace('/', &std::path::MAIN_SEPARATOR.to_string())),
            manifest: component_manifest,
            entry: entry_name.to_string(),
        });
    }
    components.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(Pack {
        plugin_id: String::new(),
        pack_id: id.to_string(),
        pack_version: version.to_string(),
        manifest: manifest.clone(),
        root: root.to_path_buf(),
        components,
    })
}

fn read_json(path: &Path) -> Option<Value> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

fn safe_join(base: &Path, relative: &str) -> Option<PathBuf> {
    if !is_safe_relative(relative) {
        return None;
    }
    let mut path = base.to_path_buf();
    for part in relative.split('/') {
        path.push(part);
    }
    Some(path)
}

fn compare_versions(left: &str, right: &str) -> Ordering {
    let mut left_parts = left.split('.');
    let mut right_parts = right.split('.');
    loop {
        match (left_parts.next(), right_parts.next()) {
            (Some(a), Some(b)) => {
                let ordering = match (a.parse::<u64>(), b.parse::<u64>()) {
                    (Ok(a), Ok(b)) => a.cmp(&b),
                    _ => a.cmp(b),
                };
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn collect(plugins_root: &Path) -> (Vec<Pack>, Vec<RejectedPack>) {
    let mut packs = Vec::new();
    let mut rejected = Vec::new();
    let Ok(entries) = fs::read_dir(plugins_root) else {
        return (packs, rejected);
    };
    for entry in entries.flatten() {
        let plugin_root = entry.path();
        if !plugin_root.is_dir() || !plugin_root.join("enabled").is_file() {
            continue;
        }
        let Some(plugin_id) = plugin_root.file_name().and_then(|name| name.to_str()).map(str::to_string) else {
            continue;
        };
        let Ok(current) = fs::read_to_string(plugin_root.join("current")) else {
            continue;
        };
        let version = current.trim();
        if version.is_empty() || version.contains(['/', '\\']) {
            continue;
        }
        let version_dir = plugin_root.join(version);
        if !version_dir.is_dir() {
            continue;
        }
        let Some(plugin_manifest) = read_json(&version_dir.join("manifest.json")) else {
            continue;
        };
        let Some(refs) = plugin_manifest.get("uiPacks").and_then(Value::as_array) else {
            continue;
        };
        for reference in refs {
            let Some(reference) = reference.as_str() else {
                continue;
            };
            let Some(manifest_path) = safe_join(&version_dir, reference) else {
                rejected.push(RejectedPack {
                    plugin_id: plugin_id.clone(),
                    manifest_path: version_dir.join(reference),
                    pack_id: None,
                    pack_version: None,
                    reason: format!("uiPacks 路径不安全：{reference}"),
                });
                continue;
            };
            let Some(manifest) = read_json(&manifest_path) else {
                rejected.push(RejectedPack {
                    plugin_id: plugin_id.clone(),
                    manifest_path: manifest_path.clone(),
                    pack_id: None,
                    pack_version: None,
                    reason: format!("找不到或无法解析 UI Pack manifest：{}", manifest_path.display()),
                });
                continue;
            };
            let root = manifest_path.parent().unwrap_or(&version_dir).to_path_buf();
            match validate_pack(&root, &manifest) {
                Ok(mut pack) => {
                    pack.plugin_id = plugin_id.clone();
                    packs.push(pack);
                }
                Err(reason) => {
                    let pack_id = manifest.get("id").and_then(Value::as_str).map(str::to_string);
                    let pack_version = manifest.get("version").and_then(Value::as_str).map(str::to_string);
                    rejected.push(RejectedPack {
                        plugin_id: plugin_id.clone(),
                        manifest_path: manifest_path.clone(),
                        pack_id,
                        pack_version,
                        reason,
                    });
                }
            }
        }
    }
    (packs, rejected)
}

fn better(candidate: &Pack, current: &Pack) -> bool {
    compare_versions(&candidate.pack_version, &current.pack_version)
        .then_with(|| candidate.components.len().cmp(&current.components.len()))
        .then_with(|| candidate.plugin_id.cmp(&current.plugin_id))
        == Ordering::Greater
}

fn dedupe(packs: Vec<Pack>) -> Vec<Pack> {
    let mut by_id: HashMap<String, Pack> = HashMap::new();
    for pack in packs {
        match by_id.get(&pack.pack_id) {
            Some(existing) if better(&pack, existing) => {
                by_id.insert(pack.pack_id.clone(), pack);
            }
            Some(_) => {}
            None => {
                by_id.insert(pack.pack_id.clone(), pack);
            }
        }
    }
    let mut selected: Vec<Pack> = by_id.into_values().collect();
    selected.sort_by(|left, right| left.pack_id.cmp(&right.pack_id).then(left.plugin_id.cmp(&right.plugin_id)));
    selected
}

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x100000001b3);
    }
    *hash ^= 1;
    *hash = hash.wrapping_mul(0x100000001b3);
}

fn hash_tree(hash: &mut u64, dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            hash_tree(hash, &path);
        } else if metadata.is_file() {
            let Ok(relative) = path.strip_prefix(dir) else {
                continue;
            };
            let rel = relative.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
            fnv(hash, rel.as_bytes());
            if let Ok(bytes) = fs::read(&path) {
                fnv(hash, &bytes);
            }
        }
    }
}

/// 已安装 Svelte UI Pack 索引；旧 A2UI pack 进入 rejected 并带重建原因。
pub fn index(plugins_root: &Path) -> Value {
    let (valid, rejected) = collect(plugins_root);
    let selected = dedupe(valid);
    let active: Vec<&Pack> = selected.iter().filter(|pack| !pack.components.is_empty()).collect();
    let mut hash = 0xcbf29ce484222325u64;
    for pack in &selected {
        fnv(&mut hash, pack.plugin_id.as_bytes());
        fnv(&mut hash, pack.pack_id.as_bytes());
        fnv(&mut hash, pack.pack_version.as_bytes());
        fnv(&mut hash, pack.manifest.to_string().as_bytes());
    }
    for rejection in &rejected {
        fnv(&mut hash, rejection.plugin_id.as_bytes());
        fnv(&mut hash, rejection.reason.as_bytes());
    }
    let entries: Vec<Value> = active
        .iter()
        .map(|pack| {
            hash_tree(&mut hash, &pack.root);
            let components: Vec<Value> = pack
                .components
                .iter()
                .map(|component| {
                    json!({
                        "name": component.name,
                        "path": component.rel_text,
                        "entry": component.entry,
                        "manifest": component.manifest,
                    })
                })
                .collect();
            json!({
                "pluginId": pack.plugin_id,
                "manifest": pack.manifest,
                "components": components,
            })
        })
        .collect();
    let rejected_entries: Vec<Value> = rejected
        .iter()
        .map(|item| {
            json!({
                "pluginId": item.plugin_id,
                "manifestPath": item.manifest_path.to_string_lossy(),
                "packId": item.pack_id,
                "packVersion": item.pack_version,
                "reason": item.reason,
            })
        })
        .collect();
    json!({
        "revision": format!("{hash:016x}"),
        "packs": entries,
        "rejected": rejected_entries,
    })
}

/// 定位一个可用 pack；找不到时如果命中 rejected（旧格式等）返回具体重建原因。
pub fn resolve_pack(
    plugins_root: &Path,
    plugin_id: Option<&str>,
    pack_id: &str,
    pack_version: &str,
) -> Result<Pack, String> {
    let (valid, rejected) = collect(plugins_root);
    if let Some(pack) = dedupe(valid)
        .into_iter()
        .find(|pack| {
            pack.pack_id == pack_id
                && pack.pack_version == pack_version
                && plugin_id.is_none_or(|wanted| wanted == pack.plugin_id)
        })
    {
        return Ok(pack);
    }
    if let Some(item) = rejected.iter().find(|item| {
        item.pack_id.as_deref() == Some(pack_id)
            && item.pack_version.as_deref() == Some(pack_version)
            && plugin_id.is_none_or(|wanted| wanted == item.plugin_id)
    }) {
        return Err(format!("UI Pack 不可用（{pack_id}@{pack_version}）：{}", item.reason));
    }
    Err(format!("找不到已安装的 UI Pack：{pack_id}@{pack_version}"))
}

fn copy_tree(
    root: &Path,
    source: &Path,
    target: &Path,
    files: &mut Vec<String>,
    bytes_total: &mut u64,
) -> Result<(), String> {
    let entries = fs::read_dir(source)
        .map_err(|error| format!("读取 {} 失败：{error}", source.display()))?;
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        if file_type.is_symlink() {
            continue;
        }
        let destination = target.join(entry.file_name());
        if file_type.is_dir() {
            fs::create_dir_all(&destination)
                .map_err(|error| format!("创建 {} 失败：{error}", destination.display()))?;
            copy_tree(root, &path, &destination, files, bytes_total)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        if files.len() >= MAX_COMPONENT_FILES {
            return Err(format!("UI Pack 组件文件超过 {MAX_COMPONENT_FILES} 个"));
        }
        let bytes = fs::read(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        *bytes_total = bytes_total.saturating_add(bytes.len() as u64);
        if *bytes_total > MAX_COMPONENT_BYTES {
            return Err(format!("UI Pack 组件总大小超过 {MAX_COMPONENT_BYTES} B"));
        }
        fs::write(&destination, bytes)
            .map_err(|error| format!("写入 {} 失败：{error}", destination.display()))?;
        files.push(
            path.strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
        );
    }
    Ok(())
}

/// 把 pack 中指定的组件目录安装到项目 `webxui/components/<Name>/`。
pub fn install_component(pack: &Pack, workspace: &Path, component_name: &str) -> Result<Value, String> {
    let component = pack
        .components
        .iter()
        .find(|component| component.name == component_name)
        .ok_or_else(|| {
            let names = pack.components.iter().map(|item| item.name.as_str()).collect::<Vec<_>>().join(", ");
            format!("UI Pack {} 没有组件 {component_name}；可用：{names}", pack.pack_id)
        })?;
    let components_root = workspace.join("webxui").join("components");
    let destination = components_root.join(&component.name);
    if destination.exists() {
        return Err(format!(
            "项目里已存在组件 {}：webxui/components/{}（不覆盖已有组件）",
            component.name, component.name
        ));
    }
    fs::create_dir_all(&components_root)
        .map_err(|error| format!("创建 {} 失败：{error}", components_root.display()))?;
    let staging = components_root.join(format!(".{}.install-{}", component.name, std::process::id()));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging).map_err(|error| format!("创建 {} 失败：{error}", staging.display()))?;
    let source = pack.root.join(&component.rel);
    let mut files = Vec::new();
    let mut total = 0u64;
    let copied = copy_tree(&source, &source, &staging, &mut files, &mut total);
    if let Err(error) = copied {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    if let Err(error) = fs::rename(&staging, &destination) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("安装组件到 {} 失败：{error}", destination.display()));
    }
    files.sort();
    Ok(json!({
        "installed": true,
        "name": component.name,
        "pluginId": pack.plugin_id,
        "packId": pack.pack_id,
        "packVersion": pack.pack_version,
        "componentDir": format!("webxui/components/{}", component.name),
        "entry": component.entry,
        "manifest": component.manifest,
        "files": files,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "webxui-svelte-ui-pack-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn component_manifest(name: &str) -> Value {
        json!({
            "format": "webxui.component/1",
            "name": name,
            "title": name,
            "entry": format!("{name}.svelte"),
            "props": { "label": { "type": "string" } }
        })
    }

    fn install_pack(root: &Path, plugin: &str, pack_id: &str, pack_version: &str) -> PathBuf {
        let plugin_root = root.join(plugin);
        write(&plugin_root.join("current"), "1.0.0");
        write(&plugin_root.join("enabled"), "");
        write(
            &plugin_root.join("1.0.0/manifest.json"),
            &json!({
                "schema": 1,
                "id": plugin,
                "version": "1.0.0",
                "uiPacks": ["payload/web/pack/manifest.json"],
                "capabilities": []
            })
            .to_string(),
        );
        let pack_root = plugin_root.join("1.0.0/payload/web/pack");
        write(
            &pack_root.join("manifest.json"),
            &json!({
                "format": PACK_FORMAT,
                "id": pack_id,
                "version": pack_version,
                "components": ["components/PackCard"]
            })
            .to_string(),
        );
        write(
            &pack_root.join("components/PackCard/component.json"),
            &component_manifest("PackCard").to_string(),
        );
        write(&pack_root.join("components/PackCard/PackCard.svelte"), "<article>pack</article>\n");
        write(&pack_root.join("components/PackCard/assets/logo.svg"), "<svg />");
        pack_root
    }

    #[test]
    fn indexes_svelte_packs_and_rejects_old_a2ui_packs() {
        let root = temp_root("index");
        install_pack(&root, "alpha", "acme-ui", "1.0.0");
        // 旧格式 pack 不兼容，进入 rejected 并带重建提示。
        let old_plugin = root.join("legacy");
        write(&old_plugin.join("current"), "1.0.0");
        write(&old_plugin.join("enabled"), "");
        write(
            &old_plugin.join("1.0.0/manifest.json"),
            &json!({
                "schema": 1,
                "id": "legacy",
                "version": "1.0.0",
                "uiPacks": ["payload/web/pack/manifest.json"],
                "capabilities": []
            })
            .to_string(),
        );
        write(
            &old_plugin.join("1.0.0/payload/web/pack/manifest.json"),
            &json!({
                "format": "webxui-ui-pack/1",
                "id": "legacy-ui",
                "version": "0.1.0",
                "catalog": { "components": {} },
                "platforms": { "web": { "modules": {}, "entry": "entry.ts" } }
            })
            .to_string(),
        );

        let index = index(&root);
        let packs = index["packs"].as_array().unwrap();
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0]["pluginId"], "alpha");
        assert_eq!(packs[0]["manifest"]["format"], PACK_FORMAT);
        assert_eq!(packs[0]["components"][0]["name"], "PackCard");
        assert_eq!(packs[0]["components"][0]["manifest"]["name"], "PackCard");
        let rejected = index["rejected"].as_array().unwrap();
        assert_eq!(rejected.len(), 1);
        assert!(rejected[0]["reason"].as_str().unwrap().contains("旧 A2UI UI Pack 已不兼容"));
        assert!(!index["revision"].as_str().unwrap().is_empty());

        let resolved = resolve_pack(&root, Some("alpha"), "acme-ui", "1.0.0").unwrap();
        assert_eq!(resolved.components.len(), 1);
        let error = resolve_pack(&root, Some("legacy"), "legacy-ui", "0.1.0").unwrap_err();
        assert!(error.contains("旧 A2UI UI Pack 已不兼容"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn validates_pack_manifests_and_component_entries() {
        let root = temp_root("validate");
        let pack_root = root.join("pack");
        let manifest = json!({
            "format": PACK_FORMAT,
            "id": "acme",
            "version": "1.0.0",
            "components": ["components/PackCard"]
        });
        write(&pack_root.join("components/PackCard/component.json"), &component_manifest("PackCard").to_string());
        write(&pack_root.join("components/PackCard/PackCard.svelte"), "<article />");
        assert!(validate_pack(&pack_root, &manifest).is_ok());
        let missing = json!({ "format": PACK_FORMAT, "id": "acme", "version": "1.0.0" });
        assert!(validate_pack(&pack_root, &missing).unwrap_err().contains("components 必须是数组"));
        let bad_entry = json!({
            "format": PACK_FORMAT,
            "id": "acme",
            "version": "1.0.0",
            "components": ["components/PackCard"]
        });
        fs::remove_file(pack_root.join("components/PackCard/PackCard.svelte")).unwrap();
        let errors = validate_pack(&pack_root, &bad_entry).unwrap_err();
        assert!(errors.contains("entry 文件不存在"), "{errors}");
        assert!(validate_pack(&pack_root, &json!({
            "format": PACK_FORMAT, "id": "acme", "version": "1.0.0", "components": ["../escape"]
        })).unwrap_err().contains("不安全"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn installs_component_dir_into_project_and_never_overwrites() {
        let root = temp_root("install");
        install_pack(&root, "alpha", "acme-ui", "1.0.0");
        let pack = resolve_pack(&root, Some("alpha"), "acme-ui", "1.0.0").unwrap();
        let workspace = root.join("workspace");
        let result = install_component(&pack, &workspace, "PackCard").unwrap();
        assert_eq!(result["installed"], true);
        assert_eq!(result["componentDir"], "webxui/components/PackCard");
        assert!(workspace.join("webxui/components/PackCard/component.json").is_file());
        assert!(workspace.join("webxui/components/PackCard/PackCard.svelte").is_file());
        assert!(workspace.join("webxui/components/PackCard/assets/logo.svg").is_file());
        let again = install_component(&pack, &workspace, "PackCard").unwrap_err();
        assert!(again.contains("已存在组件"), "{again}");
        let missing = install_component(&pack, &workspace, "Missing").unwrap_err();
        assert!(missing.contains("没有组件 Missing"), "{missing}");
        let _ = fs::remove_dir_all(&root);
    }
}
