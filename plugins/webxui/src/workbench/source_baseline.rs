//! G2 页面源码基线与确认快照（ADR-0075 第 6 节）。
//!
//! 页面事实源是 `webxui/` 的标准 Svelte 工程；`pageSourceHash` 对影响页面的
//! 源码/清单/配置按相对路径排序做确定性 SHA-256。G2 确认前用项目 Vite 构建
//! 产物，在预览服务上按固定路由 `#/<page>` 与桌面视口 1280×900 截图，提交
//! 工作区快照后写 `.workbench/prototype-confirmation.json`；确认快照只读，
//! 开发修改后 hash 不一致即显示 draft。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::flows::FlowHost;
use super::store::{atomic_write, commit, current_revision, now_ms, project, require_complex, require_string};
use crate::components::Paths;

const SOURCE_HASH_EXCLUDED_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    ".vite",
    ".cache",
    "coverage",
    "target",
    "out",
    ".git",
    "tests",
];
const SCREENSHOT_DIR: &str = ".workbench/prototype-screenshots";
const CONFIRMATION_RELATIVE: &str = ".workbench/prototype-confirmation.json";
const VIEWPORT_WIDTH: u64 = 1280;
const VIEWPORT_HEIGHT: u64 = 900;

fn confirmation_path(workspace: &Path) -> PathBuf {
    workspace.join(CONFIRMATION_RELATIVE)
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

fn collect_source_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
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
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if file_type.is_dir() {
            if SOURCE_HASH_EXCLUDED_DIRS.contains(&name.as_str()) {
                continue;
            }
            collect_source_files(root, &path, out);
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let rel = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        out.push((rel, path));
    }
}

/// `webxui/` 依赖闭包的确定性 SHA-256（按相对路径排序，排除依赖/构建产物/测试）。
pub fn page_source_hash(workspace: &Path) -> Result<String, String> {
    let root = workspace.join("webxui");
    if !root.is_dir() {
        return Err(format!("缺少前端工程根：{}", root.display()));
    }
    let mut files = Vec::new();
    collect_source_files(&root, &root, &mut files);
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut buffer = Vec::new();
    for (rel, path) in files {
        let bytes = fs::read(&path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        buffer.extend_from_slice(rel.as_bytes());
        buffer.push(0);
        buffer.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        buffer.extend_from_slice(&bytes);
    }
    Ok(crate::publish::sha256_hex(&buffer))
}

/// 列出 `webxui/pages/*.svelte` 页面与 hash 路由 `#/<page>`。
pub fn pages(workspace: &Path) -> Result<Vec<Value>, String> {
    let dir = workspace.join("webxui").join("pages");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("读取 {} 失败：{error}", dir.display())),
    };
    let mut rows: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("svelte") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        rows.push((name, path));
    }
    rows.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(rows
        .into_iter()
        .map(|(name, path)| {
            let source = fs::read_to_string(&path).unwrap_or_default();
            json!({
                "name": name,
                "title": name,
                "route": format!("#/{name}"),
                "source": source,
            })
        })
        .collect())
}

