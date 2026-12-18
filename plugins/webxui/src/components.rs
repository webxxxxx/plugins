//! Component sources and imported component packages.
//!
//! Built-in components are plain `.svelte` files under the package's
//! `payload/web/components/` directory. Imported components are directories
//! under `$SVCD_DATA_DIR/components/<Name>/`, created from a `.zip` package:
//!
//! ```text
//! component.json      { format, name, title, description, catalog, entry }
//! <entry>.svelte      the implementation
//! assets/*            optional files referenced as "./assets/x.png"
//! ```
//!
//! Nothing is embedded with `include_str!`: the engine reads these files when
//! it starts, so a plugin update does not throw away imported components, and
//! adding a component does not need a new plugin release.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component as FsComponent, Path, PathBuf};

use serde_json::{json, Map, Value};
use svcd_plugin::{log_warn, Context};

pub const PACKAGE_FORMAT: &str = "webxui-component/1";

const MAX_ARCHIVE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SOURCE_BYTES: usize = 256 * 1024;
const MAX_ASSET_BYTES: usize = 2 * 1024 * 1024;
const MAX_ASSETS_TOTAL_BYTES: usize = 4 * 1024 * 1024;
const MAX_COMPONENT_NAME: usize = 48;

/// Where component sources live: package web tree + per-plugin data dir.
#[derive(Clone, Debug)]
pub struct Paths {
    pub web: PathBuf,
    pub data: PathBuf,
}

impl Paths {
    pub fn components_dir(&self) -> PathBuf {
        self.data.join("components")
    }
}

/// Resolve the two roots from the host environment, falling back to the
/// development tree so `--selftest` and `cargo test` work without a host.
pub fn resolve_paths(context: &Context) -> Result<Paths, String> {
    let web = context
        .plugin_dir()
        .map(|dir| dir.join("payload").join("web"))
        .filter(|dir| dir.is_dir())
        .or_else(exe_web_dir)
        .or_else(dev_web_dir)
        .ok_or_else(|| {
            "找不到组件目录：既没有 SVCD_PLUGIN_DIR/payload/web，也不在开发树里".to_string()
        })?;
    let data = context
        .data_dir()
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("SVCD_DATA_DIR").map(PathBuf::from))
        .unwrap_or_else(dev_data_dir);
    Ok(Paths { web, data })
}

/// `--selftest` runs without a host; prefer the installed layout, then the
/// development tree.
pub fn resolve_paths_for_selftest() -> Result<Paths, String> {
    let web = exe_web_dir()
        .or_else(dev_web_dir)
        .ok_or_else(|| "找不到 payload/web/components；在插件目录里运行或先构建".to_string())?;
    Ok(Paths {
        web,
        data: std::env::var_os("SVCD_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(dev_data_dir),
    })
}

/// `<...>/payload/bin/webxui.exe` -> `<...>/payload/web`
fn exe_web_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let payload = exe.parent()?.parent()?;
    let web = payload.join("web");
    web.is_dir().then_some(web)
}

fn dev_web_dir() -> Option<PathBuf> {
    let web = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("package")
        .join("payload")
        .join("web");
    web.is_dir().then_some(web)
}

fn dev_data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(".dev-data")
}

pub struct Component {
    pub name: String,
    pub title: String,
    pub description: Option<String>,
    pub catalog: Value,
    pub source: String,
    pub imported: bool,
}

pub struct Catalog {
    pub components: Vec<Component>,
}

impl Catalog {
    pub fn sources(&self) -> HashMap<String, String> {
        self.components
            .iter()
            .map(|component| (component.name.clone(), component.source.clone()))
            .collect()
    }

