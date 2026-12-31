#!/bin/sh
# WebXUI C 后端构建脚本（ADR-0165）。
# 用法：sh build.sh <name> <version> <platform>
# 有页面时由前端模板的 webxui/build-frontend.sh 构建前端，再编译 C 后端。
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

CC=${CC:-gcc}
mkdir -p "$HERE/out"
case "$PLATFORM" in
*windows*)
  OUT="$HERE/out/$NAME.exe"
  ;;
*)
  OUT="$HERE/out/$NAME"
  ;;
esac
"$CC" -std=c11 -O2 -Wall -Wextra -I "$HERE/src" -o "$OUT" "$HERE/src/main.c"
