#!/bin/sh
# Build webxui for one platform triple.
#
# QuickJS is vendored C compiled by the `cc` crate, so a cross target needs the
# same CC/AR/linker mapping as every other plugin: `tools/cross-env.sh` is the
# single table for that. When the plugin is split into its own repository that
# file is absent, so a native `cargo build` is still enough.
set -eu
NAME=$1
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../.." && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "webxui: $*" >&2; exit 1; }

if [ -f "$REPO/tools/cross-env.sh" ]; then
    # shellcheck disable=SC1091
    . "$REPO/tools/cross-env.sh"
    svcd_cross_apply "$PLATFORM" ||
        die "$SVCD_CROSS_ERROR；宿主机工具链不全就不能编 $PLATFORM"
fi

cd "$HERE"
TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}
cargo build --release --target "$PLATFORM"

mkdir -p "$HERE/out"
case "$PLATFORM" in
*windows*) cp "$TARGET_DIR/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe" ;;
*) cp "$TARGET_DIR/$PLATFORM/release/$NAME" "$HERE/out/$NAME" ;;
esac
echo "webxui: $HERE/out/$NAME" >&2
