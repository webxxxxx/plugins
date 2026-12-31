//! Standard Svelte project archive (`.wxui`, format `webxui-svelte-project/1`).
//! Legacy declaration documents are intentionally not compatible.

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
    let template_marker = root.join(".webxui").join("template.json");
    if template_marker.is_file() {
        let bytes = fs::read(&template_marker)
            .map_err(|error| format!("读取 {} 失败：{error}", template_marker.display()))?;
        total += bytes.len();
        files.insert(".webxui/template.json".to_string(), base64_encode(&bytes));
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
        return Err(format!("不兼容的项目文件格式；只支持 {FORMAT}（旧声明式项目不再兼容）"));
    }
    let name = document.get("name").and_then(Value::as_str).filter(|value| !value.trim().is_empty()).unwrap_or("导入项目").trim().to_string();
    let files = document.get("files").and_then(Value::as_object).ok_or_else(|| "项目归档缺少 files 对象".to_string())?;
    if files.is_empty() { return Err("项目归档缺少文件".to_string()); }
    let archived_marker = files
        .get(".webxui/template.json")
        .and_then(Value::as_str)
        .and_then(|encoded| base64_decode(encoded).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null);
    let archived_frontend = archived_marker
        .get("frontend")
        .and_then(Value::as_str)
        .map(str::to_string);
    let archived_backend = archived_marker
        .get("backend")
        .and_then(Value::as_str)
        .map(str::to_string);
    let created = store::create_project(
        paths,
        &json!({
            "title": name,
            "kind": "simple",
            "frontend": archived_frontend,
            "backend": archived_backend
        }),
    )?;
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
    crate::standard_project::ensure_project_components(&workspace, paths)?;
    let doc = crate::files::get(paths, &id)?;
    let _ = count;
    Ok(doc)
}

const SOURCE_SKIP_DIRS: &[&str] = &[
    "node_modules", "dist", ".vite", ".cache", "coverage", "target", "out", "releases",
    ".workbench", ".scratch", ".git", "sdk",
];

fn collect_source(
    root: &Path,
    dir: &Path,
    files: &mut Vec<(String, Vec<u8>)>,
    total: &mut usize,
) -> Result<(), String> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(()),
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let relative = path
            .strip_prefix(root)
            .ok()
            .map(|value| value.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| name.clone());
        if path.is_dir() {
            if SOURCE_SKIP_DIRS.contains(&name.as_str())
                || relative == "package/payload"
                || relative == ".webxui/versions"
            {
                continue;
            }
            collect_source(root, &path, files, total)?;
        } else if path.is_file() {
            if relative.ends_with(".zip") {
                continue;
            }
            let bytes = fs::read(&path)
                .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
            *total += bytes.len();
            if *total > 64 * 1024 * 1024 {
                return Err("项目源码超过 64 MiB".to_string());
            }
            if files.len() >= 4096 {
                return Err("项目源码文件数超过 4096".to_string());
            }
            files.push((relative, bytes));
        }
    }
    Ok(())
}

