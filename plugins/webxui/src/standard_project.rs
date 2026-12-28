//! WebXUI 标准 spk 工程脚手架（ADR-0075）。
//!
//! 项目根目录就是标准插件工程：`package/` 是唯一打包根（manifest + 前端代码），
//! `src/main.rs` 是 Rust 后端，`webxui/` 是 Vite + Svelte 5 + Tailwind 前端工程根，
//! `build.json`/`build.sh` 是标准构建脚本。构建时先执行 Vite 构建写入
//! `package/payload/web`，再 cargo 构建后端；打包交给 `plugin bundle`。
//! Node 只用于构建/预览，运行时不依赖 Node；使用 Vite + Svelte 前端编译。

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
//! 前端页面在 `webxui/`，由项目自己的 Vite 构建到 `package/payload/web`；
//! 这里提供示例 `ping` 与标准项目状态持久化 `state` 能力。

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use svcd_plugin::{serve, Context, Exit, Peer, Plugin, ToolOutcome};

struct App {
    data_dir: Option<PathBuf>,
    peer: Peer,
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

fn bootstrap_call(peer: &Peer, arguments: &Value) -> ToolOutcome {
    let Some(database) = arguments.get("database").and_then(Value::as_str) else {
        return ToolOutcome::error("bootstrap 需要 database");
    };
    let Some(migrations) = arguments.get("migrations").filter(|value| value.is_array()) else {
        return ToolOutcome::error("bootstrap 需要 migrations 数组");
    };
    let peer = peer.clone();
    let database = database.to_string();
    let migrations = migrations.clone();
    // 宿主在执行 postInstall call 时同步等待本能力返回，不会同时泵入站
    // svcd.call；这里把迁移交给宿主循环恢复后的后台调用，先返回让安装完成。
    std::thread::spawn(move || {
        if let Err(error) = peer.call(
            "turso",
            "migrate",
            json!({ "database": database, "migrations": migrations }),
        ) {
            eprintln!("[bootstrap] turso.migrate 失败：{error}");
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(150));
    ToolOutcome::text(json!({ "queued": true }).to_string())
}

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &["ping", "state", "bootstrap"];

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
            "bootstrap" => bootstrap_call(&self.peer, arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

fn main() -> Exit {
    let context = Context::from_env();
    let peer = context.peer();
    let data_dir = context.data_dir().map(Path::to_path_buf);
    serve(context, App { data_dir, peer })
}
"#;

const VITE_CONFIG_TS: &str = r#"import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

export default defineConfig({
  base: "./",
  plugins: [svelte()],
});
"#;

const TSCONFIG_JSON: &str = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "strict": true,
    "skipLibCheck": true,
    "isolatedModules": true,
    "noEmit": true,
    "types": ["vite/client"]
  },
  "include": ["main.ts", "lib/**/*.ts", "lib/**/*.svelte", "pages/**/*.svelte", "components/**/*.svelte"]
}
"#;

const MAIN_TS: &str = r#"import { mount } from "svelte";
import App from "./lib/App.svelte";
import "./app.css";

mount(App, { target: document.getElementById("app")! });
"#;

const APP_CSS: &str = r#"@import "./styles/tokens.css";
@import "./styles/responsive.css";
@import "./styles/interactions.css";
"#;

const ROUTER_SVELTE_TS: &str = r#"function readRoute(): string {
  const raw = window.location.hash.replace(/^#\/?/, "");
  return raw || "home";
}

class Router {
  page = $state(readRoute());

  constructor() {
    if (typeof window !== "undefined") {
      window.addEventListener("hashchange", () => {
        this.page = readRoute();
      });
    }
  }

  navigate(page: string) {
    window.location.hash = `#/${page}`;
  }
}

export const router = new Router();
"#;

const PAGES_TS: &str = r#"import type { Component } from "svelte";

const modules = import.meta.glob("../pages/*.svelte", { eager: true }) as Record<
  string,
  { default: Component }
>;

export const pages: Record<string, Component> = Object.fromEntries(
  Object.entries(modules).map(([path, module]) => [
    path.replace(/^.*\/pages\//, "").replace(/\.svelte$/, ""),
    module.default,
  ]),
);
"#;

const APP_SVELTE: &str = r#"<script lang="ts">
  import { pages } from "./pages";
  import { router } from "./router.svelte";

  const Page = $derived(pages[router.page] ?? pages.home);
</script>

{#if Page}
  <Page />
{:else}
  <main style="min-height: 100vh; display: grid; place-items: center; padding: 24px; color: #475467; font: 14px/1.7 system-ui, sans-serif">
    未找到页面：{router.page}
  </main>
{/if}
"#;

const HOME_SVELTE: &str = r#"<script lang="ts">
  import Column from "../components/Column.svelte";
  import Text from "../components/Text.svelte";
  import TextField from "../components/TextField.svelte";

  let data = $state({ "name": "WebXUI" });
</script>

<Column data-wx-id="root" gap={16} padding={24}>
  <Text data-wx-id="home-title" text="WebXUI" variant="body" />
  <TextField data-wx-id="home-name" label="名称" bind:value={data.name} />
</Column>
"#;

const INDEX_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>WebXUI</title>
  </head>
  <body>
    <div id="app"></div>
    <script type="module" src="/main.ts"></script>
  </body>
</html>
"#;

const BUILD_SH: &str = r#"#!/bin/sh
# WebXUI 标准 spk 构建脚本（ADR-0075）。
# 用法：sh build.sh <name> <version> <platform>
# 前端由项目内 Vite 构建到 package/payload/web；Node 只用于构建，运行时不依赖 Node。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$HERE"

if ! command -v pnpm >/dev/null 2>&1; then
  echo "WebXUI frontend build requires pnpm (Node.js); install Node/pnpm before building" >&2
  exit 1
fi

(
  cd "$HERE/webxui"
  if [ -f pnpm-lock.yaml ]; then
    pnpm install --frozen-lockfile
  else
    pnpm install
  fi
  pnpm run build
)

rm -rf "$HERE/package/payload/web"
mkdir -p "$HERE/package/payload/web"
cp -R "$HERE/webxui/dist/." "$HERE/package/payload/web/"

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
        ".vite/",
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
/// 标准项目的插件依赖写在 `package/manifest.json` 的 `dependencies`（插件 id 数组），
/// 发布时不再区分“精简/完整”包形态：标准 spk 本身已包含完整前端。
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
        &root.join("webxui").join("package.json"),
        &pretty(&json!({
            "name": "webxui-app",
            "private": true,
            "type": "module",
            "scripts": {
                "dev": "vite",
                "build": "vite build",
                "preview": "vite preview"
            },
            "dependencies": { "svelte": "^5.60.2" },
            "devDependencies": {
                "@sveltejs/vite-plugin-svelte": "^7.3.3",
                "typescript": "^7.0.2",
                "vite": "^8.4.2"
            }
        })),
    )?;
    created |= write_if_missing(
        &root.join("webxui").join("vite.config.ts"),
        VITE_CONFIG_TS.as_bytes(),
    )?;
    created |= write_if_missing(
        &root.join("webxui").join("tsconfig.json"),
        TSCONFIG_JSON.as_bytes(),
    )?;
    created |= write_if_missing(
        &root.join("webxui").join("index.html"),
        INDEX_HTML.as_bytes(),
    )?;
    created |= write_if_missing(
        &root.join("webxui").join("main.ts"),
        MAIN_TS.as_bytes(),
    )?;
    created |= write_if_missing(
        &root.join("webxui").join("app.css"),
        APP_CSS.as_bytes(),
    )?;
    let lib = root.join("webxui").join("lib");
    fs::create_dir_all(&lib).map_err(|error| format!("创建 {} 失败：{error}", lib.display()))?;
    created |= write_if_missing(&lib.join("App.svelte"), APP_SVELTE.as_bytes())?;
    created |= write_if_missing(
        &lib.join("router.svelte.ts"),
        ROUTER_SVELTE_TS.as_bytes(),
    )?;
    created |= write_if_missing(&lib.join("pages.ts"), PAGES_TS.as_bytes())?;
    let pages = root.join("webxui").join("pages");
    fs::create_dir_all(&pages).map_err(|error| format!("创建 {} 失败：{error}", pages.display()))?;
    created |= write_if_missing(&pages.join("home.svelte"), HOME_SVELTE.as_bytes())?;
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
            "# {name}\n\n标准 spk 工程（ADR-0075）。\n\n- `package/manifest.json`：插件声明（能力/入口）\n- `webxui/`：Vite + Svelte 5 + Tailwind 前端工程根（`pages/*.svelte` 页面源、`components/*.svelte` 项目组件、`lib/`、`tests/`）\n- `src/main.rs`：Rust 后端；标准工程 `src/` 只放后端\n- `build.json` / `build.sh`：先执行 Vite 构建到 `package/payload/web`，再构建 Rust 后端；Node/pnpm 只用于构建/预览，运行时不依赖 Node\n\n页面交互使用标准 Svelte 事件与宿主模块 SDK；业务持久化走项目后端 `state` 能力，临时 UI 状态用 Svelte runes + sessionStorage；不使用旧声明式动作协议、旧 UI 状态桥或 window 全局状态桥。\n"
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
    let tests = root.join("webxui").join("tests");
    fs::create_dir_all(&tests)
        .map_err(|error| format!("创建 {} 失败：{error}", tests.display()))?;
    created |= write_if_missing(&tests.join(".gitkeep"), b"")?;
    let manifest_path = root.join("package").join("manifest.json");
    if !manifest_path.exists() {
        let mut manifest = json!({
            "schema": 1,
            "id": id,
            "name": name,
            "version": version,
            "minSvcd": "0.2.13",
            "desc": desc,
            "dependencies": [],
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
            }, {
                "name": "bootstrap",
                "effect": "write",
                "desc": "安装时执行项目表迁移（经宿主 Turso 插件执行幂等 migrate）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "database": { "type": "string" },
                        "migrations": { "type": "array" }
                    },
                    "required": ["database", "migrations"],
                    "additionalProperties": false
                }
            }]
        });
        if root.join("webxui").join("index.html").exists() {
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

/// 把插件包里的标准内置组件库复制进 <root>/webxui（components/shared/styles），
/// 组件与业务 helper 已存在时不覆盖（保留项目自己的修改）；框架 SDK
/// (`lib/webxui`) 由插件管理，内容变化时覆盖更新以拿到新运行时能力。
pub fn install_builtin_components(
    root: &Path,
    paths: &crate::components::Paths,
) -> Result<usize, String> {
    let kit = paths.web.join("svelte-kit");
    if !kit.join("components").is_dir() {
        return Err(format!(
            "找不到内置 Svelte 组件库：{}（插件包不完整，请重新构建/安装 WebXUI）",
            kit.display()
        ));
    }
    let webxui = root.join("webxui");
    let mut copied = 0usize;
    for (directory, destination) in [
        ("components", webxui.join("components")),
        ("shared", webxui.join("shared")),
        ("service", webxui.join("service")),
        ("host", webxui.join("host")),
        ("forms", webxui.join("forms")),
        ("styles", webxui.join("styles")),
    ] {
        let source = kit.join(directory);
        if !source.is_dir() {
            continue;
        }
        copied += copy_missing_tree(&source, &destination)?;
    }
    let sdk_source = kit.join("sdk");
    if sdk_source.is_dir() {
        copied += copy_changed_tree(&sdk_source, &webxui.join("lib").join("webxui"))?;
    }
    copied += upgrade_table_component(&webxui, &kit)?;
    // 旧项目若只有默认 app.css，补上样式入口；已有自定义内容不覆盖。
    let app_css = webxui.join("app.css");
    let current = fs::read_to_string(&app_css).unwrap_or_default();
    if current.trim() == "@import \"tailwindcss\";" {
        fs::write(&app_css, APP_CSS.as_bytes())
            .map_err(|error| format!("写入 {} 失败：{error}", app_css.display()))?;
        copied += 1;
    }
    Ok(copied)
}

fn copy_tree(source: &Path, target: &Path, overwrite: bool) -> Result<usize, String> {
    fs::create_dir_all(target).map_err(|error| format!("创建 {} 失败：{error}", target.display()))?;
    let mut copied = 0usize;
    let entries = fs::read_dir(source)
        .map_err(|error| format!("读取 {} 失败：{error}", source.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let destination = target.join(&name);
        if path.is_dir() {
            copied += copy_tree(&path, &destination, overwrite)?;
        } else if path.is_file() {
            let bytes = fs::read(&path)
                .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
            if overwrite {
                if fs::read(&destination).ok().as_deref() == Some(bytes.as_slice()) {
                    continue;
                }
                fs::write(&destination, &bytes)
                    .map_err(|error| format!("写入 {} 失败：{error}", destination.display()))?;
                copied += 1;
            } else if write_if_missing(&destination, &bytes)? {
                copied += 1;
            }
        }
    }
    Ok(copied)
}

/// 旧项目里的内置 Table 可能带已知的选择占位 bug；只升级仍保持旧实现片段
/// 的文件，用户改写过的版本不动。
fn upgrade_table_component(webxui: &Path, kit: &Path) -> Result<usize, String> {
    let target = webxui.join("components").join("Table.svelte");
    let source = kit.join("components").join("Table.svelte");
    let Ok(current) = fs::read_to_string(&target) else {
        return Ok(0);
    };
    let old_bug = "return selectedKeys.map((key) => String(key));";
    let fixed_marker = "dataModel 里可能预置空串占位";
    if !current.contains(old_bug) || current.contains(fixed_marker) || !source.is_file() {
        return Ok(0);
    }
    fs::copy(&source, &target)
        .map_err(|error| format!("升级 {} 失败：{error}", target.display()))?;
    Ok(1)
}

fn copy_changed_tree(source: &Path, target: &Path) -> Result<usize, String> {
    copy_tree(source, target, true)
}

fn copy_missing_tree(source: &Path, target: &Path) -> Result<usize, String> {
    copy_tree(source, target, false)
}

const BOOTSTRAP_FN: &str = r#"fn bootstrap_call(peer: &Peer, arguments: &Value) -> ToolOutcome {
    let Some(database) = arguments.get("database").and_then(Value::as_str) else {
        return ToolOutcome::error("bootstrap 需要 database");
    };
    let Some(migrations) = arguments.get("migrations").filter(|value| value.is_array()) else {
        return ToolOutcome::error("bootstrap 需要 migrations 数组");
    };
    let peer = peer.clone();
    let database = database.to_string();
    let migrations = migrations.clone();
    // 宿主在执行 postInstall call 时同步等待本能力返回，不会同时泵入站
    // svcd.call；这里把迁移交给宿主循环恢复后的后台调用，先返回让安装完成。
    std::thread::spawn(move || {
        if let Err(error) = peer.call(
            "turso",
            "migrate",
            json!({ "database": database, "migrations": migrations }),
        ) {
            eprintln!("[bootstrap] turso.migrate 失败：{error}");
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(150));
    ToolOutcome::text(json!({ "queued": true }).to_string())
}

"#;

/// 给旧脚手架生成的标准后端补上 bootstrap 能力；已含该能力时幂等跳过。
fn ensure_bootstrap_backend(root: &Path) -> Result<(), String> {
    let path = root.join("src").join("main.rs");
    let raw = fs::read_to_string(&path)
        .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    let source = raw.replace("\r\n", "\n");
    if source.contains("fn bootstrap_call")
        && source.contains("const CAPABILITIES: &'static [&'static str] = &[\"ping\", \"state\", \"bootstrap\"]")
    {
        return Ok(());
    }
    let mut next = source.clone();
    let replacements = [
        (
            "use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};",
            "use svcd_plugin::{serve, Context, Exit, Peer, Plugin, ToolOutcome};",
        ),
        (
            "struct App {\n    data_dir: Option<PathBuf>,\n}",
            "struct App {\n    data_dir: Option<PathBuf>,\n    peer: Peer,\n}",
        ),
        (
            "const CAPABILITIES: &'static [&'static str] = &[\"ping\", \"state\"];",
            "const CAPABILITIES: &'static [&'static str] = &[\"ping\", \"state\", \"bootstrap\"];",
        ),
        (
            "            \"state\" => state_call(self.data_dir.as_deref(), arguments),\n            other => ToolOutcome::error(format!(\"unknown tool: {other}\")),",
            "            \"state\" => state_call(self.data_dir.as_deref(), arguments),\n            \"bootstrap\" => bootstrap_call(&self.peer, arguments),\n            other => ToolOutcome::error(format!(\"unknown tool: {other}\")),",
        ),
        (
            "fn main() -> Exit {\n    let context = Context::from_env();\n    let data_dir = context.data_dir().map(Path::to_path_buf);\n    serve(context, App { data_dir })\n}",
            "fn main() -> Exit {\n    let context = Context::from_env();\n    let peer = context.peer();\n    let data_dir = context.data_dir().map(Path::to_path_buf);\n    serve(context, App { data_dir, peer })\n}",
        ),
    ];
    for (from, to) in replacements {
        if !next.contains(from) {
            return Err(format!(
                "标准项目后端 {} 缺少可升级的脚手架模板片段，无法注入 bootstrap 表迁移能力；请手动实现 bootstrap 能力后重新发布",
                path.display()
            ));
        }
        next = next.replace(from, to);
    }
    if !next.contains("impl Plugin for App {") {
        return Err(format!("标准项目后端 {} 缺少 Plugin 实现，无法注入 bootstrap 能力", path.display()));
    }
    next = next.replace(
        "impl Plugin for App {",
        &format!("{}impl Plugin for App {{", BOOTSTRAP_FN),
    );
    fs::write(&path, next).map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
    Ok(())
}

fn bootstrap_capability() -> Value {
    json!({
        "name": "bootstrap",
        "effect": "write",
        "desc": "安装时执行项目表迁移（经宿主 Turso 插件执行幂等 migrate）",
        "inputSchema": {
            "type": "object",
            "properties": {
                "database": { "type": "string" },
                "migrations": { "type": "array" }
            },
            "required": ["database", "migrations"],
            "additionalProperties": false
        }
    })
}

fn ensure_manifest_bootstrap_capability(manifest: &mut Value) -> Result<(), String> {
    let Some(root) = manifest.as_object_mut() else {
        return Err("package/manifest.json 必须是对象".to_string());
    };
    let caps = root
        .entry("capabilities".to_string())
        .or_insert_with(|| json!([]));
    let Some(caps) = caps.as_array_mut() else {
        return Err("manifest.capabilities 必须是数组".to_string());
    };
    if !caps
        .iter()
        .any(|cap| cap.get("name").and_then(Value::as_str) == Some("bootstrap"))
    {
        caps.push(bootstrap_capability());
    }
    Ok(())
}

fn post_install_bootstrap_hook(database: &str, migrations: &[Value]) -> Value {
    let compact: Vec<Value> = migrations
        .iter()
        .filter_map(|migration| {
            let version = migration.get("version")?.as_u64()?;
            let name = migration.get("name")?.as_str()?;
            let sql = migration.get("sql")?.as_str()?;
            Some(json!({ "version": version, "name": name, "sql": sql }))
        })
        .collect();
    json!({
        "call": "bootstrap",
        "arguments": {
            "database": database,
            "migrations": compact,
        }
    })
}

fn apply_post_install_bootstrap(
    manifest: &mut Value,
    database: &str,
    migrations: &[Value],
) -> Result<(), String> {
    let Some(root) = manifest.as_object_mut() else {
        return Err("package/manifest.json 必须是对象".to_string());
    };
    let hooks = root.entry("hooks".to_string()).or_insert_with(|| json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        return Err("manifest.hooks 必须是对象".to_string());
    };
    let action = post_install_bootstrap_hook(database, migrations);
    let post = hooks.entry("postInstall".to_string()).or_insert_with(|| json!([]));
    let Some(actions) = post.as_array_mut() else {
        return Err("manifest.hooks.postInstall 必须是动作数组，无法追加表迁移".to_string());
    };
    actions.retain(|item| item.get("call").and_then(Value::as_str) != Some("bootstrap"));
    actions.push(action);

    let deps = root
        .entry("dependencies".to_string())
        .or_insert_with(|| json!([]));
    let Some(deps) = deps.as_array_mut() else {
        return Err("manifest.dependencies 必须是数组".to_string());
    };
    if !deps.iter().any(|dep| dep.as_str() == Some("turso")) {
        deps.push(json!("turso"));
    }
    Ok(())
}

/// 准备标准工程构建：补齐脚手架，把发布计划里的版本/身份写进 package manifest。
pub fn prepare_build(root: &Path, app: &Value) -> Result<BuildGuard, String> {
    ensure_scaffold(root, app)?;
    let manifest_path = root.join("package").join("manifest.json");
    let cargo_path = root.join("Cargo.toml");
    let main_path = root.join("src").join("main.rs");
    let manifest_backup = fs::read(&manifest_path).ok();
    let cargo_backup = fs::read(&cargo_path).ok();
    let main_backup = fs::read(&main_path).ok();
    let guard = BuildGuard {
        backups: vec![
            (manifest_path.clone(), manifest_backup),
            (cargo_path, cargo_backup),
            (main_path, main_backup),
        ],
    };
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
    if root.join("webxui").join("index.html").is_file()
        || root.join("package").join("payload").join("web").join("index.html").is_file()
    {
        manifest["ui"] = json!({ "type": "web", "entry": "index.html" });
    }
    let meta_path = root.join(".webxui").join("project.json");
    let meta: Value = fs::read_to_string(&meta_path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}));
    let migrations = meta
        .get("migrations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let project_id = meta
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(&id);
    let project_name = meta
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(&name);
    if !migrations.is_empty() {
        ensure_bootstrap_backend(root)?;
        ensure_manifest_bootstrap_capability(&mut manifest)?;
        apply_post_install_bootstrap(
            &mut manifest,
            &crate::tables::database_for(project_id, project_name),
            &migrations,
        )?;
    }
    fs::write(&manifest_path, pretty(&manifest))
        .map_err(|error| format!("写入 {} 失败：{error}", manifest_path.display()))?;
    Ok(guard)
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
            "webxui/package.json",
            "webxui/vite.config.ts",
            "webxui/tsconfig.json",
            "webxui/index.html",
            "webxui/main.ts",
            "webxui/app.css",
            "webxui/lib/App.svelte",
            "webxui/lib/router.svelte.ts",
            "webxui/lib/pages.ts",
            "webxui/pages/home.svelte",
            "webxui/components/.gitkeep",
            "webxui/tests/.gitkeep",
        ] {
            assert!(root.join(path).is_file(), "missing {path}");
        }
        assert!(!root.join("webxui/current.json").exists());
        assert!(!root.join("front").exists());
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["id"], json!("todo"));
        assert_eq!(manifest["ui"]["entry"], json!("index.html"));
        assert_eq!(manifest["capabilities"][0]["name"], json!("ping"));
        assert_eq!(manifest["capabilities"][0]["effect"], json!("read"));
        assert!(manifest["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == json!("state")));
        let package: Value =
            serde_json::from_slice(&fs::read(root.join("webxui/package.json")).unwrap()).unwrap();
        assert!(package["dependencies"]["svelte"].is_string());
        assert!(package["devDependencies"]["vite"].is_string());
        assert!(package["devDependencies"].get("tailwindcss").is_none());
        assert_eq!(package["scripts"]["build"], json!("vite build"));
        let app_css = fs::read_to_string(root.join("webxui/app.css")).unwrap();
        assert!(app_css.contains("./styles/tokens.css"));
        let vite = fs::read_to_string(root.join("webxui/vite.config.ts")).unwrap();
        assert!(vite.contains("base: \"./\""));
        assert!(!vite.contains("tailwindcss"));
        let home = fs::read_to_string(root.join("webxui/pages/home.svelte")).unwrap();
        assert!(home.contains("data-wx-id=\"root\""));
        assert!(home.contains("bind:value={data.name}"));
        let build: Value = serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
        assert_eq!(build["build"]["command"][0], json!("sh"));
        let script = fs::read_to_string(root.join("build.sh")).unwrap();
        assert!(script.contains("pnpm install"));
        assert!(script.contains("pnpm run build"));
        assert!(!script.contains("front/"));
        assert!(script.find("pnpm run build").unwrap() < script.find("cargo build").unwrap());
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
    fn install_builtin_components_copies_kit_and_keeps_user_edits() {
        let root = temp_root("kit");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold(&root, &app).unwrap();
        let paths = crate::components::Paths {
            web: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("package")
                .join("payload")
                .join("web"),
            data: temp_root("kit-data"),
        };
        let copied = install_builtin_components(&root, &paths).unwrap();
        assert!(copied > 100, "expected builtin kit files, copied {copied}");
        assert!(root.join("webxui/components/Button.svelte").is_file());
        assert!(root.join("webxui/components/Button.component.json").is_file());
        assert!(root.join("webxui/components/accessibility.ts").is_file());
        assert!(root.join("webxui/shared/text-value.ts").is_file());
        assert!(root.join("webxui/styles/tokens.css").is_file());
        assert!(root.join("webxui/lib/webxui/host-sdk.ts").is_file());
        let sdk = fs::read_to_string(root.join("webxui/lib/webxui/host-sdk.ts")).unwrap();
        assert!(sdk.contains("createHostSdk"));
        assert!(sdk.contains("./http"));
        assert!(root.join("webxui/lib/webxui/http.ts").is_file());
        assert!(root.join("webxui/lib/webxui/json.ts").is_file());
        assert!(root.join("webxui/lib/webxui/index.ts").is_file());
        assert!(root.join("webxui/lib/webxui/page-action.ts").is_file());
        let page_action =
            fs::read_to_string(root.join("webxui/lib/webxui/page-action.ts")).unwrap();
        assert!(page_action.contains("createPageAction"));
        assert!(page_action.contains("resolveDataRefs"));
        assert!(page_action.contains("decodeLiteralValue"));
        let sdk_index =
            fs::read_to_string(root.join("webxui/lib/webxui/index.ts")).unwrap();
        assert!(sdk_index.contains("./page-action"));
        let manifest: Value = serde_json::from_slice(
            &fs::read(root.join("webxui/components/Button.component.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["format"], json!("webxui.component/1"));
        // 旧版 Table 的选择占位 bug 会被升级；用户改写的组件不覆盖。
        fs::write(
            root.join("webxui/components/Table.svelte"),
            "return selectedKeys.map((key) => String(key));\n",
        )
        .unwrap();
        assert_eq!(install_builtin_components(&root, &paths).unwrap(), 1);
        let table = fs::read_to_string(root.join("webxui/components/Table.svelte")).unwrap();
        assert!(table.contains("dataModel 里可能预置空串占位"));
        // 用户已有内容不被覆盖，且再次安装不再新增。
        fs::write(root.join("webxui/components/Button.svelte"), "// user").unwrap();
        let again = install_builtin_components(&root, &paths).unwrap();
        assert_eq!(again, 0);
        assert_eq!(
            fs::read_to_string(root.join("webxui/components/Button.svelte")).unwrap(),
            "// user"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn prepare_build_injects_bootstrap_hook_for_project_migrations() {
        let root = temp_root("postinstall");
        fs::create_dir_all(root.join("webxui")).unwrap();
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold(&root, &app).unwrap();
        fs::create_dir_all(root.join(".webxui")).unwrap();
        fs::write(
            root.join(".webxui/project.json"),
            serde_json::to_vec(&json!({
                "id": "proj-abc",
                "name": "Todo",
                "migrations": [{
                    "version": 1,
                    "name": "create_orders",
                    "tableId": "tbl_1",
                    "sql": "CREATE TABLE \"orders\" (\"id\" TEXT PRIMARY KEY);"
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        let original_main = fs::read(root.join("src/main.rs")).unwrap();
        {
            let _guard = prepare_build(&root, &app).unwrap();
            let manifest: Value =
                serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
            let actions = manifest["hooks"]["postInstall"].as_array().unwrap();
            assert_eq!(actions.len(), 1);
            assert_eq!(actions[0]["call"], json!("bootstrap"));
            assert_eq!(
                actions[0]["arguments"]["database"],
                json!("webxui/todo-proj-abc.db")
            );
            assert_eq!(actions[0]["arguments"]["migrations"][0]["version"], json!(1));
            assert!(actions[0]["arguments"]["migrations"][0].get("tableId").is_none());
            assert!(manifest["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .any(|dep| dep == &json!("turso")));
            assert!(manifest["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|cap| cap["name"] == json!("bootstrap")));
            let main = fs::read_to_string(root.join("src/main.rs")).unwrap();
            assert!(main.contains("fn bootstrap_call"));
            assert!(main.contains("\"bootstrap\" => bootstrap_call"));
            assert!(main.contains("peer: Peer"));
        }
        assert_eq!(fs::read(root.join("src/main.rs")).unwrap(), original_main);
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
        assert!(manifest.get("hooks").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_bootstrap_backend_upgrades_old_template_and_is_idempotent() {
        let root = temp_root("old-backend");
        fs::create_dir_all(root.join("src")).unwrap();
        let old = r#"use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{json, Value};
use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};

struct App {
    data_dir: Option<PathBuf>,
}

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &["ping", "state"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "ping" => ToolOutcome::text("pong".to_string()),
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
        fs::write(root.join("src/main.rs"), old).unwrap();
        ensure_bootstrap_backend(&root).unwrap();
        let once = fs::read_to_string(root.join("src/main.rs")).unwrap();
        assert!(once.contains("use svcd_plugin::{serve, Context, Exit, Peer, Plugin, ToolOutcome};"));
        assert!(once.contains("peer: Peer,"));
        assert!(once.contains("const CAPABILITIES: &'static [&'static str] = &[\"ping\", \"state\", \"bootstrap\"];"));
        assert!(once.contains("fn bootstrap_call(peer: &Peer, arguments: &Value) -> ToolOutcome"));
        assert!(once.contains("\"bootstrap\" => bootstrap_call(&self.peer, arguments),"));
        assert!(once.contains("let peer = context.peer();"));
        assert!(once.contains("serve(context, App { data_dir, peer })"));
        ensure_bootstrap_backend(&root).unwrap();
        assert_eq!(fs::read_to_string(root.join("src/main.rs")).unwrap(), once);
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
