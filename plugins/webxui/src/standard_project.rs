//! WebXUI 标准 spk 工程脚手架（ADR-0075）。
//!
//! 项目根目录就是标准插件工程：`package/` 是唯一打包根（manifest + 前端代码），
//! `src/main.rs` 是 Rust 后端，`webxui/` 是 Vite + Svelte 5 前端工程根（样式使用项目现有 CSS/内置组件），
//! `build.json`/`build.sh` 是标准构建脚本。有页面的项目先执行 Vite 构建写入
//! `package/payload/web`，再 cargo 构建后端；无页面/headless 项目跳过前端，不要求 Node/pnpm。
//! 打包交给 `plugin bundle`；运行时都不依赖 Node。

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

const BACKEND_MAIN: &str = r#"//! 标准 spk 工程的 Rust 后端入口。
//!
//! 通用能力（ping/state/bootstrap）由 webxui-app-runtime 提供；
//! 自定义能力可在这里包装 Runtime 实现自己的 Plugin 扩展。

use webxui_app_runtime::{serve, Context, Exit, Runtime};

fn main() -> Exit {
    let context = Context::from_env();
    let app = Runtime::new(&context);
    serve(context, app)
}
"#;

const SDK_GIT_URL: &str = "https://github.com/webxxxxx/plugins";
const SDK_GIT_REV: &str = "ab9b07e4efa04ed3ce40acef851b29ef9c9c879d";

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

const ENTRY_PAGE_TS: &str = r#"// 由 WebXUI 发布构建写入的默认入口页（无 hash 时打开）。
export const ENTRY_PAGE = "home";
"#;

const EMPTY_ENTRY_PAGE_TS: &str = r#"// 由 WebXUI 发布构建写入的默认入口页（无 hash 时打开）。
export const ENTRY_PAGE = "";
"#;

const OLD_ROUTER_SVELTE_TS: &str = r#"function readRoute(): string {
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

const HOME_FALLBACK_ROUTER_SVELTE_TS: &str = r#"import { ENTRY_PAGE } from "./entry-page";