    pub fn builtin_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .components
            .iter()
            .filter(|component| !component.imported)
            .map(|component| component.name.clone())
            .collect();
        names.sort();
        names
    }

    pub fn imported(&self) -> Vec<&Component> {
        let mut imported: Vec<&Component> = self
            .components
            .iter()
            .filter(|component| component.imported)
            .collect();
        imported.sort_by(|left, right| left.name.cmp(&right.name));
        imported
    }

    pub fn get(&self, name: &str) -> Option<&Component> {
        self.components
            .iter()
            .find(|component| component.name == name)
    }

    /// `{ Name: ComponentManifest }` for `WebxuiAot.registerComponents`.
    pub fn imported_manifest(&self) -> String {
        let mut manifest = Map::new();
        for component in self.imported() {
            let mut entry = component.catalog.clone();
            if let Some(object) = entry.as_object_mut() {
                object.insert(
                    "implementation".to_string(),
                    json!({ "web": component.name }),
                );
            }
            manifest.insert(component.name.clone(), entry);
        }
        Value::Object(manifest).to_string()
    }
}

pub fn load(paths: &Paths) -> Result<Catalog, String> {
    let components_dir = paths.web.join("components");
    let mut components = load_builtin(&components_dir)?;
    let builtin: Vec<String> = components.iter().map(|c| c.name.clone()).collect();
    for imported in load_imported(&paths.components_dir(), &builtin) {
        match imported {
            Ok(component) => components.push(component),
            // A broken imported package must not take the whole plugin down;
            // the editor still lists it in `components` only when it loads.
            Err(error) => log_warn!("skip imported component: {error}"),
        }
    }
    Ok(Catalog { components })
}

fn load_builtin(dir: &Path) -> Result<Vec<Component>, String> {
    let entries = fs::read_dir(dir).map_err(|error| format!("read {}: {error}", dir.display()))?;
    let mut components = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path
            .extension()
            .is_none_or(|extension| extension != "svelte")
        {
            continue;
        }
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let source = fs::read_to_string(&path)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        components.push(Component {
            name: name.clone(),
            title: name,
            description: None,
            catalog: json!({ "props": {} }),
            source,
            imported: false,
        });
    }
    components.sort_by(|left, right| left.name.cmp(&right.name));
    if components.is_empty() {
        return Err(format!(
            "{} 里没有 .svelte 组件；包不完整或组件目录被删",
            dir.display()
        ));
    }
    Ok(components)
}

fn load_imported(dir: &Path, builtin: &[String]) -> Vec<Result<Component, String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    let mut loaded = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        loaded.push(load_package_dir(&path, builtin));
    }
    loaded
}

fn load_package_dir(dir: &Path, builtin: &[String]) -> Result<Component, String> {
    let manifest_path = dir.join("component.json");
    let text = fs::read_to_string(&manifest_path)
        .map_err(|error| format!("read {}: {error}", manifest_path.display()))?;
    let manifest: Value = serde_json::from_str(&text)
        .map_err(|error| format!("parse {}: {error}", manifest_path.display()))?;
    let name = validate_manifest(&manifest, builtin)?;
    let entry = manifest
        .get("entry")
        .and_then(Value::as_str)
        .unwrap_or("component.svelte");
    let source_path = dir.join(entry);
    let source = fs::read_to_string(&source_path)
        .map_err(|error| format!("read {}: {error}", source_path.display()))?;
    let assets = read_assets(&dir.join("assets"))?;
    let source = inline_assets(&source, &assets)?;
    validate_source(&source)?;
    Ok(Component {
        title: manifest
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(&name)
            .to_string(),
        description: manifest
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string),
        catalog: manifest
            .get("catalog")
            .cloned()
            .map(ensure_style_prop)
            .ok_or_else(|| format!("{name}: component.json 缺 catalog"))?,
        name,
        source,
        imported: true,
    })
}

