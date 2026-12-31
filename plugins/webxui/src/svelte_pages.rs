//! Svelte 页面/组件源码读写能力（ADR-0075）。
//!
//! 编辑器与 AI 的共同页面源是 `<workspace>/webxui/pages/*.svelte` 与
//! `<workspace>/webxui/components/*.svelte`。本模块只负责安全的文件读写、
//! 列表与乐观锁 hash；Svelte AST/锚点/布局规则由编辑器内核（源码仓
//! `src/svelte-editor/`）与后续 Node 校验服务执行，不在这里重新实现。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::components::Paths;

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub(crate) fn content_hash(source: &str) -> String {
    format!("{:016x}", fnv1a(source.as_bytes()))
}

pub(crate) fn object<'a>(arguments: &'a Value, capability: &str) -> Result<&'a serde_json::Map<String, Value>, String> {
    arguments
        .as_object()
        .ok_or_else(|| format!("{capability} 需要 arguments 对象"))
}

pub(crate) fn workspace_path(object: &serde_json::Map<String, Value>) -> Result<PathBuf, String> {
    let raw = object
        .get("workspace")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "需要 workspace（绝对路径）".to_string())?;
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err("workspace 必须是绝对路径".to_string());
    }
    if path.parent().is_none() || path.file_name().is_none() {
        return Err("workspace 不能是磁盘或文件系统根目录".to_string());
    }
    Ok(path)
}

#[derive(Clone, Copy)]
enum Kind {
    Page,
    Component,
}

impl Kind {
    fn parse(value: Option<&Value>) -> Result<Self, String> {
        match value.and_then(Value::as_str).unwrap_or("page") {
            "page" => Ok(Self::Page),
            "component" => Ok(Self::Component),
            other => Err(format!("kind 必须是 page 或 component，收到 {other}")),
        }
    }

    fn dir(self) -> &'static str {
        match self {
            Self::Page => "pages",
            Self::Component => "components",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Component => "component",
        }
    }
}

pub(crate) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') {
        return false;
    }
    !name.contains("..") && name.len() <= 96
}

fn require_name(object: &serde_json::Map<String, Value>) -> Result<String, String> {
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "需要非空 name".to_string())?;
    if !valid_name(name) {
        return Err("name 只能包含字母/数字/连字符/下划线，不能包含路径分隔符或 ..".to_string());
    }
    Ok(name.to_string())
}

fn file_path(workspace: &Path, kind: Kind, name: &str) -> PathBuf {
    workspace
        .join("webxui")
        .join(kind.dir())
        .join(format!("{name}.svelte"))
}

fn prototype_skipping_complex_workspace(workspace: &Path) -> bool {
    let path = workspace.join(".workbench").join("project.json");
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let Ok(meta) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    meta.get("kind").and_then(Value::as_str) == Some("complex")
        && (meta.get("headless").and_then(Value::as_bool) == Some(true)
            || meta.get("self_hosted_ui").and_then(Value::as_bool) == Some(true))
}

fn relative_path(kind: Kind, name: &str) -> String {
    format!("webxui/{}/{name}.svelte", kind.dir())
}

/// 简单项目新建页面的初始源码：节点都带 `data-wx-id`，经典 PageCodec 可直接编辑。
/// 不使用 Tailwind 工具类（简单项目不要求 Tailwind/脚手架），用内联样式表达初始布局。
pub(crate) fn new_page_source(title: &str) -> String {
    format!(
        "<script lang=\"ts\">\n</script>\n\n<main data-wx-id=\"root\" style=\"padding: 24px\">\n  <h1 data-wx-id=\"title\" style=\"font-size: 24px; font-weight: 700\">{title}</h1>\n</main>\n"
    )
}

/// 只识别旧版自动生成的空页面模板；用户改过或标题含特殊字符时返回 None，不做改写。
fn migrate_legacy_page_source(source: &str) -> Option<String> {
    const PREFIX: &str = "<script lang=\"ts\">\n</script>\n\n<main data-wx-id=\"root\" class=\"p-6\">\n  <h1 class=\"text-2xl font-bold\">";
    const SUFFIX: &str = "</h1>\n</main>\n";
    let title = source.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    if title.contains('\n') || title.contains('<') || title.contains('>') {
        return None;
    }
    Some(new_page_source(title))
}

