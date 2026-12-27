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
//! 前端页面在 `webxui/`，由 WebXUI 用 QuickJS 编译到 `package/payload/web`；
//! 这里提供示例 `ping` 与标准项目状态持久化 `state` 能力。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};

struct App {
    data_dir: Option<PathBuf>,
}

fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("state.json")
}

fn read_state(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null)
}

fn write_state(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let temp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temp, text).map_err(|error| format!("write {}: {error}", temp.display()))?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!("replace {}: {error}", path.display()));
    }
    Ok(())
}

fn decode_pointer(path: &str) -> Result<Vec<String>, String> {
    if !path.starts_with('/') {
        return Err("path 必须是以 / 开头的 JSON Pointer".to_string());
    }
    Ok(path[1..]
        .split('/')
        .map(|part| part.replace("~1", "/").replace("~0", "~"))
        .collect())
}

fn get_pointer(state: &Value, path: &str) -> Result<Value, String> {
    decode_pointer(path)?;
    Ok(state.pointer(path).cloned().unwrap_or(Value::Null))
}

fn set_pointer(state: &mut Value, path: &str, next: Value) -> Result<(), String> {
    let parts = decode_pointer(path)?;
    if parts.is_empty() {
        *state = next;
        return Ok(());
    }
    if !state.is_object() && !state.is_array() {
        *state = json!({});
    }
    let mut current = state;
    for index in 0..parts.len() - 1 {
        let key = &parts[index];
        let next_is_index = parts[index + 1].parse::<usize>().is_ok();
        if current.is_array() {
            let slot = key.parse::<usize>().map_err(|_| format!("数组下标非法：{key}"))?;
            let array = current.as_array_mut().expect("array");
            while array.len() <= slot {
                array.push(Value::Null);
            }
            if !array[slot].is_object() && !array[slot].is_array() {
                array[slot] = if next_is_index { json!([]) } else { json!({}) };
            }
            current = &mut array[slot];
        } else {
            let object = current.as_object_mut().expect("object");
            let entry = object
                .entry(key.clone())
                .or_insert_with(|| if next_is_index { json!([]) } else { json!({}) });
            if !entry.is_object() && !entry.is_array() {
                *entry = if next_is_index { json!([]) } else { json!({}) };
            }
            current = entry;
        }
    }
    let last = parts.last().expect("last");
    if current.is_array() {
        let slot = last.parse::<usize>().map_err(|_| format!("数组下标非法：{last}"))?;
        let array = current.as_array_mut().expect("array");
        while array.len() <= slot {
            array.push(Value::Null);
        }
        array[slot] = next;
    } else if current.is_object() {
        current.as_object_mut().expect("object").insert(last.clone(), next);
    } else {
        return Err("目标节点不是对象或数组".to_string());
    }
    Ok(())
}

