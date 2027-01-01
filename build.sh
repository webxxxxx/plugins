#!/bin/sh
# WebXUI 标准 spk 构建脚本（ADR-0075 / ADR-0165）。
# 用法：sh build.sh <name> <version> <platform>
# 有页面的项目由前端模板的 webxui/build-frontend.sh 构建到 package/payload/web；
# 无页面/headless 项目跳过前端，不要求 Node/pnpm；运行时不依赖 Node。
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
  if [ ! -f "$HERE/webxui/build-frontend.sh" ]; then
    echo "WebXUI frontend template has no webxui/build-frontend.sh" >&2
    exit 1
  fi
  sh "$HERE/webxui/build-frontend.sh" "$HERE"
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
