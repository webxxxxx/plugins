#!/bin/sh
# Build photocraft: native on the host, or in the repo's rust-cross container
# when SVCD_DOCKER=1. The bridge has no C dependencies; the only cross-specific
# part is the target triple and the linker, which tools/cross-env.sh owns.
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../.." && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "photocraft: $*" >&2; exit 1; }

if [ "${SVCD_DOCKER:-0}" = 1 ] && [ "${SVCD_IN_DOCKER:-0}" != 1 ]; then
    [ -f "$REPO/tools/docker/docker-build.sh" ] || die "SVCD_DOCKER=1 但找不到 tools/docker/docker-build.sh"
    echo "photocraft: docker 里编 $PLATFORM" >&2
    exec sh "$REPO/tools/docker/docker-build.sh" -r "$REPO" -p "$PLATFORM" \
        -w . -n "$NAME" -- \
        sh plugins/photocraft/build.sh "$NAME" "$VERSION" "$PLATFORM"
fi

. "$REPO/tools/cross-env.sh"
svcd_cross_apply "$PLATFORM" ||
    die "$SVCD_CROSS_ERROR；宿主机工具链不全就设 SVCD_DOCKER=1 交给容器"

if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed 2>/dev/null | grep -qx "$PLATFORM"; then
    die "当前工具链没有 $PLATFORM 目标：rustup target add $PLATFORM"
fi

cd "$HERE"
TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}

case "$PLATFORM" in
x86_64-pc-windows-msvc)
    host_is_windows() {
        case "$(uname -s 2>/dev/null || echo unknown)" in
            *_NT-*|MINGW*|MSYS*|CYGWIN*|Windows*) return 0 ;;
            *) return 1 ;;
        esac
    }
    if host_is_windows; then
        cargo build --release --target "$PLATFORM"
    else
        if ! cargo xwin --version >/dev/null 2>&1; then
            echo "photocraft: 非 Windows 宿主编 msvc 需要 cargo-xwin，先装（几分钟）…" >&2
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

# Bundle the prebuilt PhotoCraft CLI and the WebASM site. The download is
# cached in .cache/prebuild; PHOTOCRAFT_PREBUILD_BASE points it at the Qiniu
# mirror, and PHOTOCRAFT_SKIP_PREBUILD=1 skips it for a code-only build.
# Clear the previous platform's payload first so a failed download can never
# ship a stale CLI/web tree.
rm -f "$HERE"/package/payload/bin/photocraft-cli*
rm -rf "$HERE/package/payload/web"
rm -f "$HERE/package/payload/prebuild-info.json"
if [ "${PHOTOCRAFT_SKIP_PREBUILD:-0}" != 1 ]; then
    PYTHON=
    for candidate in python python3; do
        if "$candidate" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 8) else 1)' >/dev/null 2>&1; then
            PYTHON=$candidate
            break
        fi
    done
    [ -n "$PYTHON" ] || die "打包 PhotoCraft 需要 Python 3.8+（或设 PHOTOCRAFT_SKIP_PREBUILD=1 只编桥）"
    # Relative paths: Windows Python cannot resolve MSYS /d/... arguments.
    "$PYTHON" scripts/prepare_payload.py \
        --platform "$PLATFORM" \
        --payload package/payload \
        --cache .cache/prebuild
fi

# The landing page lives outside package/payload so prepare can own the web
# tree (the wasm site's index.html sits at the root of it).
mkdir -p "$HERE/package/payload/web"
cp "$HERE/web/landing.html" "$HERE/package/payload/web/landing.html"

mkdir -p "$HERE/out"
case "$PLATFORM" in
*windows*) cp "$TARGET_DIR/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe" ;;
*) cp "$TARGET_DIR/$PLATFORM/release/$NAME" "$HERE/out/$NAME" ;;
esac
echo "photocraft: $HERE/out/$NAME" >&2
