#!/bin/sh
# PdfCraft 打包脚本（ADR-0075 / ADR-0165 + 本项目 ADR：WebASM 站占 payload/web 根）。
# 用法：sh build.sh <name> <version> <platform>
# 顺序固定：
#   1) scripts/prepare_payload.py —— 按 prebuild.json 取件、校 sha256/size、摊平上游
#      WebASM 站到 package/payload/web 根、把上游 CLI 落到 package/payload/bin；
#   2) 前端步骤 —— 本项目是自带 UI（self_hosted_ui）：没有 webxui/pages/*.svelte 时
#      只跳过 Vite，**不删 package/payload/web**、不覆写第 1 步的产物；
#   3) cargo build --release --target <platform> → 拷到 out/{name}。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$HERE"

# --- 1/3 prebuild payload -----------------------------------------------------
# 缺 python 就报错退出：静默跳过会让包里既没有 WebASM 站也没有上游 CLI。
# 探测要真的跑一次版本检查：Windows 的 Git bash 里 `python3` 常常只是个跑不起来的
# 占位 shim（这里实测 exit 49），盲信 `command -v` 会把构建打死在半路。
pick_python() {
  for candidate in ${PYTHON:-} python3 python py; do
    [ -n "$candidate" ] || continue
    if command -v "$candidate" >/dev/null 2>&1 &&
      "$candidate" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 8) else 1)' >/dev/null 2>&1; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  return 1
}
PYTHON=$(pick_python || true)
if [ -z "$PYTHON" ]; then
  echo "build.sh: 找不到可用的 Python 3.8+（试过 python3 / python / py）：scripts/prepare_payload.py 跑不了，" >&2
  echo "build.sh: 包里会缺 WebASM 站与上游 pdfcraft-cli，构建中止（不静默跳过）" >&2
  exit 1
fi
echo "build: [1/3] prepare_payload.py --platform $PLATFORM (interpreter: $PYTHON)" >&2
"$PYTHON" "$HERE/scripts/prepare_payload.py" --root "$HERE" --platform "$PLATFORM"

# --- 2/3 frontend (self-hosted UI: skip Vite, keep package/payload/web) --------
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

if [ "$WEB_UI" = "1" ]; then
  if [ ! -f "$HERE/webxui/build-frontend.sh" ]; then
    echo "WebXUI frontend template has no webxui/build-frontend.sh" >&2
    exit 1
  fi
  echo "build: [2/3] webxui/build-frontend.sh" >&2
  sh "$HERE/webxui/build-frontend.sh" "$HERE"
else
  # 自带 UI 项目：这里只是不跑 Vite。package/payload/web 是第 1 步摊平出来的
  # WebASM 站，绝不能 rm -rf（模板旧行为会把 ui.entry 删干净）。
  echo "build: [2/3] no webxui/pages/*.svelte (or headless / WEBXUI_NO_WEB_UI=1): skipping the Vite frontend build, keeping package/payload/web as prepare_payload.py left it (Node/pnpm not required)" >&2
fi

# --- 3/3 rust backend ---------------------------------------------------------
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}
echo "build: [3/3] cargo build --release --target $PLATFORM" >&2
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
