//! PC UI Pack 只读发现：从宿主安装根目录读取已启用插件的 `uiPacks`。
//!
//! 宿主当前没有 UI Pack 查询能力；WebXUI 插件读取同一插件根里的已安装 manifest，
//! 按 pack id 保留最新版本。编译仍在本插件的 QuickJS worker 中完成。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde_json::{json, Map, Value};

const SOURCE_EXTENSIONS: [&str; 4] = ["ts", "js", "svelte", "css"];
const MAX_SOURCE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SOURCE_FILES: usize = 4096;
const COMPILE_CACHE_LIMIT: usize = 8;
const COMPILE_CACHE_VERSION: &str = "ui-pack-compile/1";

#[derive(Clone)]
pub struct InstalledPack {
    pub plugin_id: String,
    pub manifest: Value,
    pub root: PathBuf,
    pub pack_id: String,
    pub pack_version: String,
}

/// WebXUI 插件目录是 `<plugins_root>/<plugin-id>`；宿主通过 SVCD_PLUGIN_DIR 注入。
pub fn plugins_root_from_env() -> Option<PathBuf> {
    let plugin_dir = std::env::var_os("SVCD_PLUGIN_DIR")?;
    PathBuf::from(plugin_dir).parent().map(Path::to_path_buf)
}

/// 扫所有已启用插件里的 UI Pack（不按 id 去重；编译定位用）。
pub fn scan_all(plugins_root: &Path) -> Vec<InstalledPack> {
    let Ok(entries) = fs::read_dir(plugins_root) else {
        return Vec::new();
    };
    let mut packs = Vec::new();
    for entry in entries.flatten() {
        let plugin_root = entry.path();
        if !plugin_root.is_dir() || !plugin_root.join("enabled").is_file() {
            continue;
        }
        let Some(plugin_id) = plugin_root.file_name().and_then(|name| name.to_str()) else {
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
            let Some(pack_manifest_path) = safe_join(&version_dir, reference) else {
                continue;
            };
            let Some(manifest) = read_json(&pack_manifest_path) else {
                continue;
            };
            let Some(pack_id) = manifest.get("id").and_then(Value::as_str).map(str::to_string) else {
                continue;
            };
            let Some(pack_version) = manifest
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            let Some(root) = pack_manifest_path.parent() else {
                continue;
            };
            packs.push(InstalledPack {
                plugin_id: plugin_id.to_string(),
                manifest,
                root: root.to_path_buf(),
                pack_id,
                pack_version,
            });
        }
    }
    packs
}

/// 当前生效的已安装 pack：同一 id 只留最高版本，空占位 pack（例如生产
/// agent 里尚未带组件的 agent-ui）不参与组件列表；需要按身份编译时仍走 find_pack。
pub fn active(plugins_root: &Path) -> Vec<InstalledPack> {
    let mut packs = dedupe(scan_all(plugins_root));
    packs.retain(|pack| component_count(&pack.manifest) > 0);
    packs.sort_by(|left, right| {
        left.pack_id
            .cmp(&right.pack_id)
            .then_with(|| left.plugin_id.cmp(&right.plugin_id))
    });
    packs
}

/// 编辑器索引：同一 pack id 只保留最新版本（生产 agent 与 agent-test 可同时安装）。
pub fn index(plugins_root: &Path) -> Value {
    let packs = active(plugins_root);
    let mut revision = Fnv::new();
    for pack in &packs {
        revision.feed(pack.plugin_id.as_bytes());
        revision.feed(&[0]);
        revision.feed(pack.pack_id.as_bytes());
        revision.feed(&[0]);
        revision.feed(pack.pack_version.as_bytes());
        revision.feed(&[0]);
        revision.feed(pack.manifest.to_string().as_bytes());
        revision.feed(&[0]);
        feed_tree_signature(&mut revision, &pack.root);
    }
    let entries: Vec<Value> = packs
        .iter()
        .map(|pack| json!({ "pluginId": pack.plugin_id, "manifest": pack.manifest }))
        .collect();
    json!({ "revision": revision.hex(), "packs": entries })
}

/// 按 pluginId / id / version 定位当前安装的 pack。
pub fn find_pack(
    plugins_root: &Path,
    plugin_id: Option<&str>,
    pack_id: &str,
    pack_version: &str,
) -> Option<InstalledPack> {
    let mut candidates: Vec<InstalledPack> = scan_all(plugins_root)
        .into_iter()
        .filter(|pack| {
            pack.pack_id == pack_id
                && pack.pack_version == pack_version
                && plugin_id.is_none_or(|wanted| wanted == pack.plugin_id)
        })
        .collect();
    candidates.sort_by(|left, right| left.plugin_id.cmp(&right.plugin_id));
    candidates.into_iter().next()
}

