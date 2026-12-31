//! WebXUI 标准工程的构建脚本契约与预构建前端打包工具。
//!
//! 当前标准后端构建脚本（`templates/webxui/backends/*/project/build.sh`）都接受
//! `WEBXUI_NO_WEB_UI=1` 并在有页面时调用前端 helper；`plugin-tools` 识别这些脚本后
//! 用 QuickJS 预构建前端，再经通用 wrapper 执行原标准脚本的后端步骤。旧版 Rust
//! 脚本（`STANDARD_BUILD_SH_LEGACY`）继续用 cargo 专用 wrapper 识别和升级。

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use serde_json::Value;

pub const STANDARD_BUILD_SH_LEGACY: &str = r#"#!/bin/sh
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

pub const STANDARD_BUILD_SH: &str =
    include_str!(concat!(env!("OUT_DIR"), "/webxui_standard_build_sh.txt"));

const STANDARD_BUILD_SCRIPTS_JSON: &str =
    include_str!(concat!(env!("OUT_DIR"), "/webxui_standard_build_scripts.json"));

/// 当前标准后端脚本：执行它时传 `WEBXUI_NO_WEB_UI=1` 跳过前端步骤，构建结束后再放回
/// QuickJS 预构建的前端。
pub const PREBUILT_BUILD_SH: &str = r#"#!/bin/sh
# WebXUI 预构建前端发布脚本（ADR-0166）。
# 标准后端 build.sh 在 WEBXUI_NO_WEB_UI=1 时跳过自己的前端步骤；
# 这里执行后端构建，再把 QuickJS 预构建前端放回 package/payload/web。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$HERE"
if [ "${WEBXUI_NO_WEB_UI:-}" = "1" ]; then
  PREBUILT=
else
  PREBUILT=${WEBXUI_PREBUILT_WEB:-}
  if [ -z "$PREBUILT" ] || [ ! -f "$PREBUILT/index.html" ]; then
    echo "WebXUI prebuilt frontend is missing" >&2
    exit 1
  fi
fi
WEBXUI_NO_WEB_UI=1 sh "$HERE/build.sh" "$NAME" "$VERSION" "$PLATFORM"
if [ -n "$PREBUILT" ]; then
  rm -rf "$HERE/package/payload/web"
  mkdir -p "$HERE/package/payload/web"
  cp -R "$PREBUILT/." "$HERE/package/payload/web/"
else
  rm -rf "$HERE/package/payload/web"
fi
"#;

/// 旧版 Rust 标准脚本不识别 `WEBXUI_NO_WEB_UI`，因此仍用 bypass 脚本直接执行 cargo。
pub const PREBUILT_LEGACY_BUILD_SH: &str = r#"#!/bin/sh
# WebXUI 旧版 Rust 标准脚本的预构建前端发布脚本（ADR-0151）。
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildScriptKind {
    Current,
    Legacy,
    Custom,
}

fn standard_build_scripts() -> &'static [String] {
    static SCRIPTS: OnceLock<Vec<String>> = OnceLock::new();
    SCRIPTS
        .get_or_init(|| {
            serde_json::from_str::<Vec<String>>(STANDARD_BUILD_SCRIPTS_JSON)
                .expect("内嵌的 WebXUI 标准 backend build.sh 列表损坏")
        })
        .as_slice()
}

pub fn normalized_build_script(text: &str) -> String {
    text.replace("\r\n", "\n").trim_end().to_string()
}

pub fn is_legacy_standard_build_script(text: &str) -> bool {
    normalized_build_script(text) == normalized_build_script(STANDARD_BUILD_SH_LEGACY)
}

pub fn build_script_kind(root: &Path) -> BuildScriptKind {
    let Ok(actual) = fs::read_to_string(root.join("build.sh")) else {
        return BuildScriptKind::Custom;
    };
    let actual = normalized_build_script(&actual);
    if actual == normalized_build_script(STANDARD_BUILD_SH_LEGACY) {
        return BuildScriptKind::Legacy;
    }
    if actual == normalized_build_script(STANDARD_BUILD_SH)
        || standard_build_scripts()
            .iter()
            .any(|script| normalized_build_script(script) == actual)
    {
        return BuildScriptKind::Current;
    }
    BuildScriptKind::Custom
}

pub fn has_standard_build_script(root: &Path) -> bool {
    !matches!(build_script_kind(root), BuildScriptKind::Custom)
}

fn scaffold_project_headless(root: &Path) -> bool {
    let path = root.join(".workbench").join("project.json");
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|meta| meta.get("headless").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// 项目是否保留自带 UI（payload/WebASM）；它与 headless 的“无 UI”互斥。
pub fn scaffold_project_self_hosted_ui(root: &Path) -> bool {
    let path = root.join(".workbench").join("project.json");
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|meta| meta.get("self_hosted_ui").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn has_svelte_pages(root: &Path) -> bool {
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
pub fn project_exposes_web_ui(root: &Path) -> bool {
    !scaffold_project_headless(root) && has_svelte_pages(root)
}
