#!/bin/sh
# WebXUI 标准 spk 构建脚本（ADR-0075 / ADR-0165）。
# 用法：sh build.sh <name> <version> <platform>
#
# DeckCraft 的自带 UI 是上游 WebASM 静态站。构建顺序固定为：
#   1) scripts/prepare_payload.py —— 取回并校验 prebuild 资产（上游 CLI + web zip），
#      清空后摊平到 package/payload/web 与 package/payload/bin/deckcraft-cli(.exe)；
#      DECKCRAFT_SKIP_PREBUILD=1 时只写一份最小 index.html 提示页，不下载；
#   2) 前端（仅 webxui/pages/*.svelte 存在时由 webxui/build-frontend.sh 构建）；
#      无页面/headless 项目跳过 Vite，**不删** package/payload/web（那是第 1 步的产物）；
#   3) cargo build 出插件后端二进制（payload/bin/deckcraft(.exe) 的来源）。
# 运行时不依赖 Node。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$HERE"

# ---- 1) prebuild 资产 --------------------------------------------------------
PY=""
for candidate in python3 python py; do
  if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c "import sys" >/dev/null 2>&1; then
    PY=$candidate
    break
  fi
done
if [ -z "$PY" ]; then
  echo "build.sh needs python3 (or python) to run scripts/prepare_payload.py" >&2
  exit 1
fi
"$PY" "$HERE/scripts/prepare_payload.py" --root "$HERE" --platform "$PLATFORM"

# ---- 2) webxui 前端（项目没有 pages/*.svelte 时跳过） --------------------------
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
  echo "WebXUI headless/no-page project: skipping frontend build (Node/pnpm not required); keeping package/payload/web as prepared" >&2
else
  if [ ! -f "$HERE/webxui/build-frontend.sh" ]; then
    echo "WebXUI frontend template has no webxui/build-frontend.sh" >&2
    exit 1
  fi
  sh "$HERE/webxui/build-frontend.sh" "$HERE"
fi

# ---- 3) 插件后端二进制 ------------------------------------------------------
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