/// 编译缓存键：pack 身份、manifest、全部源码内容和 runtimeBase 共同决定。
/// runtimeBase 带插件 UI token，换 token 后不能复用旧的编译结果。
pub fn compile_cache_key(
    plugin_id: &str,
    manifest: &Value,
    files: &Value,
    runtime_base: &str,
) -> String {
    let mut hash = Fnv::new();
    hash.feed(COMPILE_CACHE_VERSION.as_bytes());
    hash.feed(&[0]);
    hash.feed(plugin_id.as_bytes());
    hash.feed(&[0]);
    hash.feed(manifest.to_string().as_bytes());
    hash.feed(&[0]);
    hash.feed(files.to_string().as_bytes());
    hash.feed(&[0]);
    hash.feed(runtime_base.as_bytes());
    format!("{}:{}", plugin_id, hash.hex())
}

pub fn cache_get(key: &str) -> Option<String> {
    compile_cache().lock().ok()?.get(key).cloned()
}

pub fn cache_put(key: String, value: String) {
    let Ok(mut cache) = compile_cache().lock() else {
        return;
    };
    if cache.len() >= COMPILE_CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, value);
}

fn compile_cache() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 读取 pack 根目录下编译需要的源码文件（ts/js/svelte/css），返回 path → text。
pub fn read_sources(root: &Path) -> Result<Value, String> {
    let mut files = Map::new();
    let mut total = 0u64;
    read_sources_inner(root, root, &mut files, &mut total, 0)?;
    Ok(Value::Object(files))
}

fn read_sources_inner(
    root: &Path,
    dir: &Path,
    files: &mut Map<String, Value>,
    total: &mut u64,
    depth: usize,
) -> Result<(), String> {
    if depth > 24 {
        return Err("UI Pack 目录嵌套过深".to_string());
    }
    let entries = fs::read_dir(dir).map_err(|error| format!("读取 {}: {error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取 {}: {error}", dir.display()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("读取 {}: {error}", entry.path().display()))?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            read_sources_inner(root, &path, files, total, depth + 1)?;
            continue;
        }
        if !file_type.is_file() || !is_source_path(&path) {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|_| format!("UI Pack 路径越界：{}", path.display()))?
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if files.len() >= MAX_SOURCE_FILES {
            return Err(format!("UI Pack 源码文件超过 {MAX_SOURCE_FILES} 个"));
        }
        let metadata = fs::metadata(&path).map_err(|error| format!("读取 {}: {error}", path.display()))?;
        *total = total.saturating_add(metadata.len());
        if *total > MAX_SOURCE_BYTES {
            return Err("UI Pack 源码总量超过 32 MiB".to_string());
        }
        let bytes = fs::read(&path).map_err(|error| format!("读取 {}: {error}", path.display()))?;
        let text = String::from_utf8(bytes).map_err(|_| format!("UI Pack 源码不是 UTF-8：{relative}"))?;
        files.insert(relative, Value::String(text));
    }
    Ok(())
}

fn is_source_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| SOURCE_EXTENSIONS.contains(&extension))
}

fn dedupe(packs: Vec<InstalledPack>) -> Vec<InstalledPack> {
    let mut by_id: HashMap<String, InstalledPack> = HashMap::new();
    for pack in packs {
        match by_id.get(&pack.pack_id) {
            Some(existing) if is_better(&pack, existing) => {
                by_id.insert(pack.pack_id.clone(), pack);
            }
            Some(_) => {}
            None => {
                by_id.insert(pack.pack_id.clone(), pack);
            }
        }
    }
    by_id.into_values().collect()
}

fn is_better(candidate: &InstalledPack, current: &InstalledPack) -> bool {
    compare_versions(&candidate.pack_version, &current.pack_version)
        .then_with(|| component_count(&candidate.manifest).cmp(&component_count(&current.manifest)))
        .then_with(|| candidate.plugin_id.cmp(&current.plugin_id))
        == Ordering::Greater
}

fn component_count(manifest: &Value) -> usize {
    manifest
        .get("catalog")
        .and_then(|catalog| catalog.get("components"))
        .and_then(Value::as_object)
        .map_or(0, Map::len)
}

