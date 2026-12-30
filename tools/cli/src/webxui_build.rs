//! WebXUI 标准工程的构建脚本契约与预构建前端打包工具。
//!
//! 这些脚本由 WebXUI 脚手架写入项目；`plugin-tools` 负责识别它们并把页面工程
//! 的前端构建切换到 QuickJS 预构建产物。脚本原文保留在这里，避免多个 crate
//! 各自维护一份并漂移。

use std::fs;
use std::path::Path;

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

pub const STANDARD_BUILD_SH: &str = r#"#!/bin/sh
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

pub const PREBUILT_BUILD_SH: &str = r#"#!/bin/sh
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

pub fn normalized_build_script(text: &str) -> String {
    text.replace("\r\n", "\n").trim_end().to_string()
}

pub fn is_legacy_standard_build_script(text: &str) -> bool {
    normalized_build_script(text) == normalized_build_script(STANDARD_BUILD_SH_LEGACY)
}

pub fn has_standard_build_script(root: &Path) -> bool {
    let Ok(actual) = fs::read_to_string(root.join("build.sh")) else {
        return false;
    };
    let actual = normalized_build_script(&actual);
    actual == normalized_build_script(STANDARD_BUILD_SH)
        || actual == normalized_build_script(STANDARD_BUILD_SH_LEGACY)
}

fn scaffold_project_headless(root: &Path) -> bool {
    let path = root.join(".workbench").join("project.json");
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|meta| meta.get("headless").and_then(Value::as_bool))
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