/// A parsed zip package, ready to validate/install.
pub struct Package {
    pub name: String,
    pub title: String,
    pub description: Option<String>,
    pub catalog: Value,
    pub source: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Read a `.zip` into memory. Nothing touches the data dir until the caller
/// has validated the source by compiling it.
pub fn extract(bytes: &[u8], builtin: &[String]) -> Result<Package, String> {
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(format!(
            "组件包 {} B 超过 {} B 上限",
            bytes.len(),
            MAX_ARCHIVE_BYTES
        ));
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| format!("不是有效的 zip：{error}"))?;
    let mut files = BTreeMap::new();
    let mut total = 0usize;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|error| format!("读取 zip 条目失败：{error}"))?;
        if file.is_dir() {
            continue;
        }
        let name = safe_member_name(file.name())?;
        if file.size() as usize > MAX_SOURCE_BYTES + MAX_ASSETS_TOTAL_BYTES {
            return Err(format!("{name}: 单个文件过大"));
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|error| format!("读取 {name}: {error}"))?;
        total += data.len();
        if total > MAX_SOURCE_BYTES + MAX_ASSETS_TOTAL_BYTES {
            return Err("组件包解压后超过上限".to_string());
        }
        files.insert(name, data);
    }

    let manifest_bytes = files
        .get("component.json")
        .ok_or_else(|| "组件包缺少根目录 component.json".to_string())?;
    let manifest: Value = serde_json::from_slice(manifest_bytes)
        .map_err(|error| format!("component.json 不是 JSON：{error}"))?;
    let name = validate_manifest(&manifest, builtin)?;
    let entry = manifest
        .get("entry")
        .and_then(Value::as_str)
        .unwrap_or("component.svelte")
        .to_string();
    let source_bytes = files
        .get(&entry)
        .ok_or_else(|| format!("component.json 的 entry 不存在：{entry}"))?;
    if source_bytes.len() > MAX_SOURCE_BYTES {
        return Err(format!("{name}: 入口源码超过 {MAX_SOURCE_BYTES} B"));
    }
    let source =
        std::str::from_utf8(source_bytes).map_err(|_| format!("{name}: 入口源码必须是 UTF-8"))?;
    let assets = collect_assets(&files)?;
    let source = inline_assets(source, &assets)?;
    validate_source(&source)?;
    Ok(Package {
        title: manifest
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(&name)
            .to_string(),
        description: manifest
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string),
        catalog: manifest
            .get("catalog")
            .cloned()
            .map(ensure_style_prop)
            .ok_or_else(|| format!("{name}: component.json 缺 catalog"))?,
        name,
        source,
        files,
    })
}

/// Replace an installed package; the caller reloads the engine afterwards.
pub fn install(paths: &Paths, package: &Package) -> Result<PathBuf, String> {
    let root = paths.components_dir();
    fs::create_dir_all(&root).map_err(|error| format!("create {}: {error}", root.display()))?;
    let target = root.join(&package.name);
    let staging = root.join(format!(".{}.tmp", package.name));
    if staging.exists() {
        fs::remove_dir_all(&staging)
            .map_err(|error| format!("remove {}: {error}", staging.display()))?;
    }
    fs::create_dir_all(&staging)
        .map_err(|error| format!("create {}: {error}", staging.display()))?;
    for (name, bytes) in &package.files {
        let path = staging.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("create {}: {error}", parent.display()))?;
        }
        fs::write(&path, bytes).map_err(|error| format!("write {}: {error}", path.display()))?;
    }
    if target.exists() {
        fs::remove_dir_all(&target)
            .map_err(|error| format!("remove {}: {error}", target.display()))?;
    }
    fs::rename(&staging, &target)
        .map_err(|error| format!("rename {}: {error}", target.display()))?;
    Ok(target)
}