fn read_source(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!("文件不存在：{}", path.display())
        } else {
            format!("读取 {} 失败：{error}", path.display())
        }
    })
}

pub(crate) fn atomic_write(path: &Path, source: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let temp = path.with_extension(format!("svelte.tmp-{}-{stamp}", std::process::id()));
    fs::write(&temp, source).map_err(|error| format!("写入 {} 失败：{error}", temp.display()))?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!("替换 {} 失败：{error}", path.display()));
    }
    Ok(())
}

fn list_kind(workspace: &Path, kind: Kind) -> Result<Vec<Value>, String> {
    let dir = workspace.join("webxui").join(kind.dir());
    let read = match fs::read_dir(&dir) {
        Ok(read) => read,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取 {} 失败：{error}", dir.display())),
    };
    let mut names: Vec<(String, PathBuf)> = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("svelte") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !valid_name(name) {
            continue;
        }
        names.push((name.to_string(), path));
    }
    names.sort_by(|left, right| left.0.cmp(&right.0));
    let mut rows = Vec::new();
    for (name, path) in names {
        let source = fs::read_to_string(&path)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        rows.push(json!({
            "kind": kind.label(),
            "name": name,
            "path": relative_path(kind, &name),
            "hash": content_hash(&source),
        }));
    }
    Ok(rows)
}

/// 从页面源码的 `let [__wxData] = $state({...})` 数据声明里读/改 dataModel.title。
fn data_model_span(source: &str) -> Result<(usize, usize, Value), String> {
    let marker = ["let __wxData = $state(", "let data = $state("]
        .iter()
        .find_map(|needle| source.find(needle).map(|index| (needle, index)))
        .ok_or_else(|| "页面没有 PageCodec 数据声明，无法读写 dataModel.title".to_string())?;
    let open = source[marker.1..]
        .find('{')
        .map(|offset| marker.1 + offset)
        .ok_or_else(|| "页面数据声明不是 JSON 对象".to_string())?;
    let mut stream = serde_json::Deserializer::from_str(&source[open..]).into_iter::<Value>();
    let value = stream
        .next()
        .ok_or_else(|| "页面数据声明不是合法 JSON".to_string())?
        .map_err(|error| format!("页面数据声明 JSON 解析失败：{error}"))?;
    if !value.is_object() {
        return Err("页面数据声明必须是 JSON 对象".to_string());
    }
    let end = open + stream.byte_offset();
    Ok((open, end, value))
}

pub fn page_title_from_source(source: &str) -> Option<String> {
    let (_, _, value) = data_model_span(source).ok()?;
    let title = value.get("title")?.as_str()?.trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_string())
    }
}

fn set_source_title(source: &str, title: Option<&str>) -> Result<String, String> {
    let (start, end, mut value) = data_model_span(source)?;
    let Some(object) = value.as_object_mut() else {
        return Err("页面数据声明必须是 JSON 对象".to_string());
    };
    match title.map(str::trim).filter(|value| !value.is_empty()) {
        Some(title) => {
            object.insert("title".to_string(), json!(title));
        }
        None => {
            object.remove("title");
        }
    }
    let serialized = serde_json::to_string(&value).map_err(|error| error.to_string())?;
    let mut next = String::with_capacity(source.len() + 32);
    next.push_str(&source[..start]);
    next.push_str(&serialized);
    next.push_str(&source[end..]);
    Ok(next)
}