fn merge_patch(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(target), Value::Object(source)) => {
            for (key, value) in source {
                if value.is_null() {
                    target.remove(key);
                } else {
                    merge_patch(target.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
        }
        (target, value) => *target = value.clone(),
    }
}

fn state_call(data_dir: Option<&Path>, arguments: &Value) -> ToolOutcome {
    let Some(data_dir) = data_dir else {
        return ToolOutcome::error("state 需要插件 data 目录");
    };
    let path = state_path(data_dir);
    let op = arguments.get("op").and_then(Value::as_str).unwrap_or("");
    let result = match op {
        "load" => json!({ "ok": true, "state": read_state(&path) }),
        "save" => {
            let Some(state) = arguments.get("state") else {
                return ToolOutcome::error("state 的 save 需要 state");
            };
            match write_state(&path, state) {
                Ok(()) => json!({ "ok": true, "persisted": true, "state": state }),
                Err(_) => json!({ "ok": true, "persisted": false, "state": state }),
            }
        }
        "delete" => {
            let _ = fs::remove_file(&path);
            json!({ "ok": true })
        }
        "get" => {
            let pointer = match arguments.get("path").and_then(Value::as_str) {
                Some(value) => value,
                None => return ToolOutcome::error("state 的 get 需要 path"),
            };
            match get_pointer(&read_state(&path), pointer) {
                Ok(value) => json!({ "ok": true, "value": value }),
                Err(error) => return ToolOutcome::error(error),
            }
        }
        "set" => {
            let pointer = match arguments.get("path").and_then(Value::as_str) {
                Some(value) => value,
                None => return ToolOutcome::error("state 的 set 需要 path"),
            };
            let Some(value) = arguments.get("value") else {
                return ToolOutcome::error("state 的 set 需要 value");
            };
            let mut state = read_state(&path);
            if let Err(error) = set_pointer(&mut state, pointer, value.clone()) {
                return ToolOutcome::error(error);
            }
            match write_state(&path, &state) {
                Ok(()) => json!({ "ok": true, "persisted": true, "state": state }),
                Err(_) => json!({ "ok": true, "persisted": false, "state": state }),
            }
        }
        "patch" => {
            let Some(patch) = arguments.get("patch") else {
                return ToolOutcome::error("state 的 patch 需要 patch");
            };
            let mut state = read_state(&path);
            if !state.is_object() {
                state = json!({});
            }
            merge_patch(&mut state, patch);
            match write_state(&path, &state) {
                Ok(()) => json!({ "ok": true, "persisted": true, "state": state }),
                Err(_) => json!({ "ok": true, "persisted": false, "state": state }),
            }
        }
        other => return ToolOutcome::error(format!("state 不支持 op：{other}")),
    };
    ToolOutcome::text(result.to_string())
}

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &["ping", "state"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "ping" => {
                let message = arguments
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("pong");
                ToolOutcome::text(json!({ "ok": true, "message": message }).to_string())
            }
            "state" => state_call(self.data_dir.as_deref(), arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

fn main() -> Exit {
    let context = Context::from_env();
    let data_dir = context.data_dir().map(Path::to_path_buf);
    serve(context, App { data_dir })
}
"#;

const BUILD_SH: &str = r#"#!/bin/sh
# 标准 spk 构建脚本（不依赖 Node，也不触碰 package/payload/web）。
# 用法：sh build.sh <name> <version> <platform>
# WebXUI 已在发布前把 webxui/ 页面与项目组件编译到 package/payload/web；
# 这里只编译 Rust 后端并把二进制放到 out/<name>[.exe]。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$HERE"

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
            "# {name}\n\n标准 spk 工程（ADR-0068）。\n\n- `package/manifest.json`：插件声明（能力/入口）\n- `webxui/`：前端工程根（`current.json` 页面源、`components/*.svelte` 项目内组件、`ui-pack/`）\n- `src/main.rs`：Rust 后端；标准工程 `src/` 只放后端\n- `build.json` / `build.sh`：不依赖 Node；WebXUI 用 QuickJS 把 `webxui/` 编译到 `package/payload/web`，`build.sh` 只做 Rust 构建与 `out/<name>` 产出\n\n页面 action 只用 `functionCall`（内置动作/宿主动作）；业务持久化走项目后端 `state` 能力，临时 UI 状态用内置 UiStore；不使用 Vite/front/事件脚本。\n"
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
    let components = root.join("webxui").join("components");
    fs::create_dir_all(&components)
        .map_err(|error| format!("创建 {} 失败：{error}", components.display()))?;
    created |= write_if_missing(&components.join(".gitkeep"), b"")?;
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
            }, {
                "name": "state",
                "effect": "write",
                "desc": "标准项目状态持久化：load/save/delete/get/set/patch，写插件 data/state/state.json",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "op": { "type": "string" },
                        "state": {},
                        "path": { "type": "string" },
                        "value": {},
                        "patch": { "type": "object" }
                    },
                    "required": ["op"],
                    "additionalProperties": false
                }
            }]
        });
        if root.join("webxui").join("current.json").exists() {
            manifest["ui"] = json!({ "type": "web", "entry": "index.html" });
        }
        created |= write_if_missing(&manifest_path, &pretty(&manifest))?;
    }
    Ok(created)
}

/// 把项目内自定义组件临时包装成 imported component data 目录，供 AOT 编译使用；
/// 不写插件全局 data。返回临时 data 根（components/<Name>/component.json）。
pub fn prepare_components_data(root: &Path, temp_root: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let dir = root.join("webxui").join("components");
    if !dir.is_dir() {
        return Ok(None);
    }
    let mut entries: Vec<(String, String)> = Vec::new();
    let read = fs::read_dir(&dir).map_err(|error| format!("读取 {} 失败：{error}", dir.display()))?;
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("svelte") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let source = fs::read_to_string(&path)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        entries.push((name, source));
    }
    if entries.is_empty() {
        return Ok(None);
    }
    let base = temp_root
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!(
            "webxui-project-components-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
    let components = base.join("components");
    fs::create_dir_all(&components)
        .map_err(|error| format!("创建 {} 失败：{error}", components.display()))?;
    for (name, source) in entries {
        let dir = components.join(&name);
        fs::create_dir_all(&dir)
            .map_err(|error| format!("创建 {} 失败：{error}", dir.display()))?;
        let manifest = json!({
            "format": crate::components::PACKAGE_FORMAT,
            "name": name,
            "title": name,
            "description": "项目内自定义组件",
            "catalog": { "props": {} },
            "entry": format!("{name}.svelte")
        });
        fs::write(dir.join("component.json"), pretty(&manifest))
            .map_err(|error| format!("写入 {} 失败：{error}", dir.display()))?;
        fs::write(dir.join(format!("{name}.svelte")), source)
            .map_err(|error| format!("写入 {} 失败：{error}", dir.display()))?;
    }
    Ok(Some(base))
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
        fs::create_dir_all(root.join("webxui")).unwrap();
        fs::write(root.join("webxui/current.json"), "{}").unwrap();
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
        assert!(root.join("webxui/components/.gitkeep").is_file());
        assert!(!root.join("front").exists());
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["id"], json!("todo"));
        assert_eq!(manifest["capabilities"][0]["name"], json!("ping"));
        assert_eq!(manifest["capabilities"][0]["effect"], json!("read"));
        assert!(manifest["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == json!("state")));
        assert_eq!(
            fs::read_to_string(root.join("webxui/current.json")).unwrap(),
            "{}"
        );
        let build: Value = serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
        assert_eq!(build["build"]["command"][0], json!("sh"));
        let script = fs::read_to_string(root.join("build.sh")).unwrap();
        assert!(!script.contains("npm"));
        assert!(!script.contains("front/"));
        assert!(!script.contains("rm -rf"));
        let backend = fs::read_to_string(root.join("src/main.rs")).unwrap();
        assert!(backend.contains("\"state\""));
        assert!(backend.contains("state.json"));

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