/// 安装一份已校验的组件草稿（AI refine 的 `<components>` 侧栏），不经过 zip。
/// 调用方先做过 `parseComponentDrafts`（名称/归属校验）与 Svelte 编译校验。
pub fn install_draft(paths: &Paths, draft: &Value, builtin: &[String]) -> Result<PathBuf, String> {
    let name = draft
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "组件草稿缺 name".to_string())?
        .to_string();
    let title = draft
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or(&name)
        .to_string();
    let description = draft
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string);
    let source = draft
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("组件 {name} 缺 source"))?
        .to_string();
    let mut catalog = draft
        .get("catalog")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !catalog.get("props").is_some_and(Value::is_object) {
        catalog["props"] = json!({});
    }
    catalog["category"] = json!("ai");
    catalog["origin"] = json!("ai");
    let manifest = json!({
        "format": PACKAGE_FORMAT,
        "name": name,
        "title": title,
        "description": description,
        "catalog": catalog,
        "entry": "component.svelte",
    });
    validate_manifest(&manifest, builtin)?;
    validate_source(&source)?;
    let mut files = BTreeMap::new();
    files.insert(
        "component.json".to_string(),
        serde_json::to_vec_pretty(&manifest)
            .map_err(|error| format!("component.json 序列化失败：{error}"))?,
    );
    files.insert("component.svelte".to_string(), source.as_bytes().to_vec());
    let package = Package {
        name,
        title,
        description,
        catalog: ensure_style_prop(catalog),
        source,
        files,
    };
    install(paths, &package)
}

pub fn remove(paths: &Paths, name: &str) -> Result<(), String> {
    validate_component_name(name)?;
    let target = paths.components_dir().join(name);
    if !target.is_dir() {
        return Err(format!("没有导入组件 {name}"));
    }
    fs::remove_dir_all(&target).map_err(|error| format!("remove {}: {error}", target.display()))
}

fn validate_manifest(manifest: &Value, builtin: &[String]) -> Result<String, String> {
    let format = manifest.get("format").and_then(Value::as_str).unwrap_or("");
    if format != PACKAGE_FORMAT {
        return Err(format!("component.json 的 format 必须是 {PACKAGE_FORMAT}"));
    }
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "component.json 缺 name".to_string())?;
    validate_component_name(name)?;
    if builtin.iter().any(|builtin| builtin == name) {
        return Err(format!("{name} 与内置组件重名，导入会被拒绝"));
    }
    validate_catalog(
        manifest
            .get("catalog")
            .ok_or_else(|| format!("{name}: component.json 缺 catalog"))?,
    )?;
    Ok(name.to_string())
}

fn validate_component_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let first = chars.next().ok_or_else(|| "组件名不能为空".to_string())?;
    if !first.is_ascii_uppercase() {
        return Err("组件名必须大写字母开头（PascalCase）".to_string());
    }
    if name.len() > MAX_COMPONENT_NAME {
        return Err(format!("组件名超过 {MAX_COMPONENT_NAME} 字符"));
    }
    if !name.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err("组件名只能包含 ASCII 字母和数字".to_string());
    }
    Ok(())
}

/// 给导入组件的 catalog 补上通用的 `style`。
///
/// 组件作者只需要声明业务 props；样式是编辑器的跨组件能力，不应该要求每个
/// component.json 重复一遍。适配器会把 style 落到包装层，所以补进 catalog
/// 后编辑器命令、AOT 校验和实际渲染三处口径一致。作者已声明 style 时原样保留。
fn ensure_style_prop(mut catalog: Value) -> Value {
    let Some(object) = catalog.as_object_mut() else {
        return catalog;
    };
    let props = object
        .entry("props".to_string())
        .or_insert_with(|| json!({}));
    let Some(props) = props.as_object_mut() else {
        return catalog;
    };
    props.entry("style".to_string()).or_insert_with(|| {
        json!({
            "type": "json",
            "description": "受控样式子集（颜色/边框/圆角/字号/字重/行高/字距/对齐/透明度/阴影）"
        })
    });
    catalog
}