/// 首页项目树重命名页面：改 dataModel.title，必要时重命名 .svelte 文件。
pub fn rename_page(arguments: &Value, paths: &Paths) -> Result<Value, String> {
    let object = object(arguments, "svelte_page_rename")?;
    let project_id = object
        .get("project_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "svelte_page_rename 需要 project_id".to_string())?;
    let workspace = crate::workbench::project_workspace(paths, project_id)?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "svelte_page_rename 需要 name".to_string())?;
    let next_name = object
        .get("next_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "svelte_page_rename 需要 next_name".to_string())?;
    if !valid_name(name) || !valid_name(next_name) {
        return Err("页面名只能包含字母/数字/连字符/下划线，不能包含路径分隔符或 ..".to_string());
    }
    let title = object.get("title").and_then(Value::as_str);
    let old_path = file_path(&workspace, Kind::Page, name);
    let new_path = file_path(&workspace, Kind::Page, next_name);
    let source = read_source(&old_path)?;
    let updated = set_source_title(&source, title)?;
    if name != next_name && new_path.exists() {
        return Err(format!("页面 {next_name} 已存在"));
    }
    if updated != source || name != next_name {
        atomic_write(&new_path, &updated)?;
        if name != next_name {
            fs::remove_file(&old_path)
                .map_err(|error| format!("删除旧页面 {name} 失败：{error}"))?;
        }
    }
    Ok(json!({
        "project_id": project_id,
        "name": next_name,
        "title": page_title_from_source(&updated).unwrap_or_else(|| next_name.to_string()),
        "path": relative_path(Kind::Page, next_name),
        "hash": content_hash(&updated),
    }))
}

pub fn list(arguments: &Value) -> Result<Value, String> {
    let object = object(arguments, "svelte_files_list")?;
    let workspace = workspace_path(object)?;
    Ok(json!({
        "workspace": workspace.to_string_lossy(),
        "pages": list_kind(&workspace, Kind::Page)?,
        "components": list_kind(&workspace, Kind::Component)?,
    }))
}

pub fn read(arguments: &Value) -> Result<Value, String> {
    let object = object(arguments, "svelte_file_read")?;
    let workspace = workspace_path(object)?;
    let kind = Kind::parse(object.get("kind"))?;
    let name = require_name(object)?;
    let path = file_path(&workspace, kind, &name);
    let mut source = read_source(&path)?;
    if matches!(kind, Kind::Page) {
        if let Some(migrated) = migrate_legacy_page_source(&source) {
            atomic_write(&path, &migrated)?;
            source = migrated;
        }
    }
    Ok(json!({
        "kind": kind.label(),
        "name": name,
        "path": relative_path(kind, &name),
        "source": source,
        "hash": content_hash(&source),
    }))
}

pub fn write(arguments: &Value) -> Result<Value, String> {
    let object = object(arguments, "svelte_file_write")?;
    let workspace = workspace_path(object)?;
    let kind = Kind::parse(object.get("kind"))?;
    let name = require_name(object)?;
    let source = object
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| "需要 source 字符串".to_string())?;
    let path = file_path(&workspace, kind, &name);
    if matches!(kind, Kind::Page) && prototype_skipping_complex_workspace(&workspace) {
        return Err(format!(
            "无页面应用（headless）或自带 UI 项目不创建或修改页面：{}；如项目已改为有 Svelte 页面，请刷新项目元数据后重试",
            relative_path(kind, &name)
        ));
    }
    if let Some(expected) = object
        .get("base_hash")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        let current = match fs::read_to_string(&path) {
            Ok(source) => Some(content_hash(&source)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("读取 {} 失败：{error}", path.display())),
        };
        match current {
            Some(actual) if actual == expected => {}
            Some(actual) => {
                return Err(format!(
                    "hash_conflict expected={expected} actual={actual} path={}",
                    relative_path(kind, &name)
                ));
            }
            None => {
                return Err(format!(
                    "hash_conflict expected={expected} actual=missing path={}",
                    relative_path(kind, &name)
                ));
            }
        }
    }
    atomic_write(&path, source)?;
    Ok(json!({
        "written": true,
        "kind": kind.label(),
        "name": name,
        "path": relative_path(kind, &name),
        "hash": content_hash(source),
    }))
}

