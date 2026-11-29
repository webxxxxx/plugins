#!/bin/sh
# 编 ddns：宿主机上直接编，SVCD_DOCKER=1 时整段丢给 tools/docker 的 rust-cross 镜像。
#
# ureq 走 rustls，rustls 用 ring，ring 里带 C 和一小段汇编，所以交叉编不能只
# `rustup target add`：C 那一半仍然要用目标平台的 cc，否则编出宿主机格式的目标文件、
# 链接时才炸。映射只有一份，在 tools/cross-env.sh。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../.." && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "ddns: $*" >&2; exit 1; }

# ---- 在容器里编：宿主机只要 docker ----
if [ "${SVCD_DOCKER:-0}" = 1 ] && [ "${SVCD_IN_DOCKER:-0}" != 1 ]; then
    [ -f "$REPO/tools/docker/docker-build.sh" ] || die "SVCD_DOCKER=1 但找不到 tools/docker/docker-build.sh"
    echo "ddns: docker 里编 $PLATFORM" >&2
    exec sh "$REPO/tools/docker/docker-build.sh" -r "$REPO" -p "$PLATFORM" \
        -w . -n ddns -- \
        sh plugins/ddns/build.sh "$NAME" "$VERSION" "$PLATFORM"
fi

# 原生目标（windows-msvc、apple-darwin）这里什么都不做。
. "$REPO/tools/cross-env.sh"
svcd_cross_apply "$PLATFORM" ||
    die "$SVCD_CROSS_ERROR；宿主机工具链不全就设 SVCD_DOCKER=1 交给容器"

if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed 2>/dev/null | grep -qx "$PLATFORM"; then
    die "当前工具链没有 $PLATFORM 目标：rustup target add $PLATFORM"
fi

cd "$HERE"
TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}

cargo build --release --target "$PLATFORM"

mkdir -p "$HERE/out"
case "$PLATFORM" in
*windows*) cp "$TARGET_DIR/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe" ;;
*)         cp "$TARGET_DIR/$PLATFORM/release/$NAME" "$HERE/out/$NAME" ;;
esac
echo "ddns: $HERE/out/$NAME" >&2
