#!/bin/sh
# 构建 Svelte 前端并写入 <project>/package/payload/web。
# 用法：sh webxui/build-frontend.sh <project-root>
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=${1:-$(CDPATH= cd -- "$HERE/.." && pwd)}
cd "$HERE"

if ! command -v pnpm >/dev/null 2>&1; then
  echo "WebXUI frontend build requires pnpm (Node.js); install Node/pnpm before building" >&2
  exit 1
fi

if [ -f pnpm-lock.yaml ]; then
  pnpm install --frozen-lockfile
else
  pnpm install
fi
pnpm run build

rm -rf "$ROOT/package/payload/web"
mkdir -p "$ROOT/package/payload/web"
cp -R "$HERE/dist/." "$ROOT/package/payload/web/"
