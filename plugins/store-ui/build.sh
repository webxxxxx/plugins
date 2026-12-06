#!/bin/sh
# 编 store-ui：宿主上直接编，SVCD_DOCKER=1 时整段丢给 tools/docker 的 rust-cross 镜像。
#
# 代理没有网络依赖：交叉编只需要 Rust target 和对应 linker；容器/工具链入口与其它插件一致。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../.." && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "store-ui: $*" >&2; exit 1; }

# ---- 在容器里编：宿主机只要 docker ----
if [ "${SVCD_DOCKER:-0}" = 1 ] && [ "${SVCD_IN_DOCKER:-0}" != 1 ]; then
    [ -f "$REPO/tools/docker/docker-build.sh" ] || die "SVCD_DOCKER=1 但找不到 tools/docker/docker-build.sh"
    echo "store-ui: docker 里编 $PLATFORM" >&2
    # 项目根钉成仓库根，容器里的 cwd 就是 /work，所以脚本用仓库相对路径
    exec sh "$REPO/tools/docker/docker-build.sh" -r "$REPO" -p "$PLATFORM" \
        -w . -n store-ui -- \
        sh plugins/store-ui/build.sh "$NAME" "$VERSION" "$PLATFORM"
fi

# 交叉工具链的映射只有一份：tools/cross-env.sh 按目标导出 PATH、CC_/CXX_/AR_ 和
# CARGO_TARGET_*_LINKER。认不出来（原生目标）就什么都不做。
. "$REPO/tools/cross-env.sh"
svcd_cross_apply "$PLATFORM" ||
    die "$SVCD_CROSS_ERROR；宿主机工具链不全就设 SVCD_DOCKER=1 交给容器"

# 目标没装时 cargo 只会说 "can't find crate for core"
if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed 2>/dev/null | grep -qx "$PLATFORM"; then
    die "当前工具链没有 $PLATFORM 目标：rustup target add $PLATFORM"
fi

# Windows 宿主直接用本机 MSVC；其他宿主编 msvc 必须走 cargo-xwin。后者会配置
# clang-cl / lld-link 和 MSVC CRT+SDK（含 lib.exe 等价物），否则 ring 的 cc-rs 会
# 把宿主 GCC 当成 msvc 编译器，报 "GNU compiler is not supported" / 找不到 lib.exe。
host_is_windows() {
    case "$(uname -s 2>/dev/null || echo unknown)" in
        *_NT-*|MINGW*|MSYS*|CYGWIN*|Windows*) return 0 ;;
        *) return 1 ;;
    esac
}

cd "$HERE"
# /mnt/d 上直接编会跟 drvfs 较劲；容器里的 CARGO_TARGET_DIR 由 docker-build.sh 指到
# /usr/soft/build_workspace，宿主上就用仓库里的 target/。
TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}

case "$PLATFORM" in
x86_64-pc-windows-msvc)
    if host_is_windows; then
        cargo build --release --target "$PLATFORM"
    else
        if ! cargo xwin --version >/dev/null 2>&1; then
            echo "store-ui: 非 Windows 宿主编 msvc 需要 cargo-xwin，先装（几分钟）…" >&2
            cargo install cargo-xwin --locked ||
                die "cargo-xwin 装不上；可设 SVCD_DOCKER=1 用容器里的工具链"
        fi
        cargo xwin build --release --target "$PLATFORM"
    fi
    ;;
*)
    cargo build --release --target "$PLATFORM"
    ;;
esac

mkdir -p "$HERE/out"
case "$PLATFORM" in
*windows*) cp "$TARGET_DIR/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe" ;;
*) cp "$TARGET_DIR/$PLATFORM/release/$NAME" "$HERE/out/$NAME" ;;
esac
echo "store-ui: $HERE/out/$NAME" >&2