/// 删除页面/组件源文件；带 base_hash 时按乐观锁校验当前内容。
pub fn delete(arguments: &Value) -> Result<Value, String> {
    let object = object(arguments, "svelte_file_delete")?;
    let workspace = workspace_path(object)?;
    let kind = Kind::parse(object.get("kind"))?;
    let name = require_name(object)?;
    let path = file_path(&workspace, kind, &name);
    if let Some(expected) = object
        .get("base_hash")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        let source = match fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("文件不存在：{}", path.display()));
            }
            Err(error) => return Err(format!("读取 {} 失败：{error}", path.display())),
        };
        let actual = content_hash(&source);
        if actual != expected {
            return Err(format!(
                "hash_conflict expected={expected} actual={actual} path={}",
                relative_path(kind, &name)
            ));
        }
    }
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("文件不存在：{}", path.display()));
        }
        Err(error) => return Err(format!("删除 {} 失败：{error}", path.display())),
    }
    Ok(json!({
        "deleted": true,
        "kind": kind.label(),
        "name": name,
        "path": relative_path(kind, &name),
    }))
}

fn has_node_tool(dir: &Path) -> bool {
    ["node.exe", "node"].iter().any(|name| dir.join(name).is_file())
}

fn has_pnpm_tool(dir: &Path) -> bool {
    ["pnpm.cmd", "pnpm.exe", "pnpm.bat", "pnpm"]
        .iter()
        .any(|name| dir.join(name).is_file())
}

/// 当前进程是否能发现 pnpm；供发布失败时决定能否回退 Vite。
pub(crate) fn pnpm_available() -> bool {
    build_tool_dirs().iter().any(|dir| has_pnpm_tool(dir))
}

fn remember_tool_dir(dirs: &mut Vec<PathBuf>, seeds: &mut Vec<PathBuf>, dir: PathBuf) {
    if !dir.is_dir() {
        return;
    }
    let has_tool = has_node_tool(&dir) || has_pnpm_tool(&dir);
    if !dirs.iter().any(|existing| existing == &dir) {
        dirs.push(dir.clone());
    }
    if has_tool && !seeds.iter().any(|existing| existing == &dir) {
        seeds.push(dir);
    }
}

/// 收集 pnpm/node 可能所在的目录，供构建子进程补齐 PATH。
///
/// 插件服务进程的 PATH 不一定包含用户级 npm/pnpm 目录；这里只使用环境变量和
/// 标准安装位置，不硬编码具体盘符。node 与 npm/pnpm 分目录安装时，通过父目录
/// 的同级目录补回。
pub(crate) fn build_tool_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seeds = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if has_node_tool(&dir) || has_pnpm_tool(&dir) {
                remember_tool_dir(&mut dirs, &mut seeds, dir);
            }
        }
    }
    for key in [
        "NPM_HOME",
        "PNPM_HOME",
        "NPM_CONFIG_PREFIX",
        "NODE_HOME",
        "NVM_SYMLINK",
    ] {
        let Some(value) = std::env::var_os(key) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        let home = PathBuf::from(value);
        remember_tool_dir(&mut dirs, &mut seeds, home.clone());
        remember_tool_dir(&mut dirs, &mut seeds, home.join("bin"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        remember_tool_dir(&mut dirs, &mut seeds, PathBuf::from(appdata).join("npm"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        remember_tool_dir(&mut dirs, &mut seeds, local.join("pnpm"));
        remember_tool_dir(
            &mut dirs,
            &mut seeds,
            local.join("Programs").join("nodejs"),
        );
    }
    for key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = std::env::var_os(key) {
            remember_tool_dir(
                &mut dirs,
                &mut seeds,
                PathBuf::from(root).join("nodejs"),
            );
        }
    }
    for seed in seeds.clone() {
        let Some(parent) = seed.parent() else {
            continue;
        };
        for name in ["npm", "pnpm", "nodejs", "node"] {
            remember_tool_dir(&mut dirs, &mut seeds, parent.join(name));
        }
    }
    dirs
}

fn tool_search_path() -> Option<std::ffi::OsString> {
    let mut entries = build_tool_dirs();
    if entries.is_empty() {
        return std::env::var_os("PATH");
    }
    if let Some(path) = std::env::var_os("PATH") {
        entries.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(entries).ok()
}

fn ensure_pnpm_pathext(command: &mut Command) {
    let current = std::env::var("PATHEXT").unwrap_or_default();
    let has_cmd = current
        .split(';')
        .any(|extension| extension.trim().eq_ignore_ascii_case(".CMD"));
    if has_cmd {
        return;
    }
    let value = if current.trim().is_empty() {
        ".COM;.EXE;.BAT;.CMD".to_string()
    } else {
        format!("{current};.CMD")
    };
    command.env("PATHEXT", value);
}

pub(crate) fn run_pnpm(dir: &Path, args: &[&str]) -> Result<Output, String> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/C", "pnpm"]);
        command
    } else {
        Command::new("pnpm")
    };
    if cfg!(windows) {
        ensure_pnpm_pathext(&mut command);
    }
    if let Some(path) = tool_search_path() {
        command.env("PATH", path);
    }
    command
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|error| format!("执行 pnpm {} 失败：{error}（WebXUI 构建需要 Node/pnpm）", args.join(" ")))
}