fn export_temp_base() -> PathBuf {
    std::env::var_os("SVCD_TEMP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn scaffold_app(project: &store::Project) -> Value {
    let mut app = fs::read_to_string(project.workspace.join(".webxui").join("project.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|meta| meta.get("app").and_then(Value::as_object).cloned())
        .unwrap_or_default();
    app.entry("id".to_string()).or_insert_with(|| json!(project.slug));
    app.entry("name".to_string()).or_insert_with(|| json!(project.title));
    app.entry("version".to_string()).or_insert_with(|| json!("0.1.0"));
    Value::Object(app)
}

/// 缺少构建脚手架的旧简单项目：把已有源码复制到临时目录，补齐标准脚手架后收集。
fn collect_scaffolded_source(
    project: &store::Project,
    temp_base: Option<&Path>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let root = &project.workspace;
    let mut existing = Vec::new();
    let mut _existing_total = 0usize;
    collect_source(root, root, &mut existing, &mut _existing_total)?;

    let base = temp_base.map(Path::to_path_buf).unwrap_or_else(export_temp_base);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let staging = base.join(format!("webxui-source-export-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&staging)
        .map_err(|error| format!("创建导出临时目录 {} 失败：{error}", staging.display()))?;
    let result = (|| -> Result<Vec<(String, Vec<u8>)>, String> {
        for (relative, bytes) in &existing {
            let target = staging.join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
            }
            fs::write(&target, bytes)
                .map_err(|error| format!("写入 {} 失败：{error}", target.display()))?;
        }
        crate::standard_project::ensure_scaffold(&staging, &scaffold_app(project))?;
        crate::standard_project::ensure_template_source_backend(&staging)?;
        let mut files = Vec::new();
        let mut total = 0usize;
        collect_source(&staging, &staging, &mut files, &mut total)?;
        Ok(files)
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

/// Export the whole standard Svelte workspace as a buildable source ZIP.
pub fn export_source_zip(project: &store::Project) -> Result<(String, Vec<u8>), String> {
    let temp_base = std::env::var_os("SVCD_TEMP_DIR").map(PathBuf::from);
    export_source_zip_with_temp(project, temp_base.as_deref())
}

fn export_source_zip_with_temp(
    project: &store::Project,
    temp_base: Option<&Path>,
) -> Result<(String, Vec<u8>), String> {
    let root = &project.workspace;
    let has_cargo = root.join("Cargo.toml").is_file();
    let mut files = if has_cargo {
        crate::standard_project::ensure_template_source_backend(root)?;
        let mut files = Vec::new();
        let mut total = 0usize;
        collect_source(root, root, &mut files, &mut total)?;
        files
    } else {
        collect_scaffolded_source(project, temp_base)?
    };
    // 模板构建会把 SDK vendor 到临时目录并改写 Cargo.toml 路径；源码包已带
    // 根目录 sdk/rust，导出时改为项目内相对路径，保证解压后可直接构建。
    if root.join("sdk").join("rust").join("Cargo.toml").is_file() {
        for (name, bytes) in &mut files {
            if name == "Cargo.toml" {
                let text = String::from_utf8_lossy(bytes).replace("../../sdk/rust", "sdk/rust");
                *bytes = text.into_bytes();
            }
        }
    }
    let mut usage = format!(
        "# {} 源码使用说明\n\n这是 WebXUI 标准 Svelte 项目源码包（不是旧 AOT 工程）。\n\n## 环境要求\n\n- Node.js 与 pnpm\n- Rust 工具链；构建目标平台前可执行 `rustup target add <platform>`\n- Windows 可在 Git Bash 中执行 `sh` 脚本\n\n## 构建\n\n1. 解压后进入项目根目录\n2. 安装前端依赖并构建前端：`pnpm --dir webxui install && pnpm --dir webxui run build`\n3. 构建 Rust 后端与产物：`sh build.sh <appId> <version> <platform>`\n   - 例如：`sh build.sh {} 0.1.0 x86_64-pc-windows-msvc`\n   - 产物在 `out/<appId>.exe`（Windows）或 `out/<appId>`（其他平台）\n4. 可选打包成插件包：`plugin-tools build --dir . --platform <platform> --out dist/<appId>.spk`\n\n## 目录\n\n- `webxui/`：Vite + Svelte 5 前端与页面源码（`pages/*.svelte`、`components/`）\n- `package/manifest.json`：标准 spk 清单\n- `src/main.rs`：Rust 后端\n- `build.sh` / `build.json`：构建脚本与构建描述\n- `sdk/rust/`：构建所需的 Rust SDK；`sdk/rust/webxui-app-runtime/` 提供标准后端的 ping/state/bootstrap 通用能力\n\n## 数据库\n\n页面数据表通过宿主 Turso 插件访问；首次安装/运行前确认目标宿主已安装 Turso 与项目依赖的插件。\n",
        project.title, project.slug
    );
    if !has_cargo {
        usage.push_str("\n> 说明：原项目工作区缺少标准构建文件，本源码包的 `build.sh`、`Cargo.toml`、`package/manifest.json`、`webxui/package.json` 等脚手架是在导出时的临时目录中补齐的，不会写回原工作区。\n");
    }
    files.push(("源码使用说明.md".to_string(), usage.into_bytes()));
    let safe_name: String = project.title.chars().map(|ch| {
        if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' }
        else if ch.is_whitespace() { '-' }
        else { ch }
    }).collect();
    let stem = safe_name.trim().trim_matches('-');
    let filename = format!("{}-source.zip", if stem.is_empty() { &project.slug } else { stem });
    let bytes = crate::export_zip::build_zip(&files)?;
    Ok((filename, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_zip_contains_project_files_and_skips_build_dirs() {
        let root = std::env::temp_dir().join(format!(
            "webxui-source-zip-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(root.join("webxui/pages")).unwrap();
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(root.join("package/payload/web")).unwrap();
        fs::write(root.join("webxui/pages/home.svelte"), "<Column data-wx-id=\"root\" />").unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname=\"demo\"").unwrap();
        fs::write(root.join("node_modules/pkg/index.js"), "x").unwrap();
        fs::write(root.join("package/payload/web/index.html"), "<html>").unwrap();
        let project = store::Project {
            id: "proj-demo".to_string(),
            workspace: root.clone(),
            title: "Demo".to_string(),
            kind: "simple".to_string(),
            frontend: crate::project_templates::LEGACY_FRONTEND_ID.to_string(),
            backend: crate::project_templates::LEGACY_BACKEND_ID.to_string(),
            headless: false,
            skip_review: false,
            slug: "demo".to_string(),
            created_at_ms: 0,
            updated_at_ms: 0,
        };
        fs::create_dir_all(root.join("sdk/rust")).unwrap();
        fs::write(root.join("sdk/rust/Cargo.toml"), "[package]\nname=\"svcd-plugin\"").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname=\"demo\"\n[dependencies]\nsvcd-plugin = { path = \"../../sdk/rust\" }\nwebxui-app-runtime = { path = \"../../sdk/rust/webxui-app-runtime\" }\n",
        ).unwrap();
        let (filename, bytes) = export_source_zip(&project).unwrap();
        assert_eq!(filename, "Demo-source.zip");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut names = Vec::new();
        for index in 0..archive.len() {
            names.push(archive.by_index(index).unwrap().name().to_string());
        }
        assert!(names.contains(&"webxui/pages/home.svelte".to_string()));
        assert!(names.contains(&"Cargo.toml".to_string()));
        assert!(names.contains(&"源码使用说明.md".to_string()));
        assert!(!names.iter().any(|name| name.starts_with("sdk/")));
        let mut cargo_entry = archive.by_name("Cargo.toml").unwrap();
        let mut cargo_text = String::new();
        std::io::Read::read_to_string(&mut cargo_entry, &mut cargo_text).unwrap();
        assert!(cargo_text.contains("git = \"https://github.com/webxxxxx/plugins\""));
        assert!(cargo_text.contains("webxui-app-runtime"));
        assert!(!names.iter().any(|name| name.starts_with("node_modules/")));
        assert!(!names.iter().any(|name| name.starts_with("package/payload/")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn source_zip_adds_build_scaffold_without_touching_workspace() {
        let temp_base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp");
        fs::create_dir_all(&temp_base).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!(
                "source-zip-scaffoldless-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or(0)
            ));
        fs::create_dir_all(root.join("webxui/pages")).unwrap();
        fs::create_dir_all(root.join(".webxui")).unwrap();
        fs::write(root.join("webxui/pages/home.svelte"), "<Column data-wx-id=\"root\" />").unwrap();
        fs::write(root.join(".webxui/project.json"), "{}").unwrap();
        let project = store::Project {
            id: "proj-minimal".to_string(),
            workspace: root.clone(),
            title: "Minimal".to_string(),
            kind: "simple".to_string(),
            frontend: crate::project_templates::LEGACY_FRONTEND_ID.to_string(),
            backend: crate::project_templates::LEGACY_BACKEND_ID.to_string(),
            headless: false,
            skip_review: false,
            slug: "minimal".to_string(),
            created_at_ms: 0,
            updated_at_ms: 0,
        };

        let (filename, bytes) = export_source_zip_with_temp(&project, Some(&temp_base)).unwrap();
        assert_eq!(filename, "Minimal-source.zip");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut names = Vec::new();
        for index in 0..archive.len() {
            names.push(archive.by_index(index).unwrap().name().to_string());
        }
        assert!(names.contains(&"webxui/pages/home.svelte".to_string()));
        assert!(names.contains(&".webxui/project.json".to_string()));
        assert!(names.contains(&".webxui/template.json".to_string()));
        assert!(names.contains(&"Cargo.toml".to_string()));
        assert!(names.contains(&"build.sh".to_string()));
        assert!(names.contains(&"build.json".to_string()));
        assert!(names.contains(&"src/main.rs".to_string()));
        assert!(names.contains(&"package/manifest.json".to_string()));
        assert!(names.contains(&"webxui/package.json".to_string()));
        assert!(names.contains(&"webxui/vite.config.ts".to_string()));
        assert!(names.contains(&"源码使用说明.md".to_string()));
        let usage = {
            let mut usage_entry = archive.by_name("源码使用说明.md").unwrap();
            let mut usage = String::new();
            std::io::Read::read_to_string(&mut usage_entry, &mut usage).unwrap();
            usage
        };
        assert!(usage.contains("在导出时的临时目录中补齐"));
        let home = {
            let mut home_entry = archive.by_name("webxui/pages/home.svelte").unwrap();
            let mut home = String::new();
            std::io::Read::read_to_string(&mut home_entry, &mut home).unwrap();
            home
        };
        assert_eq!(home, "<Column data-wx-id=\"root\" />");
        assert!(!root.join("Cargo.toml").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn project_bundle_export_keeps_template_marker() {
        let root = std::env::temp_dir().join(format!(
            "webxui-bundle-marker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(root.join(".webxui")).unwrap();
        fs::write(root.join(".webxui/project.json"), "{}").unwrap();
        let marker = r#"{"schema":1,"frontend":"svelte","backend":"c"}"#;
        fs::write(root.join(".webxui/template.json"), marker).unwrap();
        let project = store::Project {
            id: "proj-marker".to_string(),
            workspace: root.clone(),
            title: "Marker".to_string(),
            kind: "simple".to_string(),
            frontend: crate::project_templates::LEGACY_FRONTEND_ID.to_string(),
            backend: crate::project_templates::LEGACY_BACKEND_ID.to_string(),
            headless: false,
            skip_review: false,
            slug: "marker".to_string(),
            created_at_ms: 0,
            updated_at_ms: 0,
        };
        let bundle = export_bundle(&project).unwrap();
        let files = bundle["content"]["files"].as_object().unwrap();
        let encoded = files[".webxui/template.json"].as_str().unwrap();
        let bytes = base64_decode(encoded).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap(), marker);
        let _ = fs::remove_dir_all(&root);
    }
}