fn read_confirmation(workspace: &Path) -> Option<Value> {
    let bytes = fs::read(confirmation_path(workspace)).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

fn status_of(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?;
    let project = project(paths, project_id)?;
    require_complex(&project)?;
    let workspace = &project.workspace;
    let hash = page_source_hash(workspace)?;
    let pages = pages(workspace)?;
    let confirmation = read_confirmation(workspace);
    let confirmed = confirmation.as_ref().is_some_and(|value| {
        value.get("schema").and_then(Value::as_u64) == Some(1)
            && value.get("pageSourceHash").and_then(Value::as_str) == Some(hash.as_str())
            && value
                .get("screenshots")
                .and_then(Value::as_array)
                .is_some_and(|rows| !rows.is_empty())
    });
    let pages_with_status: Vec<Value> = pages
        .iter()
        .map(|page| {
            let mut row = page.clone();
            row["status"] = json!(if confirmed { "confirmed" } else { "draft" });
            row["confirmed"] = json!(confirmed);
            row
        })
        .collect();
    Ok(json!({
        "projectId": project.id,
        "pageSourceHash": hash,
        "confirmed": confirmed,
        "draft": !confirmed,
        "pages": pages_with_status,
        "confirmation": confirmation.unwrap_or(Value::Null),
        "revision": current_revision(workspace),
    }))
}

pub fn status(paths: &Paths, arguments: &Value) -> Result<Value, String> {
    status_of(paths, arguments)
}

fn valid_screenshot_path(relative: &str) -> bool {
    if !relative.starts_with(&format!("{SCREENSHOT_DIR}/")) {
        return false;
    }
    if !relative.ends_with(".png") || relative.contains('\\') || relative.contains(':') {
        return false;
    }
    !relative.split('/').any(|part| part.is_empty() || part == "." || part == "..")
}

fn validate_screenshots(workspace: &Path, pages: &[Value], screenshots: &[Value]) -> Result<(), String> {
    let mut routes: HashMap<String, String> = HashMap::new();
    for page in pages {
        if let (Some(name), Some(route)) = (
            page.get("name").and_then(Value::as_str),
            page.get("route").and_then(Value::as_str),
        ) {
            routes.insert(name.to_string(), route.to_string());
        }
    }
    let mut covered: HashSet<String> = HashSet::new();
    for (index, row) in screenshots.iter().enumerate() {
        let Some(object) = row.as_object() else {
            return Err(format!("screenshots[{index}] 必须是对象"));
        };
        let page = object.get("page").and_then(Value::as_str).unwrap_or("");
        let Some(expected_route) = routes.get(page) else {
            return Err(format!("screenshots[{index}] 指向不存在的页面：{page}"));
        };
        let route = object.get("route").and_then(Value::as_str).unwrap_or("");
        if route != expected_route {
            return Err(format!(
                "screenshots[{index}] 的 route 与页面不符：期望 {expected_route}，收到 {route}"
            ));
        }
        let viewport = object.get("viewport").and_then(Value::as_object);
        let width = viewport.and_then(|value| value.get("width")).and_then(Value::as_u64).unwrap_or(0);
        let height = viewport.and_then(|value| value.get("height")).and_then(Value::as_u64).unwrap_or(0);
        if width == 0 || height == 0 {
            return Err(format!("screenshots[{index}] 的 viewport 需要正整数 width/height"));
        }
        let relative = object.get("screenshot").and_then(Value::as_str).unwrap_or("");
        if !valid_screenshot_path(relative) {
            return Err(format!(
                "screenshots[{index}].screenshot 必须是 {SCREENSHOT_DIR}/*.png 相对路径"
            ));
        }
        let path = workspace.join(relative);
        let bytes = fs::read(&path)
            .map_err(|error| format!("读取截图 {relative} 失败：{error}"))?;
        if !is_png(&bytes) {
            return Err(format!("截图不是 PNG：{relative}"));
        }
        covered.insert(page.to_string());
    }
    for page in routes.keys() {
        if !covered.contains(page) {
            return Err(format!("缺少页面 {page} 的截图记录"));
        }
    }
    Ok(())
}

pub(super) fn write_confirmation(
    workspace: &Path,
    project_id: &str,
    hash: &str,
    commit: &str,
    pages: &[Value],
    screenshots: &[Value],
) -> Result<Value, String> {
    let ms = now_ms();
    let record = json!({
        "schema": 1,
        "projectId": project_id,
        "pageSourceHash": hash,
        "commit": commit,
        "confirmedAt": rfc3339_utc(ms),
        "confirmedAtMs": ms,
        "pages": pages,
        "screenshots": screenshots,
    });
    let bytes = serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?;
    let path = confirmation_path(workspace);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    atomic_write(&path, &bytes)?;
    Ok(record)
}

fn screenshot_url(preview_base: &str, project_id: &str, route: &str) -> String {
    format!("{}/svelte/{}/{}", preview_base.trim_end_matches('/'), project_id, route)
}

/// G2 确认：构建标准工程，在预览服务截图，提交工作区快照并写确认文件。
pub fn confirm(host: &dyn FlowHost, paths: &Paths, arguments: &Value) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?.to_string();
    let project = project(paths, &project_id)?;
    require_complex(&project)?;
    if project.headless {
        return Err("无页面应用（headless）不使用原型/G2 页面确认".to_string());
    }
    let workspace = &project.workspace;
    let built = crate::svelte_pages::build(&json!({ "project_id": project_id }), paths)?;
    if built.get("ok").and_then(Value::as_bool) != Some(true) {
        let stage = built.get("stage").and_then(Value::as_str).unwrap_or("build");
        let detail = built
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| built.get("stderr").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| "构建失败".to_string());
        return Err(format!("G2 确认前构建失败（{stage}）：{detail}"));
    }
    let preview_base = host
        .preview_base()
        .ok_or_else(|| "G2 确认需要运行中的预览服务".to_string())?;
    let pages = pages(workspace)?;
    if pages.is_empty() {
        return Err("项目没有页面，不能做 G2 确认".to_string());
    }
    let mut screenshots = Vec::new();
    let shots_dir = workspace.join(SCREENSHOT_DIR);
    fs::create_dir_all(&shots_dir).map_err(|error| format!("创建 {} 失败：{error}", shots_dir.display()))?;
    for page in &pages {
        let name = page.get("name").and_then(Value::as_str).unwrap_or("");
        let route = page.get("route").and_then(Value::as_str).unwrap_or("");
        let url = screenshot_url(&preview_base, &project_id, route);
        let bytes = host
            .capture_url_screenshot(&url, VIEWPORT_WIDTH as u32, VIEWPORT_HEIGHT as u32)?
            .ok_or_else(|| "没有可用的截图方式（桌面 WebView2/Obscura 都不可用）".to_string())?;
        if !is_png(&bytes) {
            return Err("截图结果不是 PNG".to_string());
        }
        let file_name = format!("{name}-{VIEWPORT_WIDTH}x{VIEWPORT_HEIGHT}.png");
        let relative = format!("{SCREENSHOT_DIR}/{file_name}");
        fs::write(workspace.join(&relative), &bytes)
            .map_err(|error| format!("写入截图 {relative} 失败：{error}"))?;
        screenshots.push(json!({
            "page": name,
            "route": route,
            "viewport": { "name": "desktop", "width": VIEWPORT_WIDTH, "height": VIEWPORT_HEIGHT },
            "screenshot": relative,
        }));
    }
    validate_screenshots(workspace, &pages, &screenshots)?;
    let hash = page_source_hash(workspace)?;
    let snapshot = commit(workspace, "chore: confirm prototype source baseline")?;
    let commit_hash = snapshot
        .get("git")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "G2 确认需要 git 提交，工作区快照提交失败".to_string())?
        .to_string();
    write_confirmation(workspace, &project_id, &hash, &commit_hash, &pages, &screenshots)?;
    let _ = commit(workspace, "chore: record prototype confirmation")?;
    let mut result = status_of(paths, arguments)?;
    result["built"] = json!(true);
    result["screenshots"] = json!(screenshots);
    Ok(result)
}