function readRoute(): string {
  const raw = window.location.hash.replace(/^#\/?/, "");
  return raw || ENTRY_PAGE || "home";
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

const ROUTER_SVELTE_TS: &str = r#"import { ENTRY_PAGE } from "./entry-page";

function readRoute(): string {
  const raw = window.location.hash.replace(/^#\/?/, "");
  return raw || ENTRY_PAGE;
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

const HOME_FALLBACK_APP_SVELTE: &str = r#"<script lang="ts">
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

const APP_SVELTE: &str = r#"<script lang="ts">
  import { pages } from "./pages";
  import { router } from "./router.svelte";

  const Page = $derived(pages[router.page]);
</script>

{#if Page}
  <Page />
{:else if router.page}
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

/// 旧版标准构建脚本：保留精确文本用于迁移和预构建发布识别（ADR-0161）。
const BUILD_SH_LEGACY: &str = r#"#!/bin/sh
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

/// 无页面/headless 项目直接跳过 pnpm/Vite；有页面且非 headless 的项目保持原流程。
const BUILD_SH: &str = r#"#!/bin/sh
# WebXUI 标准 spk 构建脚本（ADR-0075）。
# 用法：sh build.sh <name> <version> <platform>
# 有页面的项目由 Vite 构建到 package/payload/web；无页面/headless 项目跳过前端，
# 不要求 Node/pnpm；运行时不依赖 Node。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$HERE"

WEB_UI=1
if [ "${WEBXUI_NO_WEB_UI:-}" = "1" ]; then
  WEB_UI=0
fi
if [ -f "$HERE/.workbench/project.json" ] && grep -Eq '"headless"[[:space:]]*:[[:space:]]*true' "$HERE/.workbench/project.json"; then
  WEB_UI=0
fi
if [ "$WEB_UI" = "1" ]; then
  HAS_PAGE=0
  for page in "$HERE"/webxui/pages/*.svelte; do
    if [ -f "$page" ]; then
      HAS_PAGE=1
      break
    fi
  done
  if [ "$HAS_PAGE" = "0" ]; then
    WEB_UI=0
  fi
fi

if [ "$WEB_UI" = "0" ]; then
  echo "WebXUI headless/no-page project: skipping frontend build (Node/pnpm not required)" >&2
  rm -rf "$HERE/package/payload/web"
else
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
fi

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

/// ADR-0151：前端由插件内 QuickJS 预构建；发布只复制 `WEBXUI_PREBUILT_WEB` 并编译 cargo。
const PREBUILT_BUILD_SH: &str = r#"#!/bin/sh
# WebXUI 预构建前端发布脚本（ADR-0151）。
set -eu
NAME=$1
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$HERE"
if [ "${WEBXUI_NO_WEB_UI:-}" = "1" ]; then
  rm -rf "$HERE/package/payload/web"
else
  if [ -z "${WEBXUI_PREBUILT_WEB:-}" ] || [ ! -f "$WEBXUI_PREBUILT_WEB/index.html" ]; then
    echo "WebXUI prebuilt frontend is missing" >&2
    exit 1
  fi
  rm -rf "$HERE/package/payload/web"
  mkdir -p "$HERE/package/payload/web"
  cp -R "$WEBXUI_PREBUILT_WEB/." "$HERE/package/payload/web/"
fi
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
        "releases/pending.json",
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
    let kind = scaffold_project_kind(root).unwrap_or_else(|| "simple".to_string());
    ensure_scaffold_for_kind(root, app, &kind)
}

/// 按项目类型补齐脚手架：复杂项目不生成默认首页，简单项目保留默认首页。
pub fn ensure_scaffold_for_kind(
    root: &Path,
    app: &Value,
    kind: &str,
) -> Result<bool, String> {
    ensure_scaffold_inner(root, app, kind != "complex")
}

fn scaffold_project_kind(root: &Path) -> Option<String> {
    let path = root.join(".workbench").join("project.json");
    let bytes = fs::read(path).ok()?;
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    meta.get("kind").and_then(Value::as_str).map(str::to_string)
}

fn scaffold_project_headless(root: &Path) -> bool {
    let path = root.join(".workbench").join("project.json");
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|meta| meta.get("headless").and_then(Value::as_bool))
        .unwrap_or(false)
}

fn has_svelte_pages(root: &Path) -> bool {
    let pages = root.join("webxui").join("pages");
    fs::read_dir(pages)
        .map(|entries| {
            entries.flatten().any(|entry| {
                let path = entry.path();
                path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("svelte")
            })
        })
        .unwrap_or(false)
}

/// 只有存在页面且不是 headless 的项目才向宿主暴露 Web UI。
fn project_exposes_web_ui(root: &Path) -> bool {
    !scaffold_project_headless(root) && has_svelte_pages(root)
}

fn ensure_scaffold_inner(
    root: &Path,
    app: &Value,
    include_default_page: bool,
) -> Result<bool, String> {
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
    let build_script_path = root.join("build.sh");
    match fs::read_to_string(&build_script_path) {
        Ok(current) if is_legacy_standard_build_script(&current) => {
            fs::write(&build_script_path, BUILD_SH.as_bytes())
                .map_err(|error| format!("写入 {} 失败：{error}", build_script_path.display()))?;
        }
        Ok(_) => {}
        Err(_) => {
            created |= write_if_missing(&build_script_path, BUILD_SH.as_bytes())?;
        }
    }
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
    let entry_template = if include_default_page {
        ENTRY_PAGE_TS
    } else {
        EMPTY_ENTRY_PAGE_TS
    };
    created |= write_if_missing(&lib.join("entry-page.ts"), entry_template.as_bytes())?;
    created |= write_if_missing(
        &lib.join("router.svelte.ts"),
        ROUTER_SVELTE_TS.as_bytes(),
    )?;
    created |= write_if_missing(&lib.join("pages.ts"), PAGES_TS.as_bytes())?;
    let pages = root.join("webxui").join("pages");
    fs::create_dir_all(&pages).map_err(|error| format!("创建 {} 失败：{error}", pages.display()))?;
    if include_default_page {
        created |= write_if_missing(&pages.join("home.svelte"), HOME_SVELTE.as_bytes())?;
    }
    let sdk_git = SDK_GIT_URL;
    let sdk_rev = SDK_GIT_REV;
    created |= write_if_missing(
        &root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{id}\"\nversion = \"{version}\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\nsvcd-plugin = {{ git = \"{sdk_git}\", rev = \"{sdk_rev}\", package = \"svcd-plugin\" }}\nwebxui-app-runtime = {{ git = \"{sdk_git}\", rev = \"{sdk_rev}\", package = \"webxui-app-runtime\" }}\nserde_json = \"1\"\n\n[[bin]]\nname = \"{id}\"\npath = \"src/main.rs\"\n"
        )
        .as_bytes(),
    )?;
    created |= write_if_missing(&root.join("src").join("main.rs"), BACKEND_MAIN.as_bytes())?;
    created |= write_if_missing(
        &root.join("README.md"),
        format!(
            "# {name}\n\n标准 spk 工程（ADR-0075）。\n\n- `package/manifest.json`：插件声明（能力/入口）\n- `webxui/`：Vite + Svelte 5 前端工程根（`pages/*.svelte` 页面源、`components/*.svelte` 项目组件、`lib/`、`tests/`）；样式使用项目现有 CSS、`styles/` 令牌与内置组件样式\n- `src/main.rs`：Rust 后端；标准工程 `src/` 只放后端\n- `build.json` / `build.sh`：有页面的项目先执行 Vite 构建到 `package/payload/web`，再构建 Rust 后端；无页面/headless 项目跳过前端，不要求 Node/pnpm；运行时不依赖 Node\n\n页面交互使用标准 Svelte 事件与宿主模块 SDK；业务持久化走项目后端 `state` 能力，临时 UI 状态用 Svelte runes + sessionStorage；不使用旧声明式动作协议、旧 UI 状态桥或 window 全局状态桥。\n"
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
        if project_exposes_web_ui(root) && root.join("webxui").join("index.html").is_file() {
            manifest["ui"] = json!({ "type": "web", "entry": "index.html" });
        }
        created |= write_if_missing(&manifest_path, &pretty(&manifest))?;
    }
    Ok(created)
}

/// 脚手架默认首页的源码，仅供迁移识别与测试使用。
pub(crate) fn default_home_page_source() -> &'static str {
    HOME_SVELTE
}

fn normalize_line_endings(source: &str) -> String {
    source.replace("\r\n", "\n")
}

/// 只删除仍与脚手架模板完全一致的 `home.svelte`；用户改写过的页面保留。
pub fn remove_generated_home_page(root: &Path) -> Result<bool, String> {
    let path = root.join("webxui").join("pages").join("home.svelte");
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("读取 {} 失败：{error}", path.display())),
    };
    if normalize_line_endings(&source) != normalize_line_endings(HOME_SVELTE) {
        return Ok(false);
    }
    fs::remove_file(&path).map_err(|error| format!("删除 {} 失败：{error}", path.display()))?;
    Ok(true)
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

/// 发布构建前的临时改动（manifest 版本/身份、template.build vendor 改写的 Cargo.toml、
/// build.json 的工具链环境）；drop 时恢复，避免发布把只读版本号或构建环境写进工作区。
pub struct BuildGuard {
    backups: Vec<(PathBuf, Option<Vec<u8>>)>,
}

/// 发布 hook 使用的工具链发现结果；只注入到本次构建的 build.json，
/// 不修改系统 PATH 或 svcd 服务配置。
#[derive(Default)]
struct BuildToolchain {
    dirs: Vec<PathBuf>,
    cargo_home: Option<PathBuf>,
    rustup_home: Option<PathBuf>,
}

fn push_tool_dir(dirs: &mut Vec<PathBuf>, dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    let duplicate = dirs.iter().any(|existing| {
        if cfg!(windows) {
            existing
                .to_string_lossy()
                .eq_ignore_ascii_case(&dir.to_string_lossy())
        } else {
            existing == dir
        }
    });
    if !duplicate {
        dirs.push(dir.to_path_buf());
    }
}

fn has_cargo_bin(dir: &Path) -> bool {
    ["cargo.exe", "cargo"].iter().any(|name| dir.join(name).is_file())
}

/// 从 `<cargo_home>/bin` 反推 CARGO_HOME，并寻找同级 rustup 家目录。
fn infer_rust_homes(bin_dir: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let cargo_home = if bin_dir.file_name().and_then(|name| name.to_str()) == Some("bin") {
        bin_dir.parent().map(Path::to_path_buf)
    } else {
        None
    };
    let rustup_home = cargo_home.as_ref().and_then(|home| {
        let parent = home.parent()?;
        ["rustup", ".rustup"]
            .iter()
            .map(|name| parent.join(name))
            .find(|candidate| candidate.is_dir())
    });
    (cargo_home, rustup_home)
}

fn build_toolchain() -> BuildToolchain {
    let mut toolchain = BuildToolchain::default();
    // 复用编辑器/构建侧已有的 node/pnpm 目录发现：PATH、NPM_HOME 等环境变量、
    // 标准安装目录以及 Node 安装目录的同级目录。
    let node_dirs = crate::svelte_pages::build_tool_dirs();
    for dir in &node_dirs {
        push_tool_dir(&mut toolchain.dirs, dir);
    }
    let mut cargo_candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if has_cargo_bin(&dir) {
                cargo_candidates.push(dir);
            }
        }
    }
    if let Some(value) = std::env::var_os("CARGO_HOME").filter(|value| !value.is_empty()) {
        cargo_candidates.push(PathBuf::from(value).join("bin"));
    }
    for key in ["HOME", "USERPROFILE"] {
        if let Some(value) = std::env::var_os(key).filter(|value| !value.is_empty()) {
            cargo_candidates.push(PathBuf::from(value).join(".cargo").join("bin"));
        }
    }
    // 用户级工具链与 Node 分目录安装时，常位于同一开发根目录下（如
    // `D:\soft\nodejs` 与 `D:\soft\rust\cargo\bin`）。
    for dir in &node_dirs {
        if let Some(parent) = dir.parent() {
            cargo_candidates.push(parent.join("rust").join("cargo").join("bin"));
            cargo_candidates.push(parent.join("cargo").join("bin"));
        }
    }
    if cfg!(windows) {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
        if let Ok(entries) = fs::read_dir(PathBuf::from(format!("{drive}\\Users"))) {
            for entry in entries.filter_map(Result::ok) {
                cargo_candidates.push(entry.path().join(".cargo").join("bin"));
            }
        }
    }
    if let Some(bin) = cargo_candidates.into_iter().find(|dir| has_cargo_bin(dir)) {
        push_tool_dir(&mut toolchain.dirs, &bin);
        let (inferred_cargo, inferred_rustup) = infer_rust_homes(&bin);
        toolchain.cargo_home = std::env::var_os("CARGO_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or(inferred_cargo);
        toolchain.rustup_home = std::env::var_os("RUSTUP_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or(inferred_rustup);
    } else {
        if let Some(value) = std::env::var_os("CARGO_HOME").filter(|value| !value.is_empty()) {
            let home = PathBuf::from(value);
            push_tool_dir(&mut toolchain.dirs, &home.join("bin"));
            toolchain.cargo_home = Some(home);
        }
        if let Some(value) = std::env::var_os("RUSTUP_HOME").filter(|value| !value.is_empty()) {
            toolchain.rustup_home = Some(PathBuf::from(value));
        }
    }
    toolchain
}

/// 把发现到的工具目录和环境写入 build.json 的 `build.env["*"]`；
/// 保留项目已有的命令与其他 env 键。
fn merge_build_toolchain_env(
    recipe: &mut Value,
    toolchain: &BuildToolchain,
    process_path: Option<&std::ffi::OsStr>,
) -> Result<bool, String> {
    if toolchain.dirs.is_empty()
        && toolchain.cargo_home.is_none()
        && toolchain.rustup_home.is_none()
    {
        return Ok(false);
    }
    let Some(object) = recipe.as_object_mut() else {
        return Ok(false);
    };
    let Some(build) = object.get_mut("build") else {
        return Ok(false);
    };
    let Some(build_object) = build.as_object_mut() else {
        return Err("build.json: build 必须是对象".to_string());
    };
    let env_value = build_object.entry("env").or_insert_with(|| json!({}));
    let Some(env) = env_value.as_object_mut() else {
        return Err("build.json: build.env 必须是对象".to_string());
    };
    let star_value = env.entry("*").or_insert_with(|| json!({}));
    let Some(star) = star_value.as_object_mut() else {
        return Err("build.json: build.env.* 必须是对象".to_string());
    };
    let existing_path = star
        .get("PATH")
        .and_then(Value::as_str)
        .map(std::ffi::OsString::from)
        .or_else(|| process_path.map(|path| path.to_os_string()));
    let mut entries: Vec<PathBuf> = Vec::new();
    for dir in &toolchain.dirs {
        if !entries.iter().any(|existing| existing == dir) {
            entries.push(dir.clone());
        }
    }
    if let Some(path) = existing_path {
        for dir in std::env::split_paths(&path) {
            if dir.as_os_str().is_empty() || entries.iter().any(|existing| existing == &dir) {
                continue;
            }
            entries.push(dir);
        }
    }
    if !entries.is_empty() {
        let joined = std::env::join_paths(&entries)
            .map_err(|error| format!("构建工具链 PATH 无效：{error}"))?;
        star.insert(
            "PATH".to_string(),
            Value::String(joined.to_string_lossy().to_string()),
        );
    }
    if let Some(cargo_home) = &toolchain.cargo_home {
        if !star.contains_key("CARGO_HOME") {
            star.insert(
                "CARGO_HOME".to_string(),
                Value::String(cargo_home.to_string_lossy().to_string()),
            );
        }
    }
    if let Some(rustup_home) = &toolchain.rustup_home {
        if !star.contains_key("RUSTUP_HOME") {
            star.insert(
                "RUSTUP_HOME".to_string(),
                Value::String(rustup_home.to_string_lossy().to_string()),
            );
        }
    }
    Ok(true)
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


fn managed_dependency_prefix(line: &str, name: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with(&format!("{name} ="))
        || trimmed.starts_with(&format!("{name}="))
}

fn ensure_cargo_git_dependencies(root: &Path, include_runtime: bool) -> Result<(), String> {
    let path = root.join("Cargo.toml");
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    let svcd = format!(
        "svcd-plugin = {{ git = \"{}\", rev = \"{}\", package = \"svcd-plugin\" }}",
        SDK_GIT_URL, SDK_GIT_REV
    );
    let runtime = format!(
        "webxui-app-runtime = {{ git = \"{}\", rev = \"{}\", package = \"webxui-app-runtime\" }}",
        SDK_GIT_URL, SDK_GIT_REV
    );
    let had_svcd = text.lines().any(|line| managed_dependency_prefix(line, "svcd-plugin"));
    let had_runtime = text.lines().any(|line| managed_dependency_prefix(line, "webxui-app-runtime"));
    let mut lines: Vec<String> = Vec::new();
    let mut inserted = false;
    for line in text.lines() {
        if managed_dependency_prefix(line, "svcd-plugin")
            || managed_dependency_prefix(line, "webxui-app-runtime")
        {
            continue;
        }
        lines.push(line.to_string());
        if line.trim() == "[dependencies]" && !inserted {
            let add_svcd = had_svcd || include_runtime;
            let add_runtime = had_runtime || include_runtime;
            if add_svcd {
                lines.push(svcd.clone());
            }
            if add_runtime {
                lines.push(runtime.clone());
            }
            inserted = true;
        }
    }
    if !inserted {
        lines.push(String::new());
        lines.push("[dependencies]".to_string());
        lines.push(svcd);
        lines.push(runtime);
    }
    let mut next = lines.join("\n");
    next.push('\n');
    fs::write(&path, next).map_err(|error| format!("写入 {} 失败：{error}", path.display()))
}

fn is_standard_backend_template(source: &str) -> bool {
    if !source.contains("fn state_call(")
        || !source.contains("fn state_path(")
        || !source.contains("impl Plugin for App {")
    {
        return false;
    }
    let caps = source.lines().find_map(|line| {
        let trimmed = line.trim();
        trimmed
            .strip_prefix("const CAPABILITIES: &'static [&'static str] = &[")
            .and_then(|rest| rest.strip_suffix("];"))
            .map(|rest| rest.replace(' ', ""))
    });
    matches!(caps.as_deref(), Some("\"ping\",\"state\"") | Some("\"ping\",\"state\",\"bootstrap\""))
        || caps.is_none()
}

/// 把已知的脚手架后端迁移为 webxui-app-runtime 薄入口；返回是否识别为模板。
fn migrate_template_backend(root: &Path) -> Result<bool, String> {
    let path = root.join("src").join("main.rs");
    if !path.is_file() {
        return Ok(false);
    }
    let source = fs::read_to_string(&path)
        .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?
        .replace("\r\n", "\n");
    if source.contains("webxui_app_runtime::Runtime")
        || source.contains("use webxui_app_runtime::")
        || source.contains("Runtime::new(&context)")
    {
        ensure_cargo_git_dependencies(root, true)?;
        return Ok(true);
    }
    if !is_standard_backend_template(&source) {
        return Ok(false);
    }
    fs::write(&path, BACKEND_MAIN)
        .map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
    ensure_cargo_git_dependencies(root, true)?;
    Ok(true)
}

/// 发布前的标准后端准备：模板迁移为薄 runtime 入口；自定义后端必须自行提供
/// bootstrap 能力（有表迁移时）。
fn ensure_bootstrap_backend(root: &Path) -> Result<(), String> {
    if migrate_template_backend(root)? {
        return Ok(());
    }
    ensure_cargo_git_dependencies(root, false)?;
    let path = root.join("src").join("main.rs");
    let source = fs::read_to_string(&path).unwrap_or_default();
    if source.contains("\"bootstrap\"") || source.contains("fn bootstrap_call") {
        return Ok(());
    }
    Err(format!(
        "标准项目自定义后端 {} 未提供 bootstrap 能力；请实现 bootstrap（可复用 webxui_app_runtime::Runtime）或改为默认模板后重新发布",
        path.display()
    ))
}

/// 源码导出前准备：模板升级为薄入口并带上 runtime crate，保证导出后可直接构建。
pub fn ensure_source_backend(root: &Path) -> Result<(), String> {
    if !migrate_template_backend(root)? {
        ensure_cargo_git_dependencies(root, false)?;
    }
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

/// 旧项目 router/App 升级为新模板（无隐式 home）；用户改写过的不动。
fn ensure_entry_page_support(root: &Path) -> Result<(), String> {
    let lib = root.join("webxui").join("lib");
    let router = lib.join("router.svelte.ts");
    if let Ok(current) = fs::read_to_string(&router) {
        let current = current.replace("\r\n", "\n");
        if current == OLD_ROUTER_SVELTE_TS || current == HOME_FALLBACK_ROUTER_SVELTE_TS {
            fs::write(&router, ROUTER_SVELTE_TS)
                .map_err(|error| format!("写入 {} 失败：{error}", router.display()))?;
        }
    }
    let app = lib.join("App.svelte");
    if let Ok(current) = fs::read_to_string(&app) {
        if current.replace("\r\n", "\n") == HOME_FALLBACK_APP_SVELTE {
            fs::write(&app, APP_SVELTE)
                .map_err(|error| format!("写入 {} 失败：{error}", app.display()))?;
        }
    }
    let entry = lib.join("entry-page.ts");
    if !entry.is_file() {
        fs::create_dir_all(&lib)
            .map_err(|error| format!("创建 {} 失败：{error}", lib.display()))?;
        fs::write(&entry, ENTRY_PAGE_TS)
            .map_err(|error| format!("写入 {} 失败：{error}", entry.display()))?;
    }
    Ok(())
}

fn write_entry_page(root: &Path, app: &Value) -> Result<(), String> {
    let entry_page = app
        .get("entryPage")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let lib = root.join("webxui").join("lib");
    fs::create_dir_all(&lib)
        .map_err(|error| format!("创建 {} 失败：{error}", lib.display()))?;
    let path = lib.join("entry-page.ts");
    let source = format!(
        "// 由 WebXUI 发布构建写入的默认入口页（无 hash 时打开）。\nexport const ENTRY_PAGE = {};\n",
        serde_json::to_string(entry_page).map_err(|error| error.to_string())?
    );
    fs::write(&path, source).map_err(|error| format!("写入 {} 失败：{error}", path.display()))
}

fn is_database_source_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("svelte" | "ts" | "js" | "mjs" | "json")
    )
}

/// 发布构建时临时把开发库引用替换为应用发布库；BuildGuard 在构建结束后恢复。
fn rewrite_database_sources_for_build(
    root: &Path,
    guard: &mut BuildGuard,
    development: &str,
    published: &str,
) -> Result<usize, String> {
    if development.is_empty() || development == published {
        return Ok(0);
    }
    fn visit(
        dir: &Path,
        guard: &mut BuildGuard,
        development: &str,
        published: &str,
        changed: &mut usize,
    ) -> Result<(), String> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("读取 {} 失败：{error}", dir.display())),
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if matches!(
                    name.as_str(),
                    "node_modules" | "dist" | ".vite" | ".git" | "tests" | "public" | "target" | "out"
                ) {
                    continue;
                }
                visit(&path, guard, development, published, changed)?;
                continue;
            }
            if !path.is_file() || !is_database_source_file(&path) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            if !text.contains(development) {
                continue;
            }
            guard.backups.push((path.clone(), Some(text.as_bytes().to_vec())));
            let next = text.replace(development, published);
            fs::write(&path, next)
                .map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
            *changed += 1;
        }
        Ok(())
    }
    let mut changed = 0;
    visit(&root.join("webxui"), guard, development, published, &mut changed)?;
    Ok(changed)
}

fn shell_quote_fragment(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\"'\"'"))
}

/// 把原 `build.command` 渲染成 shell 片段，并把 {name}/{version}/{platform}
/// 转成交给临时 wrapper 的三个位置参数。
fn recipe_command_line(args: &[String]) -> Result<String, String> {
    if args.is_empty() {
        return Err("build.json: build.command 不能为空".to_string());
    }
    let mut words = Vec::with_capacity(args.len());
    for arg in args {
        if arg.is_empty() {
            words.push("''".to_string());
            continue;
        }
        let mut out = String::new();
        let mut rest = arg.as_str();
        while !rest.is_empty() {
            let mut found: Option<(usize, &str)> = None;
            for token in ["{name}", "{version}", "{platform}"] {
                if let Some(index) = rest.find(token) {
                    if found.is_none_or(|(current, _)| index < current) {
                        found = Some((index, token));
                    }
                }
            }
            match found {
                Some((index, token)) => {
                    if index > 0 {
                        out.push_str(&shell_quote_fragment(&rest[..index]));
                    }
                    out.push_str(match token {
                        "{name}" => "\"$1\"",
                        "{version}" => "\"$2\"",
                        _ => "\"$3\"",
                    });
                    rest = &rest[index + token.len()..];
                }
                None => {
                    out.push_str(&shell_quote_fragment(rest));
                    break;
                }
            }
        }
        words.push(out);
    }
    Ok(words.join(" "))
}

/// 无页面项目没有宿主 Web UI：在临时构建配方末尾删除前端的 payload/web。
/// 宿主 `plugin bundle` 会在 manifest 缺少 ui 时根据 payload/web 自动补
/// `ui:{"type":"web"}`，因此只在 manifest 去 ui 还不够，发布包也不能带 Web
/// 产物。原 build command 被临时 wrapper 包住，失败时不会执行删除步骤。
fn inject_no_ui_build_recipe(
    root: &Path,
    recipe: &mut Value,
    guard: &mut BuildGuard,
) -> Result<(), String> {
    let command = recipe
        .get("build")
        .and_then(|build| build.get("command"))
        .and_then(Value::as_array)
        .ok_or_else(|| "build.json: 缺少 build.command，无法移除无页面 Web UI 产物".to_string())?;
    let args: Vec<String> = command
        .iter()
        .enumerate()
        .map(|(index, value)| {
            value
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("build.json: build.command[{index}] 必须是字符串"))
        })
        .collect::<Result<_, _>>()?;
    let command_line = recipe_command_line(&args)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let script_name = format!(".webxui-no-ui-build-{}-{stamp}.sh", std::process::id());
    let script_path = root.join(&script_name);
    let script = format!(
        "#!/bin/sh\n# WebXUI 无页面发布：执行原构建命令后移除未声明的 Web UI 产物。\nset -eu\nHERE=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\ncd \"$HERE\"\n{command_line}\nrm -rf \"$HERE/package/payload/web\"\n"
    );
    fs::write(&script_path, script)
        .map_err(|error| format!("写入 {} 失败：{error}", script_path.display()))?;
    guard.backups.push((script_path, None));
    let build = recipe
        .get_mut("build")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "build.json: 缺少 build 对象，无法移除无页面 Web UI 产物".to_string())?;
    build.insert(
        "command".to_string(),
        json!(["sh", script_name, "{name}", "{version}", "{platform}"]),
    );
    Ok(())
}

fn inject_prebuilt_frontend_recipe(
    root: &Path,
    recipe: &mut Value,
    guard: &mut BuildGuard,
    prebuilt: &Path,
) -> Result<(), String> {
    if !prebuilt.join("index.html").is_file() {
        return Err(format!(
            "预构建前端缺少 index.html：{}",
            prebuilt.display()
        ));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let script_name = format!(".webxui-prebuilt-build-{}-{stamp}.sh", std::process::id());
    let script_path = root.join(&script_name);
    fs::write(&script_path, PREBUILT_BUILD_SH)
        .map_err(|error| format!("写入 {} 失败：{error}", script_path.display()))?;
    guard.backups.push((script_path, None));
    let build = recipe
        .get_mut("build")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "build.json: 缺少 build 对象，无法启用预构建前端".to_string())?;
    build.insert(
        "command".to_string(),
        json!(["sh", script_name, "{name}", "{version}", "{platform}"]),
    );
    let env = build
        .entry("env")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| "build.json: build.env 必须是对象".to_string())?;
    let star = env
        .entry("*")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| "build.json: build.env.* 必须是对象".to_string())?;
    star.insert(
        "WEBXUI_PREBUILT_WEB".to_string(),
        Value::String(prebuilt.to_string_lossy().replace('\\', "/")),
    );
    if !project_exposes_web_ui(root) {
        star.insert(
            "WEBXUI_NO_WEB_UI".to_string(),
            Value::String("1".to_string()),
        );
    }
    Ok(())
}

/// 准备标准工程构建：补齐脚手架，把发布计划里的版本/身份写进 package manifest。
pub fn prepare_build(root: &Path, app: &Value) -> Result<BuildGuard, String> {
    ensure_scaffold(root, app)?;
    ensure_entry_page_support(root)?;
    write_entry_page(root, app)?;
    let manifest_path = root.join("package").join("manifest.json");
    let cargo_path = root.join("Cargo.toml");
    let main_path = root.join("src").join("main.rs");
    let manifest_backup = fs::read(&manifest_path).ok();
    let cargo_backup = fs::read(&cargo_path).ok();
    let main_backup = fs::read(&main_path).ok();
    let mut guard = BuildGuard {
        backups: vec![
            (manifest_path.clone(), manifest_backup),
            (cargo_path, cargo_backup),
            (main_path, main_backup),
        ],
    };
    // 所有标准项目（含无数据表迁移的旧项目）都切到 git 依赖，确保 template.build
    // 不再把 sdk/ 复制进项目；BuildGuard 在发布结束后恢复工作区原文件。
    ensure_source_backend(root)?;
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
    let has_index = root.join("webxui").join("index.html").is_file()
        || root.join("package").join("payload").join("web").join("index.html").is_file();
    if project_exposes_web_ui(root) && has_index {
        manifest["ui"] = json!({ "type": "web", "entry": "index.html" });
    } else if let Some(object) = manifest.as_object_mut() {
        object.remove("ui");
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
    let development_database = crate::tables::database_for(project_id, project_name);
    let published_database = crate::publish::published_database(&id);
    rewrite_database_sources_for_build(
        root,
        &mut guard,
        &development_database,
        &published_database,
    )?;
    if !migrations.is_empty() {
        ensure_bootstrap_backend(root)?;
        ensure_manifest_bootstrap_capability(&mut manifest)?;
        apply_post_install_bootstrap(
            &mut manifest,
            &published_database,
            &migrations,
        )?;
    }
    fs::write(&manifest_path, pretty(&manifest))
        .map_err(|error| format!("写入 {} 失败：{error}", manifest_path.display()))?;
    let build_recipe_path = root.join("build.json");
    if build_recipe_path.is_file() {
        let original = fs::read(&build_recipe_path)
            .map_err(|error| format!("读取 {} 失败：{error}", build_recipe_path.display()))?;
        let mut recipe: Value = serde_json::from_slice(&original)
            .map_err(|error| format!("{} 不是 JSON：{error}", build_recipe_path.display()))?;
        let toolchain = build_toolchain();
        let process_path = std::env::var_os("PATH");
        let mut changed =
            merge_build_toolchain_env(&mut recipe, &toolchain, process_path.as_deref())?;
        if !project_exposes_web_ui(root) {
            inject_no_ui_build_recipe(root, &mut recipe, &mut guard)?;
            changed = true;
        }
        if changed {
            guard
                .backups
                .push((build_recipe_path.clone(), Some(original)));
            fs::write(&build_recipe_path, pretty(&recipe))
                .map_err(|error| format!("写入 {} 失败：{error}", build_recipe_path.display()))?;
        }
    }
    Ok(guard)
}

/// 在 `prepare_build` 已经完成源码改写与 guard 建立之后，把临时 build.json 换成
/// “复制预构建前端 + cargo 构建”，不调用 pnpm/Vite；guard drop 时恢复。
/// 必须在 prepare_build 之后调用，预构建产物才使用已改写的发布库引用。
pub fn apply_prebuilt_frontend_recipe(
    root: &Path,
    guard: &mut BuildGuard,
    prebuilt: &Path,
) -> Result<(), String> {
    let build_recipe_path = root.join("build.json");
    let current = fs::read(&build_recipe_path)
        .map_err(|error| format!("读取 {} 失败：{error}", build_recipe_path.display()))?;
    let mut recipe: Value = serde_json::from_slice(&current)
        .map_err(|error| format!("{} 不是 JSON：{error}", build_recipe_path.display()))?;
    if !guard
        .backups
        .iter()
        .any(|(path, _)| path == &build_recipe_path)
    {
        guard
            .backups
            .push((build_recipe_path.clone(), Some(current)));
    }
    inject_prebuilt_frontend_recipe(root, &mut recipe, guard, prebuilt)?;
    fs::write(&build_recipe_path, pretty(&recipe))
        .map_err(|error| format!("写入 {} 失败：{error}", build_recipe_path.display()))
}

/// 预构建前端模式会绕过项目 build.sh；新旧标准生成脚本都保证没有用户自定义构建
/// 步骤，其他情况交给 Vite/Node 回退或明确报错。
pub fn has_standard_build_script(root: &Path) -> bool {
    let Ok(actual) = fs::read_to_string(root.join("build.sh")) else {
        return false;
    };
    let actual = normalized_build_script(&actual);
    actual == normalized_build_script(BUILD_SH)
        || actual == normalized_build_script(BUILD_SH_LEGACY)
}

fn normalized_build_script(text: &str) -> String {
    text.replace("\r\n", "\n").trim_end().to_string()
}

fn is_legacy_standard_build_script(text: &str) -> bool {
    normalized_build_script(text) == normalized_build_script(BUILD_SH_LEGACY)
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
        assert!(script.contains("WEBXUI_NO_WEB_UI"));
        assert!(script.contains("\"headless\""));
        assert!(script.contains("webxui/pages/*.svelte"));
        assert!(!script.contains("front/"));
        assert!(script.find("pnpm run build").unwrap() < script.find("cargo build").unwrap());
        let readme = fs::read_to_string(root.join("README.md")).unwrap();
        assert!(readme.contains("无页面/headless 项目跳过前端"));
        let router = fs::read_to_string(root.join("webxui/lib/router.svelte.ts")).unwrap();
        assert!(router.contains("ENTRY_PAGE"));
        assert_eq!(router, ROUTER_SVELTE_TS);
        let entry = fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap();
        assert!(entry.contains("\"home\""), "{entry}");
        let app_svelte = fs::read_to_string(root.join("webxui/lib/App.svelte")).unwrap();
        assert_eq!(app_svelte, APP_SVELTE);
        let backend = fs::read_to_string(root.join("src/main.rs")).unwrap();
        assert!(backend.contains("use webxui_app_runtime::{"));
        assert!(backend.contains("Runtime::new(&context)"));
        let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("webxui-app-runtime = { git = \"https://github.com/webxxxxx/plugins\""));
        assert!(!cargo.contains("../../sdk/rust"));

        let preserved = "// user backend\n";
        fs::write(root.join("src/main.rs"), preserved).unwrap();
        assert!(!ensure_scaffold(&root, &app).unwrap());
        assert_eq!(fs::read_to_string(root.join("src/main.rs")).unwrap(), preserved);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn complex_scaffold_omits_default_page_and_preserves_existing_pages() {
        let root = temp_root("complex-scaffold");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0", "desc": "待办"});
        assert!(ensure_scaffold_for_kind(&root, &app, "complex").unwrap());
        assert!(!root.join("webxui/pages/home.svelte").exists());
        assert!(root.join("webxui/lib/App.svelte").is_file());
        assert!(root.join("webxui/pages").is_dir());
        let manifest: Value = serde_json::from_slice(
            &fs::read(root.join("package/manifest.json")).unwrap(),
        )
        .unwrap();
        assert!(manifest.get("ui").is_none(), "{manifest}");
        let entry = fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap();
        assert_eq!(entry, EMPTY_ENTRY_PAGE_TS);
        let router = fs::read_to_string(root.join("webxui/lib/router.svelte.ts")).unwrap();
        assert!(!router.contains("home"), "{router}");
        let app_svelte = fs::read_to_string(root.join("webxui/lib/App.svelte")).unwrap();
        assert!(!app_svelte.contains("pages.home"), "{app_svelte}");

        let page = root.join("webxui/pages/dashboard.svelte");
        fs::write(&page, "<main>看板</main>").unwrap();
        assert!(!ensure_scaffold_for_kind(&root, &app, "complex").unwrap());
        assert_eq!(fs::read_to_string(&page).unwrap(), "<main>看板</main>");
        assert!(!root.join("webxui/pages/home.svelte").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scaffold_reads_project_kind_and_skips_home_only_for_complex() {
        let root = temp_root("complex-detect");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        fs::create_dir_all(root.join(".workbench")).unwrap();
        let meta = root.join(".workbench/project.json");
        fs::write(&meta, serde_json::to_vec_pretty(&json!({"kind": "complex"})).unwrap()).unwrap();
        ensure_scaffold(&root, &app).unwrap();
        assert!(!root.join("webxui/pages/home.svelte").exists());

        fs::write(&meta, serde_json::to_vec_pretty(&json!({"kind": "simple"})).unwrap()).unwrap();
        ensure_scaffold(&root, &app).unwrap();
        assert!(root.join("webxui/pages/home.svelte").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_build_does_not_restore_default_page_for_complex_project() {
        let root = temp_root("complex-publish-home");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold_for_kind(&root, &app, "complex").unwrap();
        fs::create_dir_all(root.join(".workbench")).unwrap();
        fs::write(
            root.join(".workbench/project.json"),
            serde_json::to_vec_pretty(&json!({
                "kind": "complex",
                "id": "proj-complex",
                "name": "Todo",
                "default_page_migrated": true
            }))
            .unwrap(),
        )
        .unwrap();
        {
            let _guard = prepare_build(&root, &app).unwrap();
        }
        assert!(!root.join("webxui/pages/home.svelte").exists());
        let entry = fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap();
        assert_eq!(entry, EMPTY_ENTRY_PAGE_TS);
        let router = fs::read_to_string(root.join("webxui/lib/router.svelte.ts")).unwrap();
        assert_eq!(router, ROUTER_SVELTE_TS);
        let app_svelte = fs::read_to_string(root.join("webxui/lib/App.svelte")).unwrap();
        assert_eq!(app_svelte, APP_SVELTE);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_build_sets_manifest_ui_only_for_pageful_non_headless_projects() {
        let root = temp_root("manifest-ui");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold_for_kind(&root, &app, "complex").unwrap();
        fs::create_dir_all(root.join(".workbench")).unwrap();
        let meta_path = root.join(".workbench/project.json");
        let manifest_path = root.join("package/manifest.json");
        let add_ui = || {
            let mut manifest: Value =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            manifest["ui"] = json!({"type": "web", "entry": "index.html"});
            fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        };
        let write_meta = |headless: bool| {
            fs::write(
                &meta_path,
                serde_json::to_vec_pretty(&json!({"kind": "complex", "headless": headless}))
                    .unwrap(),
            )
            .unwrap();
        };

        // 无页面：旧 manifest 里的 ui 在发布快照中移除。
        add_ui();
        write_meta(false);
        {
            let _guard = prepare_build(&root, &app).unwrap();
            let prepared: Value =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            assert!(prepared.get("ui").is_none(), "{prepared}");
        }
        // guard 释放后恢复源 manifest 原字节。
        let restored: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        assert_eq!(restored["ui"]["entry"], json!("index.html"));

        // 有页面且非 headless：发布快照写入 ui。
        fs::write(root.join("webxui/pages/dashboard.svelte"), "<main>看板</main>").unwrap();
        write_meta(false);
        {
            let _guard = prepare_build(&root, &app).unwrap();
            let prepared: Value =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            assert_eq!(prepared["ui"]["entry"], json!("index.html"), "{prepared}");
        }

        // headless 即使有页面也不声明 ui。
        add_ui();
        write_meta(true);
        {
            let _guard = prepare_build(&root, &app).unwrap();
            let prepared: Value =
                serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
            assert!(prepared.get("ui").is_none(), "{prepared}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_build_wraps_no_ui_build_and_removes_web_payload() {
        let root = temp_root("no-ui-build");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold_for_kind(&root, &app, "complex").unwrap();
        fs::create_dir_all(root.join(".workbench")).unwrap();
        fs::write(
            root.join(".workbench/project.json"),
            serde_json::to_vec_pretty(&json!({"kind": "complex", "headless": true})).unwrap(),
        )
        .unwrap();
        fs::write(
            root.join("build.json"),
            serde_json::to_vec_pretty(&json!({
                "build": {"command": ["sh", "-c", "printf built > built-marker.txt"]}
            }))
            .unwrap(),
        )
        .unwrap();
        fs::create_dir_all(root.join("package/payload/web")).unwrap();
        fs::write(root.join("package/payload/web/index.html"), "<html></html>").unwrap();

        let script_name;
        {
            let _guard = prepare_build(&root, &app).unwrap();
            let recipe: Value =
                serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
            let command = recipe["build"]["command"].as_array().unwrap();
            assert_eq!(command[0], json!("sh"));
            script_name = command[1].as_str().unwrap().to_string();
            assert!(
                script_name.starts_with(".webxui-no-ui-build-"),
                "{script_name}"
            );
            let script = fs::read_to_string(root.join(&script_name)).unwrap();
            assert!(
                script.contains("rm -rf \"$HERE/package/payload/web\""),
                "{script}"
            );
            assert!(
                script.contains("'sh' '-c' 'printf built > built-marker.txt'"),
                "{script}"
            );
            let status = std::process::Command::new("sh")
                .arg(root.join(&script_name))
                .args(["todo", "0.1.0", "x86_64-pc-windows-msvc"])
                .current_dir(&root)
                .status()
                .expect("run wrapper");
            assert!(status.success(), "wrapper failed");
            assert!(root.join("built-marker.txt").is_file());
            assert!(!root.join("package/payload/web").exists());
        }
        let restored: Value =
            serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
        assert_eq!(restored["build"]["command"][1], json!("-c"));
        assert!(!root.join(&script_name).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prebuilt_frontend_recipe_skips_web_for_no_ui_projects() {
        let root = temp_root("prebuilt-no-ui");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold_for_kind(&root, &app, "complex").unwrap();
        fs::create_dir_all(root.join(".workbench")).unwrap();
        fs::write(
            root.join(".workbench/project.json"),
            serde_json::to_vec_pretty(&json!({"kind": "complex", "headless": true})).unwrap(),
        )
        .unwrap();
        let prebuilt = root.join("prebuilt-web");
        fs::create_dir_all(&prebuilt).unwrap();
        fs::write(prebuilt.join("index.html"), "<div id=\"app\"></div>").unwrap();
        let script_name;
        {
            let mut guard = prepare_build(&root, &app).unwrap();
            apply_prebuilt_frontend_recipe(&root, &mut guard, &prebuilt).unwrap();
            let recipe: Value =
                serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
            assert_eq!(recipe["build"]["env"]["*"]["WEBXUI_NO_WEB_UI"], json!("1"));
            script_name = recipe["build"]["command"][1]
                .as_str()
                .unwrap()
                .to_string();
            let script = fs::read_to_string(root.join(&script_name)).unwrap();
            assert!(script.contains("WEBXUI_NO_WEB_UI"), "{script}");
            assert!(
                script.contains("rm -rf \"$HERE/package/payload/web\""),
                "{script}"
            );
        }
        assert!(!root.join(&script_name).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_build_upgrades_legacy_entry_templates_and_keeps_custom_ones() {
        let root = temp_root("legacy-entry");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold_for_kind(&root, &app, "complex").unwrap();
        fs::write(
            root.join("webxui/lib/entry-page.ts"),
            "// 由 WebXUI 发布构建写入的默认入口页（无 hash 时打开）。\nexport const ENTRY_PAGE = \"home\";\n",
        )
        .unwrap();
        fs::write(
            root.join("webxui/lib/router.svelte.ts"),
            HOME_FALLBACK_ROUTER_SVELTE_TS,
        )
        .unwrap();
        fs::write(
            root.join("webxui/lib/App.svelte"),
            HOME_FALLBACK_APP_SVELTE,
        )
        .unwrap();
        {
            let _guard = prepare_build(&root, &app).unwrap();
        }
        assert_eq!(
            fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap(),
            EMPTY_ENTRY_PAGE_TS
        );
        assert_eq!(
            fs::read_to_string(root.join("webxui/lib/router.svelte.ts")).unwrap(),
            ROUTER_SVELTE_TS
        );
        assert_eq!(
            fs::read_to_string(root.join("webxui/lib/App.svelte")).unwrap(),
            APP_SVELTE
        );

        let custom_router = "// user router\n";
        let custom_app = "<!-- user app -->\n";
        fs::write(root.join("webxui/lib/router.svelte.ts"), custom_router).unwrap();
        fs::write(root.join("webxui/lib/App.svelte"), custom_app).unwrap();
        {
            let _guard = prepare_build(&root, &app).unwrap();
        }
        assert_eq!(
            fs::read_to_string(root.join("webxui/lib/router.svelte.ts")).unwrap(),
            custom_router
        );
        assert_eq!(
            fs::read_to_string(root.join("webxui/lib/App.svelte")).unwrap(),
            custom_app
        );
        assert_eq!(
            fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap(),
            EMPTY_ENTRY_PAGE_TS
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_generated_home_page_only_removes_untouched_template() {
        let root = temp_root("remove-home-template");
        let home = root.join("webxui/pages/home.svelte");
        fs::create_dir_all(home.parent().unwrap()).unwrap();
        fs::write(&home, HOME_SVELTE.replace('\n', "\r\n")).unwrap();
        assert!(remove_generated_home_page(&root).unwrap());
        assert!(!home.exists());
        assert!(!remove_generated_home_page(&root).unwrap());

        fs::write(&home, "<main data-wx-id=\"root\">我的首页</main>\n").unwrap();
        assert!(!remove_generated_home_page(&root).unwrap());
        assert_eq!(
            fs::read_to_string(&home).unwrap(),
            "<main data-wx-id=\"root\">我的首页</main>\n"
        );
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
        let page_path = root.join("webxui/pages/home.svelte");
        let original_page = "<CrudBlock database=\"webxui/todo-proj-abc.db\" />\n";
        fs::write(&page_path, original_page).unwrap();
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
                json!("webxui/apps/todo.db")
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
            assert!(main.contains("use webxui_app_runtime::{"));
            let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
            assert!(cargo.contains("webxui-app-runtime = { git ="));
            assert!(!root.join("sdk/rust/webxui-app-runtime/src/lib.rs").is_file());
            let page = fs::read_to_string(&page_path).unwrap();
            assert!(page.contains("webxui/apps/todo.db"), "{page}");
            assert!(!page.contains("webxui/todo-proj-abc.db"), "{page}");
        }
        assert_eq!(fs::read(root.join("src/main.rs")).unwrap(), original_main);
        assert_eq!(fs::read_to_string(&page_path).unwrap(), original_page);
        let manifest: Value =
            serde_json::from_slice(&fs::read(root.join("package/manifest.json")).unwrap()).unwrap();
        assert!(manifest.get("hooks").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_bootstrap_backend_upgrades_old_template_and_is_idempotent() {
        let root = temp_root("old-backend");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\n\n[dependencies]\nsvcd-plugin = { path = \"../../sdk/rust\" }\nserde_json = \"1\"\n",
        )
        .unwrap();
        let old = r#"use std::fs;
use std::path::{Path, PathBuf};
use serde_json::{json, Value};
use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};

struct App {
    data_dir: Option<PathBuf>,
}

fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("state").join("state.json")
}

fn state_call(_data_dir: Option<&Path>, _arguments: &Value) -> ToolOutcome {
    ToolOutcome::error("unused")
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
        assert!(once.contains("use webxui_app_runtime::{"));
        assert!(!once.contains("fn state_call"));
        let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("webxui-app-runtime = { git = \"https://github.com/webxxxxx/plugins\""));
        assert!(!cargo.contains("../../sdk/rust"));
        ensure_bootstrap_backend(&root).unwrap();
        assert_eq!(fs::read_to_string(root.join("src/main.rs")).unwrap(), once);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_backend_is_not_overwritten_and_requires_bootstrap() {
        let root = temp_root("custom-backend");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\n\n[dependencies]\nsvcd-plugin = { path = \"../../sdk/rust\" }\n",
        )
        .unwrap();
        let custom = "// user backend\nfn main() {}\n";
        fs::write(root.join("src/main.rs"), custom).unwrap();
        assert!(ensure_bootstrap_backend(&root).is_err());
        assert_eq!(fs::read_to_string(root.join("src/main.rs")).unwrap(), custom);
        let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("svcd-plugin = { git = \"https://github.com/webxxxxx/plugins\""));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_build_writes_selected_entry_page_and_upgrades_router() {
        let root = temp_root("entry-page");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold(&root, &app).unwrap();
        fs::write(
            root.join("webxui/lib/router.svelte.ts"),
            OLD_ROUTER_SVELTE_TS,
        )
        .unwrap();
        {
            let _guard = prepare_build(
                &root,
                &json!({"id": "todo", "name": "任务", "version": "0.1.1", "entryPage": "baidu"}),
            )
            .unwrap();
            let entry = fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap();
            assert!(entry.contains("\"baidu\""));
            let router = fs::read_to_string(root.join("webxui/lib/router.svelte.ts")).unwrap();
            assert_eq!(router, ROUTER_SVELTE_TS);
        }
        // 入口页是持久配置，不随 BuildGuard 恢复；router 升级也保留。
        let entry = fs::read_to_string(root.join("webxui/lib/entry-page.ts")).unwrap();
        assert!(entry.contains("\"baidu\""));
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

    #[test]
    fn build_toolchain_env_merges_into_recipe_without_losing_custom_keys() {
        let mut recipe = json!({
            "build": {
                "command": ["sh", "build.sh", "{name}", "{version}", "{platform}"],
                "artifact": "out/{name}",
                "env": {
                    "*": {
                        "CUSTOM": "keep",
                        "PATH": "/old/bin",
                        "CARGO_HOME": "/custom/cargo"
                    },
                    "x86_64-pc-windows-msvc": { "PLATFORM_FLAG": "keep" }
                }
            }
        });
        let toolchain = BuildToolchain {
            dirs: vec![
                PathBuf::from("/tools/pnpm"),
                PathBuf::from("/tools/cargo/bin"),
            ],
            cargo_home: Some(PathBuf::from("/inferred/cargo")),
            rustup_home: Some(PathBuf::from("/inferred/rustup")),
        };
        assert!(merge_build_toolchain_env(
            &mut recipe,
            &toolchain,
            Some(std::ffi::OsStr::new("/system/bin"))
        )
        .unwrap());
        let star = &recipe["build"]["env"]["*"];
        let path = star["PATH"].as_str().unwrap();
        assert!(path.starts_with("/tools/pnpm"), "{path}");
        assert!(path.contains("/old/bin"), "{path}");
        assert!(!path.contains("/system/bin"), "{path}");
        assert_eq!(star["CUSTOM"], json!("keep"));
        assert_eq!(star["CARGO_HOME"], json!("/custom/cargo"));
        assert_eq!(star["RUSTUP_HOME"], json!("/inferred/rustup"));
        assert_eq!(
            recipe["build"]["env"]["x86_64-pc-windows-msvc"]["PLATFORM_FLAG"],
            json!("keep")
        );
        assert_eq!(
            recipe["build"]["command"],
            json!(["sh", "build.sh", "{name}", "{version}", "{platform}"])
        );
    }

    #[test]
    fn infer_rust_homes_finds_cargo_and_sibling_rustup() {
        let root = temp_root("rust-homes");
        let bin = root.join("rust").join("cargo").join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(root.join("rust").join("rustup")).unwrap();
        let (cargo, rustup) = infer_rust_homes(&bin);
        assert_eq!(cargo, Some(root.join("rust").join("cargo")));
        assert_eq!(rustup, Some(root.join("rust").join("rustup")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_build_restores_build_recipe_after_guard() {
        let root = temp_root("build-env-guard");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold(&root, &app).unwrap();
        let recipe = json!({
            "build": {
                "command": ["sh", "build.sh"],
                "artifact": "out/{name}",
                "env": { "*": { "CUSTOM": "keep" } }
            }
        });
        let before = pretty(&recipe);
        fs::write(root.join("build.json"), &before).unwrap();
        {
            let _guard = prepare_build(&root, &app).unwrap();
            let current: Value =
                serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
            assert_eq!(current["build"]["env"]["*"]["CUSTOM"], json!("keep"));
            assert_eq!(current["build"]["command"], json!(["sh", "build.sh"]));
        }
        assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn apply_prebuilt_frontend_recipe_skips_node_and_guard_restores_it() {
        let root = temp_root("prebuilt");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold(&root, &app).unwrap();
        let before = fs::read(root.join("build.json")).unwrap();
        let prebuilt = root.join("prebuilt-web");
        fs::create_dir_all(&prebuilt).unwrap();
        fs::write(prebuilt.join("index.html"), "<div id=\"app\"></div>").unwrap();
        let script_name;
        {
            let mut guard = prepare_build(&root, &app).unwrap();
            apply_prebuilt_frontend_recipe(&root, &mut guard, &prebuilt).unwrap();
            let recipe: Value =
                serde_json::from_slice(&fs::read(root.join("build.json")).unwrap()).unwrap();
            let command = recipe["build"]["command"].as_array().unwrap();
            assert_eq!(command[0], json!("sh"));
            script_name = command[1].as_str().unwrap().to_string();
            assert!(script_name.starts_with(".webxui-prebuilt-build-"));
            assert_eq!(recipe["build"]["env"]["*"]["WEBXUI_PREBUILT_WEB"],
                json!(prebuilt.to_string_lossy().replace('\\', "/")));
            assert!(recipe["build"]["env"]["*"]
                .get("WEBXUI_NO_WEB_UI")
                .is_none());
            let script = fs::read_to_string(root.join(&script_name)).unwrap();
            assert!(script.contains("WEBXUI_PREBUILT_WEB"));
            assert!(script.contains("cargo build --release --target"));
            assert!(!script.contains("pnpm"));
        }
        assert_eq!(fs::read(root.join("build.json")).unwrap(), before);
        assert!(!root.join(&script_name).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn standard_build_script_detection_rejects_custom_scripts() {
        let root = temp_root("standard-build-script");
        let app = json!({"id": "todo", "name": "任务", "version": "0.1.0"});
        ensure_scaffold(&root, &app).unwrap();
        assert!(has_standard_build_script(&root));
        fs::write(root.join("build.sh"), BUILD_SH_LEGACY).unwrap();
        assert!(
            has_standard_build_script(&root),
            "旧版标准 build.sh 仍应被识别，保证预构建前端路径不回退"
        );
        ensure_scaffold(&root, &app).unwrap();
        let upgraded = fs::read_to_string(root.join("build.sh")).unwrap();
        assert_eq!(
            normalized_build_script(&upgraded),
            normalized_build_script(BUILD_SH),
            "旧版标准脚本应升级为带 headless/no-page 判定的新版"
        );
        fs::write(root.join("build.sh"), "#!/bin/sh\necho custom\n").unwrap();
        assert!(!has_standard_build_script(&root));
        ensure_scaffold(&root, &app).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("build.sh")).unwrap(),
            "#!/bin/sh\necho custom\n",
            "用户自定义 build.sh 不能被覆盖"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
