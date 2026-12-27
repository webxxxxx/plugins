//! 复杂项目的标准 spk 工程脚手架（ADR-0066）。
//!
//! 项目根目录就是标准插件工程：`package/` 是唯一打包根（manifest + 前端代码），
//! `src/main.rs` 是 Rust 后端，`build.json`/`build.sh` 是标准构建脚本。
//! 发布构建链不调用 Node：`build.sh` 只把已经构建好的 `dist/` 同步进
//! `package/payload/web`，再 cargo 构建后端；打包交给 `plugin bundle`。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

const PLATFORMS: &[&str] = &[
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-musl",
    "armv7-unknown-linux-musleabihf",
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "x86_64-pc-windows-msvc",
];

const BACKEND_MAIN: &str = r#"//! 标准 spk 工程的 Rust 后端能力。
//!
//! 前端代码在 `package/payload/web/`，由 `build.sh` 从已构建的 `dist/` 同步；
//! 改 `call()` 与 `package/manifest.json` 的 capabilities 后可继续扩展。

use serde_json::{json, Value};
use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};

struct App;

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &["ping"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "ping" => {
                let message = arguments
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("pong");
                ToolOutcome::text(json!({ "ok": true, "message": message }).to_string())
            }
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

fn main() -> Exit {
    let context = Context::from_env();
    serve(context, App)
}
"#;

const BUILD_SH: &str = r#"#!/bin/sh
# 标准 spk 构建脚本（不依赖 Node）。
# 用法：sh build.sh <name> <version> <platform>
# 1) 若已有 front/dist/index.html，把它同步到 package/payload/web；
#    否则复制 front/index.html 与前端静态源码（src/assets/public）；
# 2) cargo 构建 Rust 后端；
# 3) 把二进制放到 out/<name>[.exe]，由 plugin-tools 后续执行 plugin bundle。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$HERE"

if [ -f "$HERE/front/dist/index.html" ]; then
  rm -rf "$HERE/package/payload/web"
  mkdir -p "$HERE/package/payload/web"
  cp -R "$HERE/front/dist/." "$HERE/package/payload/web/"
elif [ -f "$HERE/front/index.html" ]; then
  rm -rf "$HERE/package/payload/web"
  mkdir -p "$HERE/package/payload/web"
  cp "$HERE/front/index.html" "$HERE/package/payload/web/index.html"
  [ -d "$HERE/front/src" ] && cp -R "$HERE/front/src" "$HERE/package/payload/web/src"
  [ -d "$HERE/front/assets" ] && cp -R "$HERE/front/assets" "$HERE/package/payload/web/assets"
  [ -d "$HERE/front/public" ] && cp -R "$HERE/front/public/." "$HERE/package/payload/web/"
fi
rm -f "$HERE/package/payload/web/"*.spk

command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}
cargo build --release --target "$PLATFORM"

mkdir -p "$HERE/out"
case "$PLATFORM" in
*windows*)
  cp "$TARGET_DIR/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe"
  ;;
*)
  cp "$TARGET_DIR/$PLATFORM/release/$NAME" "$HERE/out/$NAME"
  ;;
esac
"#;

fn write_if_missing(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    fs::write(path, bytes).map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
    Ok(true)
}

fn pretty(value: &Value) -> Vec<u8> {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    text.push('\n');
    text.into_bytes()
}

fn app_id(app: &Value) -> String {
    app.get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("app")
        .to_string()
}

fn app_name(app: &Value, id: &str) -> String {
    app.get("name")
        .or_else(|| app.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(id)
        .to_string()
}

fn app_version(app: &Value) -> String {
    app.get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("0.1.0")
        .to_string()
}

fn app_desc(app: &Value, name: &str) -> String {
    app.get("desc")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{name} · 标准 spk 应用"))
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|error| format!("创建 {} 失败：{error}", to.display()))?;
    let entries = fs::read_dir(from).map_err(|error| format!("读取 {} 失败：{error}", from.display()))?;
    for entry in entries.flatten() {
        let source = entry.path();
        let target = to.join(entry.file_name());
        if source.is_dir() {
            copy_tree(&source, &target)?;
        } else if source.is_file() {
            fs::copy(&source, &target)
                .map_err(|error| format!("复制 {} 失败：{error}", source.display()))?;
        }
    }
    Ok(())
}

fn ensure_gitignore(root: &Path) -> Result<(), String> {
    let path = root.join(".gitignore");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();
    let mut changed = false;
    for entry in [
        ".workbench/revision.json",
        ".workbench/index.json",
        "target/",
        "out/",
        "dist/",
        "node_modules/",
        "sdk/",
        "package/payload/bin/",
    ] {
        if !lines.iter().any(|line| line.trim() == entry) {
            lines.push(entry.to_string());
            changed = true;
        }
    }
    if changed || !path.exists() {
        let mut body = lines.join("\n");
        body.push('\n');
        fs::write(&path, body).map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
    }
    Ok(())
}