fn rfc3339_utc(ms: u64) -> String {
    let seconds = ms / 1000;
    let days = (seconds / 86_400) as i64;
    let seconds_of_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3600;
    let minute = (seconds_of_day % 3600) / 60;
    let second = seconds_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant 的 civil_from_days：UNIX 天数 → (year, month, day)。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "webxui-source-baseline-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(root.join("webxui/pages")).unwrap();
        root
    }

    fn write(path: &Path, content: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn page_source_hash_covers_pages_components_and_config_and_ignores_build_outputs() {
        let workspace = temp_workspace("hash");
        write(&workspace.join("webxui/pages/home.svelte"), b"<main />");
        write(&workspace.join("webxui/components/Button.svelte"), b"<button />");
        write(&workspace.join("webxui/lib/App.svelte"), b"<App />");
        write(&workspace.join("webxui/package.json"), b"{}");
        let base = page_source_hash(&workspace).unwrap();
        assert_eq!(base.len(), 64);
        assert_eq!(base, page_source_hash(&workspace).unwrap());

        write(&workspace.join("webxui/components/Shared.svelte"), b"<div />");
        let with_component = page_source_hash(&workspace).unwrap();
        assert_ne!(base, with_component, "共享组件变化必须改变 hash");

        write(&workspace.join("webxui/vite.config.ts"), b"export default {}");
        let with_config = page_source_hash(&workspace).unwrap();
        assert_ne!(with_component, with_config, "配置变化必须改变 hash");

        for ignored in [
            "webxui/node_modules/pkg/index.js",
            "webxui/dist/index.html",
            "webxui/.vite/deps/x.js",
            "webxui/tests/home.test.ts",
        ] {
            write(&workspace.join(ignored), b"ignored");
        }
        assert_eq!(with_config, page_source_hash(&workspace).unwrap());
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn pages_use_hash_routes_and_sort_by_name() {
        let workspace = temp_workspace("pages");
        write(&workspace.join("webxui/pages/settings.svelte"), b"<main />");
        write(&workspace.join("webxui/pages/home.svelte"), b"<main />");
        let rows = pages(&workspace).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], "home");
        assert_eq!(rows[0]["route"], "#/home");
        assert_eq!(rows[1]["route"], "#/settings");
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn confirmation_marks_draft_after_page_source_changes() {
        let workspace = temp_workspace("confirm");
        write(&workspace.join("webxui/pages/home.svelte"), b"<main />");
        write(&workspace.join("webxui/components/Shared.svelte"), b"<div />");
        let pages = pages(&workspace).unwrap();
        let png = b"\x89PNG\r\n\x1a\nfake";
        write(&workspace.join(".workbench/prototype-screenshots/home-1280x900.png"), png);
        let screenshots = vec![json!({
            "page": "home",
            "route": "#/home",
            "viewport": { "name": "desktop", "width": 1280, "height": 900 },
            "screenshot": ".workbench/prototype-screenshots/home-1280x900.png",
        })];
        validate_screenshots(&workspace, &pages, &screenshots).unwrap();
        let hash = page_source_hash(&workspace).unwrap();
        let record = write_confirmation(&workspace, "p1", &hash, "abc123", &pages, &screenshots).unwrap();
        assert_eq!(record["schema"], 1);
        assert!(record["confirmedAt"].as_str().unwrap().ends_with("Z"));

        let status = |workspace: &Path| {
            let paths = Paths { web: PathBuf::new(), data: PathBuf::new() };
            // 直接复用内部判定逻辑：把项目登记跳过，只验证确认字段与 hash 比较。
            let _ = paths;
            let confirmation = read_confirmation(workspace);
            let hash = page_source_hash(workspace).unwrap();
            confirmation
                .as_ref()
                .is_some_and(|value| value["pageSourceHash"] == json!(hash))
        };
        assert!(status(&workspace));
        write(&workspace.join("webxui/components/Shared.svelte"), b"<span>changed</span>");
        assert!(!status(&workspace), "共享组件修改后应显示 draft");
        // 缺少某页截图应被拒绝。
        let missing = validate_screenshots(&workspace, &pages, &[]).unwrap_err();
        assert!(missing.contains("缺少页面 home 的截图记录"));
        let bad = validate_screenshots(
            &workspace,
            &pages,
            &[json!({
                "page": "home",
                "route": "#/home",
                "viewport": { "width": 1280, "height": 900 },
                "screenshot": "../escape.png",
            })],
        )
        .unwrap_err();
        assert!(bad.contains("相对路径"));
        let _ = fs::remove_dir_all(&workspace);
    }

    #[test]
    fn rfc3339_format_handles_epoch_and_known_dates() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(1_700_000_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(rfc3339_utc(1_767_225_600_000), "2026-01-01T00:00:00Z");
    }
}