fn compare_versions(left: &str, right: &str) -> Ordering {
    let mut left_parts = left.split('.');
    let mut right_parts = right.split('.');
    loop {
        match (left_parts.next(), right_parts.next()) {
            (Some(left_part), Some(right_part)) => {
                let ordering = match (left_part.parse::<u64>(), right_part.parse::<u64>()) {
                    (Ok(left_num), Ok(right_num)) => left_num.cmp(&right_num),
                    _ => left_part.cmp(right_part),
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

fn read_json(path: &Path) -> Option<Value> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

fn safe_join(base: &Path, relative: &str) -> Option<PathBuf> {
    let relative = relative.replace('\\', "/");
    if relative.is_empty() || relative.starts_with('/') || relative.contains(':') {
        return None;
    }
    let mut path = base.to_path_buf();
    for part in relative.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

fn feed_tree_signature(hash: &mut Fnv, root: &Path) {
    let mut files = Vec::new();
    collect_source_paths(root, root, &mut files);
    files.sort();
    for (relative, path) in files {
        hash.feed(relative.as_bytes());
        hash.feed(&[0]);
        if let Ok(metadata) = fs::metadata(&path) {
            hash.feed(&metadata.len().to_le_bytes());
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |duration| duration.as_nanos());
            hash.feed(&modified.to_le_bytes());
        }
    }
}

fn collect_source_paths(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_source_paths(root, &path, files);
            continue;
        }
        if !file_type.is_file() || !is_source_path(&path) {
            continue;
        }
        if let Ok(relative) = path.strip_prefix(root) {
            files.push((
                relative
                    .components()
                    .map(|component| component.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/"),
                path,
            ));
        }
    }
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }
    fn feed(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
    fn hex(&self) -> String {
        format!("{:016x}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "webxui-ui-packs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&path).expect("temp root");
        path
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, content).expect("write");
    }

    fn install_pack(root: &Path, plugin: &str, version: &str, pack_id: &str, pack_version: &str, enabled: bool) -> PathBuf {
        let plugin_root = root.join(plugin);
        let version_root = plugin_root.join(version);
        write_file(&plugin_root.join("current"), version);
        if enabled {
            write_file(&plugin_root.join("enabled"), "");
        }
        write_file(
            &version_root.join("manifest.json"),
            &json!({
                "schema": 1,
                "id": plugin,
                "version": version,
                "uiPacks": ["payload/web/pack/manifest.json"],
                "capabilities": []
            })
            .to_string(),
        );
        let pack_root = version_root.join("payload/web/pack");
        write_file(
            &pack_root.join("manifest.json"),
            &json!({
                "format": "webxui-ui-pack/1",
                "id": pack_id,
                "version": pack_version,
                "catalog": { "components": {
                    "Card": {
                        "props": {},
                        "implementation": { "web": "Card" }
                    }
                } },
                "platforms": { "web": { "modules": {}, "entry": "entry.ts" } }
            })
            .to_string(),
        );
        write_file(&pack_root.join("entry.ts"), "export const ready: boolean = true;\n");
        write_file(&pack_root.join("Card.svelte"), "<div>card</div>\n");
        write_file(&pack_root.join("asset.png"), "not source");
        pack_root
    }

    #[test]
    fn discovers_enabled_packs_and_keeps_latest_version() {
        let root = temp_root();
        install_pack(&root, "alpha", "1.0.0", "agent-ui", "0.1.0", true);
        let beta_pack = install_pack(&root, "beta", "1.0.0", "agent-ui", "0.2.0", true);
        install_pack(&root, "gamma", "1.0.0", "agent-ui", "9.0.0", false);

        let index = index(&root);
        let packs = index["packs"].as_array().expect("packs array");
        assert_eq!(packs.len(), 1, "only enabled plugins and one version per pack id");
        assert_eq!(packs[0]["pluginId"], "beta");
        assert_eq!(packs[0]["manifest"]["version"], "0.2.0");
        assert!(!index["revision"].as_str().unwrap_or("").is_empty());

        let sources = read_sources(&beta_pack).expect("sources");
        assert!(sources.get("entry.ts").is_some());
        assert!(sources.get("Card.svelte").is_some());
        assert!(sources.get("asset.png").is_none());

        let alpha = find_pack(&root, Some("alpha"), "agent-ui", "0.1.0").expect("alpha pack");
        assert_eq!(alpha.plugin_id, "alpha");
        assert!(find_pack(&root, Some("alpha"), "agent-ui", "0.2.0").is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_pack_is_not_listed_in_the_palette_index() {
        let root = temp_root();
        let pack = install_pack(&root, "agent", "0.41.114", "agent-ui", "0.1.0", true);
        write_file(
            &pack.join("manifest.json"),
            &json!({
                "format": "webxui-ui-pack/1",
                "id": "agent-ui",
                "version": "0.1.0",
                "catalog": { "components": {} },
                "platforms": { "web": { "modules": {}, "entry": "entry.ts" } }
            })
            .to_string(),
        );

        let index = index(&root);
        assert!(index["packs"].as_array().is_some_and(Vec::is_empty));
        assert!(find_pack(&root, Some("agent"), "agent-ui", "0.1.0").is_some());

        let _ = fs::remove_dir_all(&root);
    }
}