pub(crate) fn command_result(stage: &str, output: &Output) -> Value {
    json!({
        "ok": output.status.success(),
        "stage": stage,
        "code": output.status.code(),
        "stdout": String::from_utf8_lossy(&output.stdout),
        "stderr": String::from_utf8_lossy(&output.stderr),
    })
}

#[derive(Debug)]
struct BuildTarget {
    workspace: PathBuf,
    main: bool,
}

fn resolve_build_target(base: &Path, requested: Option<&str>) -> Result<BuildTarget, String> {
    let Some(raw) = requested.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(BuildTarget {
            workspace: base.to_path_buf(),
            main: true,
        });
    };
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err("svelte_build 的 workspace 必须是绝对路径".to_string());
    }
    if path.parent().is_none() || path.file_name().is_none() {
        return Err("svelte_build 的 workspace 不能是磁盘或文件系统根目录".to_string());
    }
    let base_canonical = fs::canonicalize(base)
        .map_err(|error| format!("项目工作区不可读：{}：{error}", base.display()))?;
    let requested_canonical = fs::canonicalize(&path)
        .map_err(|error| format!("svelte_build 的 workspace 不存在或不可读：{}：{error}", path.display()))?;
    if !requested_canonical.starts_with(&base_canonical) {
        return Err(format!(
            "svelte_build 的 workspace 必须在已登记项目工作区内：{}",
            base_canonical.display()
        ));
    }
    if !requested_canonical.is_dir() {
        return Err(format!("svelte_build 的 workspace 必须是目录：{}", path.display()));
    }
    let main = requested_canonical == base_canonical;
    Ok(BuildTarget {
        workspace: if main { base.to_path_buf() } else { path },
        main,
    })
}

fn decorate_build_result(
    mut value: Value,
    project_id: &str,
    target: &BuildTarget,
) -> Value {
    value["project_id"] = json!(project_id);
    value["workspace"] = json!(target.workspace.to_string_lossy());
    value["scope"] = json!(if target.main { "main" } else { "worktree" });
    if target.main {
        value["preview_path"] = json!(format!("/svelte/{project_id}/"));
    } else {
        value["preview_path"] = Value::Null;
        value["preview_note"] = json!(
            "worktree 构建仅用于验证；预览路由 /svelte/<project_id>/ 只服务项目主工作区"
        );
    }
    value
}