fn validate_catalog(catalog: &Value) -> Result<(), String> {
    let object = catalog
        .as_object()
        .ok_or_else(|| "catalog 必须是对象".to_string())?;
    let props = object
        .get("props")
        .and_then(Value::as_object)
        .ok_or_else(|| "catalog.props 必须是对象".to_string())?;
    for (name, prop) in props {
        let kind = prop
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("catalog.props.{name} 缺 type"))?;
        if !matches!(kind, "string" | "number" | "boolean" | "enum" | "json") {
            return Err(format!("catalog.props.{name}.type 不合法：{kind}"));
        }
    }
    if let Some(events) = object.get("events") {
        let events = events
            .as_array()
            .ok_or_else(|| "catalog.events 必须是数组".to_string())?;
        for event in events {
            let name = event
                .as_str()
                .ok_or_else(|| "catalog.events 的元素必须是字符串".to_string())?;
            if !is_identifier(name) {
                return Err(format!("catalog.events 的名字不合法：{name}"));
            }
        }
    }
    if let Some(slots) = object.get("slots") {
        let slots = slots
            .as_object()
            .ok_or_else(|| "catalog.slots 必须是对象".to_string())?;
        for (name, kind) in slots {
            if !is_identifier(name) {
                return Err(format!("catalog.slots 的名字不合法：{name}"));
            }
            let kind = kind
                .as_str()
                .ok_or_else(|| format!("catalog.slots.{name} 必须是字符串"))?;
            if !matches!(kind, "child" | "children") {
                return Err(format!(
                    "catalog.slots.{name} 只支持 child/children（tabs/items 面板槽不在 v1）"
                ));
            }
        }
    }
    Ok(())
}

fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(ch) if ch.is_ascii_lowercase() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Imported components may use Svelte and its submodules only. Relative imports
/// would need a bundler, and other bare specifiers are not on the plugin's
/// runtime map.
///
/// This scans statements rather than lines: a component may keep `<script>` and
/// an import on one line, and `import "./x"` has no `from` clause.
fn validate_source(source: &str) -> Result<(), String> {
    for keyword in ["import", "export"] {
        let mut rest = source;
        while let Some(index) = rest.find(keyword) {
            let before = rest[..index].chars().next_back();
            let after = &rest[index + keyword.len()..];
            let boundary = before.is_none_or(|ch| !ch.is_alphanumeric() && ch != '_' && ch != '$');
            if !boundary || !after.starts_with(char::is_whitespace) {
                rest = after;
                continue;
            }
            let end = after.find([';', '\n', '\r']).unwrap_or(after.len());
            let statement = &after[..end];
            if keyword == "export" && !statement.contains(" from ") {
                rest = &after[end..];
                continue;
            }
            if let Some(specifier) = statement_specifier(statement) {
                check_specifier(specifier)?;
            }
            rest = &after[end..];
        }
    }
    Ok(())
}

fn statement_specifier(statement: &str) -> Option<&str> {
    if let Some(from) = statement.rfind(" from ") {
        return quoted(&statement[from + 6..]);
    }
    quoted(statement)
}

fn quoted(value: &str) -> Option<&str> {
    let value = value.trim_start();
    let quote = value.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let rest = &value[1..];
    let end = rest.find(quote)?;
    Some(&rest[..end])
}

fn check_specifier(specifier: &str) -> Result<(), String> {
    if specifier == "svelte" || specifier.starts_with("svelte/") {
        return Ok(());
    }
    Err(format!(
        "不支持 import {specifier}：导入组件只能用 svelte/svelte/*；需要别的依赖请预先打包"
    ))
}

