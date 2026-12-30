#!/bin/sh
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

# 预编译引擎 payload：按平台拉取上游 zword-mcp（校验 SHA-256）并带上随包合规文件。
# 下载基址取自环境变量 ZWORD_PREBUILD_DOMAIN / ZWORD_PREBUILD_BASE，也可用
# ZWORD_PREBUILD_BASE 临时指回上游 release；缺域名/缺文件时这一步会失败并提示先镜像。
PYTHON=${PYTHON:-}
if [ -z "$PYTHON" ]; then
  if command -v python3 >/dev/null 2>&1; then
    PYTHON=python3
  elif command -v python >/dev/null 2>&1; then
    PYTHON=python
  else
    echo "prepare_payload.py 需要 Python 3.8+（python3 或 python）" >&2
    exit 1
  fi
fi
"$PYTHON" "$HERE/scripts/prepare_payload.py" --platform "$PLATFORM" --package "$HERE/package"