/// 构建已登记项目的 Svelte 前端（pnpm install + pnpm run build），产出
/// `<workspace>/webxui/dist`；返回可读 stdout/stderr 供编辑器展示构建错误。
pub fn build(arguments: &Value, paths: &Paths) -> Result<Value, String> {
    let object = object(arguments, "svelte_build")?;
    let project_id = object
        .get("project_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "需要 project_id".to_string())?;
    let base_workspace = crate::workbench::project_workspace(paths, project_id)?;
    let target = resolve_build_target(
        &base_workspace,
        object.get("workspace").and_then(Value::as_str),
    )?;
    let island = match object.get("island") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err("svelte_build 的 island 必须是布尔值".to_string()),
    };
    let workspace = target.workspace.clone();
    crate::standard_project::ensure_project_components(&workspace, paths)?;
    let root = workspace.join("webxui");
    if !root.join("package.json").is_file() {
        return Err(format!(
            "项目 {} 不是标准 Vite 工程：缺少 {}",
            project_id,
            root.join("package.json").display()
        ));
    }
    let invalid = crate::svelte_components::invalid_components(&workspace)?;
    if !invalid.is_empty() {
        let names = invalid
            .iter()
            .filter_map(|row| row.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(", ");
        return Ok(decorate_build_result(json!({
            "ok": false,
            "stage": "validate",
            "error": format!("组件清单校验失败：{names}；补齐或修正 webxui/components 下的 component.json 后再构建"),
            "issues": invalid,
        }), project_id, &target));
    }
    if !root.join("node_modules").is_dir() {
        let install = run_pnpm(&root, &["install"])?;
        let result = command_result("install", &install);
        if !install.status.success() {
            return Ok(decorate_build_result(result, project_id, &target));
        }
    }
    let built = run_pnpm(&root, &["run", "build"])?;
    let mut result = command_result("build", &built);
    if !built.status.success() {
        return Ok(decorate_build_result(result, project_id, &target));
    }
    let dist = root.join("dist");
    if !dist.join("index.html").is_file() {
        return Ok(decorate_build_result(json!({
            "ok": false,
            "stage": "verify",
            "error": format!("Vite 构建完成但没有产出 {}", dist.join("index.html").display()),
            "stdout": result.get("stdout").cloned().unwrap_or(Value::Null),
            "stderr": result.get("stderr").cloned().unwrap_or(Value::Null),
        }), project_id, &target));
    }
    result["dist"] = json!(dist.to_string_lossy());
    if island {
        let mut bundle = crate::svelte_islands::build(&root);
        if bundle.get("ok").and_then(Value::as_bool) != Some(true) {
            bundle["stage"] = json!("island");
            if bundle.get("error").and_then(Value::as_str).is_none() {
                bundle["error"] = json!("island bundle 构建失败；查看 stdout/stderr");
            }
            return Ok(decorate_build_result(bundle, project_id, &target));
        }
        result["island"] = json!({
            "js": bundle.get("js").cloned().unwrap_or(Value::Null),
            "css": bundle.get("css").cloned().unwrap_or(Value::Null),
            "bytes": bundle.get("bytes").cloned().unwrap_or(Value::Null),
        });
    }
    Ok(decorate_build_result(result, project_id, &target))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "webxui-svelte-pages-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    /// 新增测试的临时目录留在项目 target/test-tmp，结束后由测试自己删除。
    fn project_temp_workspace(tag: &str) -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!(
                "svelte-pages-{tag}-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn writes_reads_lists_and_cas_pages_and_components() {
        let workspace = temp_workspace("crud");
        let written = write(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "home",
            "source": "<h1>Hello</h1>\n",
        }))
        .unwrap();
        let hash = written["hash"].as_str().unwrap().to_string();
        assert_eq!(written["path"], json!("webxui/pages/home.svelte"));
        let read = read(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "home",
        }))
        .unwrap();
        assert_eq!(read["source"], json!("<h1>Hello</h1>\n"));
        assert_eq!(read["hash"], json!(hash));

        let conflict = write(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "home",
            "source": "changed",
            "base_hash": "deadbeef",
        }))
        .unwrap_err();
        assert!(conflict.contains("hash_conflict"));

        let updated = write(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "home",
            "source": "<h1>Changed</h1>",
            "base_hash": hash,
        }))
        .unwrap();
        assert_eq!(updated["written"], json!(true));

        write(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "component",
            "name": "TaskCard",
            "source": "<article>task</article>",
        }))
        .unwrap();
        let listed = list(&json!({ "workspace": workspace.to_string_lossy() })).unwrap();
        assert_eq!(listed["pages"].as_array().unwrap().len(), 1);
        assert_eq!(listed["pages"][0]["name"], json!("home"));
        assert_eq!(listed["components"][0]["name"], json!("TaskCard"));
        let deleted = delete(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "home",
            "base_hash": updated["hash"],
        }))
        .unwrap();
        assert_eq!(deleted["deleted"], json!(true));
        let after = list(&json!({ "workspace": workspace.to_string_lossy() })).unwrap();
        assert!(after["pages"].as_array().unwrap().is_empty());
        assert!(delete(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "home",
        }))
        .unwrap_err()
        .contains("文件不存在"));
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn build_requires_registered_project() {
        let paths = Paths {
            web: PathBuf::new(),
            data: temp_workspace("data"),
        };
        assert!(build(&json!({}), &paths).unwrap_err().contains("project_id"));
        let missing = build(&json!({ "project_id": "missing" }), &paths).unwrap_err();
        assert!(missing.contains("项目不存在"));
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn build_workspace_selection_accepts_project_worktree() {
        let base = temp_workspace("build-base");
        let worktree = base.join(".worktrees").join("todo-req-0001-7");
        fs::create_dir_all(worktree.join("webxui")).unwrap();
        let main = resolve_build_target(&base, None).unwrap();
        assert!(main.main);
        assert_eq!(main.workspace, base);
        let tree = resolve_build_target(&base, Some(worktree.to_string_lossy().as_ref())).unwrap();
        assert!(!tree.main);
        assert_eq!(tree.workspace, worktree);

        let outside = temp_workspace("build-outside");
        let error =
            resolve_build_target(&base, Some(outside.to_string_lossy().as_ref())).unwrap_err();
        assert!(error.contains("项目工作区内"), "{error}");
        let error = resolve_build_target(&base, Some("relative/path")).unwrap_err();
        assert!(error.contains("绝对路径"), "{error}");
        let missing = worktree.join("missing");
        let error =
            resolve_build_target(&base, Some(missing.to_string_lossy().as_ref())).unwrap_err();
        assert!(error.contains("不存在") || error.contains("不可读"), "{error}");

        let main_result = decorate_build_result(json!({"ok": true}), "p1", &main);
        assert_eq!(main_result["scope"], json!("main"));
        assert_eq!(main_result["preview_path"], json!("/svelte/p1/"));
        let tree_result = decorate_build_result(json!({"ok": true}), "p1", &tree);
        assert_eq!(tree_result["scope"], json!("worktree"));
        assert_eq!(tree_result["preview_path"], Value::Null);
        assert!(tree_result["preview_note"]
            .as_str()
            .unwrap()
            .contains("只服务项目主工作区"));
        assert_eq!(
            tree_result["workspace"],
            json!(worktree.to_string_lossy())
        );
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn rejects_traversal_and_bad_names() {
        let workspace = temp_workspace("bad");
        for name in ["../evil", "a/b", "", "x\\y", ".."] {
            let result = write(&json!({
                "workspace": workspace.to_string_lossy(),
                "kind": "page",
                "name": name,
                "source": "x",
            }));
            assert!(result.is_err(), "name {name:?} should fail");
        }
        let bad_kind = write(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "other",
            "name": "home",
            "source": "x",
        }));
        assert!(bad_kind.unwrap_err().contains("kind"));
        let relative = write(&json!({
            "workspace": "relative/path",
            "kind": "page",
            "name": "home",
            "source": "x",
        }));
        assert!(relative.unwrap_err().contains("绝对路径"));
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn reads_and_updates_page_title_from_data_declaration() {
        let source = "<script lang=\"ts\">\n  let data = $state({\"title\":\"旧\",\"keep\":1});\n</script>";
        assert_eq!(page_title_from_source(source).as_deref(), Some("旧"));
        let next = set_source_title(source, Some("新标题")).unwrap();
        assert_eq!(page_title_from_source(&next).as_deref(), Some("新标题"));
        assert!(next.contains("\"keep\":1"));
        let cleared = set_source_title(&next, None).unwrap();
        assert_eq!(page_title_from_source(&cleared), None);
    }

    const LEGACY_SIMPLE_PAGE: &str = r#"<script lang="ts">
</script>

<main data-wx-id="root" class="p-6">
  <h1 class="text-2xl font-bold">test</h1>
</main>
"#;

    #[test]
    fn new_page_template_has_editable_title_anchor() {
        let source = new_page_source("关于");
        assert!(
            source.contains("<main data-wx-id=\"root\" style=\"padding: 24px\">"),
            "{source}"
        );
        assert!(
            source.contains(
                "<h1 data-wx-id=\"title\" style=\"font-size: 24px; font-weight: 700\">关于</h1>"
            ),
            "{source}"
        );
        assert!(!source.contains("class=\"p-6\""));
        assert!(!source.contains("text-2xl"));
    }

    #[test]
    fn reading_legacy_generated_simple_page_migrates_once() {
        let workspace = project_temp_workspace("legacy");
        let path = file_path(&workspace, Kind::Page, "test");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, LEGACY_SIMPLE_PAGE).unwrap();
        let arguments = json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "test",
        });

        let first = read(&arguments).unwrap();
        let migrated = first["source"].as_str().unwrap();
        assert_eq!(migrated, new_page_source("test"));
        assert_eq!(first["hash"], json!(content_hash(migrated)));
        assert_eq!(fs::read_to_string(&path).unwrap(), migrated);

        let second = read(&arguments).unwrap();
        assert_eq!(second["source"], json!(migrated));
        assert_eq!(second["hash"], first["hash"]);
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn edited_pages_and_components_are_not_migrated() {
        let workspace = project_temp_workspace("untouched");
        let edited = "<script lang=\"ts\">\n</script>\n\n<main data-wx-id=\"root\" class=\"p-6\">\n  <h1 class=\"text-2xl font-bold\" data-wx-id=\"custom\">test</h1>\n</main>\n";
        let page = file_path(&workspace, Kind::Page, "edited");
        fs::create_dir_all(page.parent().unwrap()).unwrap();
        fs::write(&page, edited).unwrap();
        let page_read = read(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "edited",
        }))
        .unwrap();
        assert_eq!(page_read["source"], json!(edited));
        assert_eq!(fs::read_to_string(&page).unwrap(), edited);

        let component = file_path(&workspace, Kind::Component, "Legacy");
        fs::create_dir_all(component.parent().unwrap()).unwrap();
        fs::write(&component, LEGACY_SIMPLE_PAGE).unwrap();
        let component_read = read(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "component",
            "name": "Legacy",
        }))
        .unwrap();
        assert_eq!(component_read["source"], json!(LEGACY_SIMPLE_PAGE));
        assert_eq!(fs::read_to_string(&component).unwrap(), LEGACY_SIMPLE_PAGE);
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn headless_complex_workspace_rejects_page_writes() {
        let workspace = project_temp_workspace("headless-write");
        let meta_dir = workspace.join(".workbench");
        fs::create_dir_all(&meta_dir).unwrap();
        let meta_path = meta_dir.join("project.json");
        fs::write(
            &meta_path,
            serde_json::to_vec(&json!({"kind": "complex", "headless": true})).unwrap(),
        )
        .unwrap();
        let page_args = json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "page",
            "name": "home",
            "source": "<main data-wx-id=\"root\">首页</main>\n",
        });
        let error = write(&page_args).unwrap_err();
        assert!(error.contains("无页面应用"), "{error}");
        assert!(!file_path(&workspace, Kind::Page, "home").exists());

        let component = write(&json!({
            "workspace": workspace.to_string_lossy(),
            "kind": "component",
            "name": "Panel",
            "source": "<div>panel</div>\n",
        }))
        .unwrap();
        assert_eq!(component["written"], json!(true));
        assert!(file_path(&workspace, Kind::Component, "Panel").is_file());

        fs::write(
            &meta_path,
            serde_json::to_vec(&json!({"kind": "complex", "headless": false})).unwrap(),
        )
        .unwrap();
        let written = write(&page_args).unwrap();
        assert_eq!(written["written"], json!(true));
        assert!(file_path(&workspace, Kind::Page, "home").is_file());
        let _ = fs::remove_dir_all(&workspace);
    }
}