fn safe_member_name(name: &str) -> Result<String, String> {
    let path = Path::new(name);
    if path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, FsComponent::ParentDir))
        || name.contains('\\')
        || name.is_empty()
    {
        return Err(format!("zip 里的路径不安全：{name}"));
    }
    Ok(path
        .components()
        .filter_map(|component| match component {
            FsComponent::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/"))
}

fn collect_assets(files: &BTreeMap<String, Vec<u8>>) -> Result<HashMap<String, String>, String> {
    let mut assets = HashMap::new();
    let mut total = 0usize;
    for (name, bytes) in files {
        if !name.starts_with("assets/") {
            continue;
        }
        if bytes.len() > MAX_ASSET_BYTES {
            return Err(format!("{name}: 资源超过 {MAX_ASSET_BYTES} B"));
        }
        total += bytes.len();
        if total > MAX_ASSETS_TOTAL_BYTES {
            return Err(format!("资源总大小超过 {MAX_ASSETS_TOTAL_BYTES} B"));
        }
        assets.insert(name.clone(), data_uri(name, bytes));
    }
    Ok(assets)
}

fn read_assets(dir: &Path) -> Result<HashMap<String, String>, String> {
    let mut assets = HashMap::new();
    if !dir.is_dir() {
        return Ok(assets);
    }
    for entry in fs::read_dir(dir)
        .map_err(|error| format!("read {}: {error}", dir.display()))?
        .filter_map(Result::ok)
    {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let bytes = fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
        let file_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        assets.insert(format!("assets/{file_name}"), data_uri(&file_name, &bytes));
    }
    Ok(assets)
}

fn data_uri(name: &str, bytes: &[u8]) -> String {
    let mime = match Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "css" => "text/css",
        _ => "application/octet-stream",
    };
    format!("data:{mime};base64,{}", base64(bytes))
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(first >> 2) as usize] as char);
        out.push(TABLE[(((first & 0b11) << 4) | (second >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((second & 0b1111) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(third & 0b111111) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Replace `"./assets/x.png"` references in the component source with data
/// URIs, so a component never needs a URL the plugin cannot serve.
fn inline_assets(source: &str, assets: &HashMap<String, String>) -> Result<String, String> {
    let mut out = source.to_string();
    let mut names: Vec<&String> = assets.keys().collect();
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    for name in names {
        let uri = &assets[name];
        for pattern in [
            format!("\"./{name}\""),
            format!("'./{name}'"),
            format!("url(./{name})"),
            format!("url(\"./{name}\")"),
            format!("url('./{name}')"),
            format!("url(/{name})"),
        ] {
            out = out.replace(&pattern, uri);
        }
    }
    if out.contains("./assets/") {
        return Err(
            "组件源码里还有未内联的 ./assets/ 引用；只支持字符串字面量或 CSS url() 形式"
                .to_string(),
        );
    }
    Ok(out)
}

/// Adapter source generated from the catalog slots. The editor replaces
/// `__IMPL__` with the compiled implementation's blob URL before importing.
///
/// 导入组件的实现不保证把 `data-a2ui-*` 转发到自己的根元素，所以适配器把地址
/// 属性挂在 wrapper 上：没有样式时 wrapper 是 `display: contents`，画布靠子元素
/// 并集量尺寸；有样式时 wrapper 变成 inline-block 盒子，背景/边框/圆角才有
/// 可绘制的矩形，文本类样式再继承给实现。`style` 不再转发给实现，避免不支持
/// 它的组件把对象摊成 DOM 属性。
pub fn adapter_source(_name: &str, catalog: &Value) -> String {
    let slots = catalog
        .get("slots")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut snippets = String::new();
    let mut children = String::new();
    for slot in slots.keys() {
        match slot.as_str() {
            "child" | "children" => {
                children.push_str(&format!(
                    "  {{#if view.slots.{slot}}}<Slot content={{view.slots.{slot}}} />{{/if}}\n"
                ));
            }
            _ => {
                snippets.push_str(&format!(
                    "  {{#snippet {slot}()}}<Slot content={{view.slots.{slot}}} />{{/snippet}}\n"
                ));
            }
        }
    }
    let uses_slot = !children.is_empty() || !snippets.is_empty();
    let slot_import = if uses_slot {
        "  import { Slot } from \"svelte-a2ui\";\n"
    } else {
        ""
    };
    let head = format!(
        "<script>\n{slot_import}  import {{ adapterView, applyChildStyle }} from \"webxui/runtime\";\n  import Implementation from \"__IMPL__\";\n  const input = $props();\n  const view = $derived(adapterView(input));\n</script>\n\n"
    );
    if snippets.is_empty() && children.is_empty() {
        return format!(
            "{head}<div style={{view.rootStyle ?? \"display: contents\"}} use:applyChildStyle={{view.props.style}} {{...view.attributes}}><Implementation {{...view.props}} style={{undefined}} /></div>\n"
        );
    }
    format!(
        "{head}<div style={{view.rootStyle ?? \"display: contents\"}} use:applyChildStyle={{view.props.style}} {{...view.attributes}}><Implementation {{...view.props}} style={{undefined}}>\n{children}{snippets}</Implementation></div>\n"
    )
}

/// `{ Name, title }` for the workbench/editor list.
pub fn summary(component: &Component) -> Value {
    json!({
        "name": component.name,
        "title": component.title,
        "description": component.description,
        "catalog": component.catalog,
        "imported": component.imported,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn builtin() -> Vec<String> {
        vec!["Button".to_string(), "Text".to_string()]
    }

    #[test]
    fn names_are_pascal_case_and_do_not_shadow_builtins() {
        assert!(validate_component_name("StatusPill").is_ok());
        assert!(validate_component_name("statusPill").is_err());
        assert!(validate_component_name("Status-Pill").is_err());
        assert!(validate_component_name("Button").is_ok());
        let manifest = json!({
            "format": PACKAGE_FORMAT,
            "name": "Button",
            "catalog": { "props": {} }
        });
        assert!(validate_manifest(&manifest, &builtin()).is_err());
    }

    #[test]
    fn source_may_only_import_svelte() {
        assert!(validate_source("<script>import { onMount } from \"svelte\";</script>").is_ok());
        assert!(validate_source("<script>import \"./helper\";</script>").is_err());
        assert!(validate_source("<script>import x from \"lodash\";</script>").is_err());
        assert!(
            validate_source("<script>import { Slot } from \"svelte-a2ui\";</script>").is_err(),
            "the adapter, not the implementation, owns svelte-a2ui"
        );
    }

    #[test]
    fn imported_catalog_gets_a_universal_style_prop() {
        let catalog = ensure_style_prop(json!({
            "props": { "label": { "type": "string" } }
        }));
        assert_eq!(catalog["props"]["style"]["type"], "json");
        assert_eq!(catalog["props"]["label"]["type"], "string");

        let declared = ensure_style_prop(json!({
            "props": { "style": { "type": "json", "description": "作者自定义" } }
        }));
        assert_eq!(declared["props"]["style"]["description"], "作者自定义");
    }

    #[test]
    fn adapter_renders_declared_slots() {
        let catalog =
            json!({ "props": {}, "slots": { "children": "children", "trigger": "child" } });
        let source = adapter_source("Panel", &catalog);
        assert!(source.contains("view.slots.children"));
        assert!(source.contains("{#snippet trigger()}"));
        assert!(source.contains("import { Slot } from \"svelte-a2ui\""));
        assert!(source.contains("__IMPL__"));
        assert!(source.contains("view.rootStyle"));
        assert!(source.contains("style={undefined}"));
        assert!(source.contains("applyChildStyle"));
    }

    #[test]
    fn assets_are_inlined_and_unknown_ones_fail() {
        let mut assets = HashMap::new();
        assets.insert(
            "assets/icon.svg".to_string(),
            "data:image/svg+xml;base64,AAAA".to_string(),
        );
        let source = "<img src=\"./assets/icon.svg\" />";
        assert!(inline_assets(source, &assets)
            .unwrap()
            .contains("data:image/svg"));
        assert!(inline_assets("<img src=\"./assets/missing.png\" />", &assets).is_err());
    }

    #[test]
    fn extracts_the_sample_zip_and_inlines_its_assets() {
        let bytes = fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/samples/status-pill.zip"
        ))
        .expect("sample zip");
        let package = extract(&bytes, &builtin()).expect("extract");
        assert_eq!(package.name, "StatusPill");
        assert!(package.source.contains("data:image/svg+xml;base64,"));
        assert!(package.files.contains_key("StatusPill.svelte"));
        assert!(package.files.contains_key("assets/star.svg"));
        assert!(!package.files.contains_key("../escape"));
    }

    #[test]
    fn base64_matches_reference_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