fn sync_frontend(root: &Path) -> Result<bool, String> {
    let front = root.join("front");
    let web = root.join("package").join("payload").join("web");
    let dist = front.join("dist");
    if dist.join("index.html").is_file() {
        if web.exists() {
            fs::remove_dir_all(&web).map_err(|error| format!("清理 {} 失败：{error}", web.display()))?;
        }
        copy_tree(&dist, &web)?;
    } else if front.join("index.html").is_file() {
        if web.exists() {
            fs::remove_dir_all(&web).map_err(|error| format!("清理 {} 失败：{error}", web.display()))?;
        }
        fs::create_dir_all(&web).map_err(|error| format!("创建 {} 失败：{error}", web.display()))?;
        fs::copy(front.join("index.html"), web.join("index.html"))
            .map_err(|error| format!("复制 front/index.html 失败：{error}"))?;
        for dir in ["src", "assets"] {
            let source = front.join(dir);
            if source.is_dir() {
                copy_tree(&source, &web.join(dir))?;
            }
        }
        let public = front.join("public");
        if public.is_dir() {
            copy_tree(&public, &web)?;
        }
    } else {
        return Ok(false);
    }
    if let Ok(entries) = fs::read_dir(&web) {
        for entry in entries.flatten() {
            if entry.path().extension().and_then(|ext| ext.to_str()) == Some("spk") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(true)
}

/// 在项目根目录补齐标准 spk 工程文件；已有文件不覆盖（保留用户代码与声明）。
pub fn ensure_scaffold(root: &Path, app: &Value) -> Result<bool, String> {
    let id = app_id(app);
    let name = app_name(app, &id);
    let version = app_version(app);
    let desc = app_desc(app, &name);

    let mut created = false;
    created |= write_if_missing(
        &root.join(".plugin.json"),
        &pretty(&json!({
            "name": id,
            "language": "rust",
            "platforms": PLATFORMS,
            "variants": []
        })),
    )?;
    created |= write_if_missing(
        &root.join("build.json"),
        &pretty(&json!({
            "build": {
                "command": ["sh", "build.sh", "{name}", "{version}", "{platform}"],
                "artifact": "out/{name}"
            }
        })),
    )?;
    created |= write_if_missing(&root.join("build.sh"), BUILD_SH.as_bytes())?;
    created |= write_if_missing(
        &root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{id}\"\nversion = \"{version}\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\nsvcd-plugin = {{ path = \"../../sdk/rust\" }}\nserde_json = \"1\"\n\n[[bin]]\nname = \"{id}\"\npath = \"src/main.rs\"\n"
        )
        .as_bytes(),
    )?;
    created |= write_if_missing(&root.join("src").join("main.rs"), BACKEND_MAIN.as_bytes())?;
    created |= write_if_missing(
        &root.join("README.md"),
        format!(
            "# {name}\n\n标准 spk 工程（ADR-0066）。\n\n- `package/manifest.json`：插件声明（能力/入口）\n- `package/payload/web/`：最终前端代码（发布包内容）\n- `front/`：前端源码与构建产物（`front/dist/`）；`src/` 只放 Rust 后端 `src/main.rs`\n- `build.json` / `build.sh`：不依赖 Node 的标准构建脚本；优先同步 `front/dist/`，否则复制 `front/` 的静态入口，再 cargo 构建与 `plugin bundle`\n\n前端源码改动后先构建 `front/dist/`（或直接维护 `front/` 静态文件）并同步到 `package/payload/web/`；后端入口：`src/main.rs`，能力声明与实现需保持一致。\n"
        )
        .as_bytes(),
    )?;
    if !root.join("changelog.json").exists() {
        created |= write_if_missing(
            &root.join("changelog.json"),
            &pretty(&json!({"schema": 1, "id": id, "releases": []})),
        )?;
    }
    ensure_gitignore(root)?;
    let front = root.join("front");
    let has_front = front.join("dist").join("index.html").is_file()
        || front.join("index.html").is_file();
    let has_web_entry = root
        .join("package")
        .join("payload")
        .join("web")
        .join("index.html")
        .is_file();
    if !has_front && !has_web_entry {
        let html = format!(
            "<!doctype html>\n<html lang=\"zh-CN\">\n<head>\n<meta charset=\"utf-8\" />\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n<title>{name}</title>\n</head>\n<body>\n<div id=\"app\"></div>\n<script type=\"module\" src=\"./src/main.js\"></script>\n</body>\n</html>\n"
        );
        created |= write_if_missing(&front.join("index.html"), html.as_bytes())?;
        created |= write_if_missing(
            &front.join("src").join("main.js"),
            format!(
                "const root = document.getElementById('app');\nif (root) root.textContent = {name:?};\n"
            )
            .as_bytes(),
        )?;
    }
    let manifest_path = root.join("package").join("manifest.json");
    if !manifest_path.exists() {
        let mut manifest = json!({
            "schema": 1,
            "id": id,
            "name": name,
            "version": version,
            "minSvcd": "0.2.13",
            "desc": desc,
            "protocol": 1,
            "exec": { "path": format!("payload/bin/{id}"), "ready": "notify" },
            "capabilities": [{
                "name": "ping",
                "effect": "read",
                "desc": "示例能力：回显 message，用于验证插件协议",
                "inputSchema": {
                    "type": "object",
                    "properties": { "message": { "type": "string" } },
                    "additionalProperties": false
                }
            }]
        });
        if root.join("package").join("payload").join("web").join("index.html").exists() {
            manifest["ui"] = json!({ "type": "web", "entry": "index.html" });
        }
        created |= write_if_missing(&manifest_path, &pretty(&manifest))?;
    }
    let _ = sync_frontend(root)?;
    Ok(created)
}

/// 发布构建前的临时改动（manifest 版本/身份、template.build vendor 改写的 Cargo.toml）；
/// drop 时恢复，避免发布把只读版本号写进工作区。
pub struct BuildGuard {
    backups: Vec<(PathBuf, Option<Vec<u8>>)>,
}

impl Drop for BuildGuard {
    fn drop(&mut self) {
        for (path, bytes) in self.backups.drain(..) {
            match bytes {
                Some(bytes) => {
                    let _ = fs::write(&path, bytes);
                }
                None => {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }
}

/// 准备标准工程构建：补齐脚手架，把发布计划里的版本/身份写进 package manifest。
pub fn prepare_build(root: &Path, app: &Value) -> Result<BuildGuard, String> {
    ensure_scaffold(root, app)?;
    let manifest_path = root.join("package").join("manifest.json");
    let cargo_path = root.join("Cargo.toml");
    let manifest_backup = fs::read(&manifest_path).ok();
    let cargo_backup = fs::read(&cargo_path).ok();
    let mut manifest: Value = serde_json::from_slice(
        &fs::read(&manifest_path).map_err(|error| format!("读取 {} 失败：{error}", manifest_path.display()))?,
    )
    .map_err(|error| format!("{} 不是 JSON：{error}", manifest_path.display()))?;
    let id = app_id(app);
    let name = app_name(app, &id);
    manifest["id"] = json!(id);
    manifest["name"] = json!(name);
    manifest["version"] = json!(app_version(app));
    manifest["desc"] = json!(app_desc(app, &name));
    if root.join("package").join("payload").join("web").join("index.html").is_file() {
        manifest["ui"] = json!({ "type": "web", "entry": "index.html" });
    }
    fs::write(&manifest_path, pretty(&manifest))
        .map_err(|error| format!("写入 {} 失败：{error}", manifest_path.display()))?;
    Ok(BuildGuard {
        backups: vec![
            (manifest_path, manifest_backup),
            (cargo_path, cargo_backup),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "webxui-standard-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn scaffold_generates_standard_spk_project_and_preserves_sources() {
        let root = temp_root("scaffold");
        fs::create_dir_all(root.join("front/dist/assets")).unwrap();
        fs::write(root.join("front/dist/index.html"), "<html>frontend</html>").unwrap();
        fs::write(root.join("front/dist/assets/app.js"), "console.log('app')").unwrap();
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0", "desc": "待办"});
        assert!(ensure_scaffold(&root, &app).unwrap());
        for path in [
            ".plugin.json",
            "build.json",
            "build.sh",
            "Cargo.toml",
            "src/main.rs",
            "package/manifest.json",
            "README.md",
            "changelog.json",
        ] {
            assert!(root.join(path).is_file(), "missing {path}");
        }
        assert_eq!(
            fs::read_to_string(root.join("package/payload/web/index.html")).unwrap(),
            "<html>frontend</html>"
        );
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["id"], json!("todo"));
        assert_eq!(manifest["capabilities"][0]["name"], json!("ping"));
        assert_eq!(manifest["capabilities"][0]["effect"], json!("read"));
        let build: Value = serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
        assert_eq!(build["build"]["command"][0], json!("sh"));
        let script = fs::read_to_string(root.join("build.sh")).unwrap();
        assert!(!script.contains("npm"));
        assert!(script.contains("front/dist"));
        assert!(script.contains("package/payload/web"));

        let preserved = "// user backend\n";
        fs::write(root.join("src/main.rs"), preserved).unwrap();
        assert!(!ensure_scaffold(&root, &app).unwrap());
        assert_eq!(fs::read_to_string(root.join("src/main.rs")).unwrap(), preserved);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_build_updates_manifest_then_guard_restores_it() {
        let root = temp_root("guard");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold(&root, &app).unwrap();
        let before = fs::read(root.join("package/manifest.json")).unwrap();
        let cargo_before = fs::read(root.join("Cargo.toml")).unwrap();
        let next = json!({"id": "todo", "name": "任务", "version": "0.1.3", "desc": "发布"});
        {
            let _guard = prepare_build(&root, &next).unwrap();
            let manifest: Value =
                serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
            assert_eq!(manifest["version"], json!("0.1.3"));
            fs::write(root.join("Cargo.toml"), "rewritten").unwrap();
        }
        assert_eq!(fs::read(root.join("package/manifest.json")).unwrap(), before);
        assert_eq!(fs::read(root.join("Cargo.toml")).unwrap(), cargo_before);
        let _ = fs::remove_dir_all(&root);
    }
}
