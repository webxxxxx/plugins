#!/bin/sh
# Build the template core component and bundle the template repository assets
# it carries at runtime. The source of truth stays at the repository root;
# package/ is only the packaging root, so the copied assets are ignored.
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../.." && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "template: $*" >&2; exit 1; }

if [ "${SVCD_DOCKER:-0}" = 1 ] && [ "${SVCD_IN_DOCKER:-0}" != 1 ]; then
    [ -f "$REPO/tools/docker/docker-build.sh" ] || die "SVCD_DOCKER=1 but tools/docker/docker-build.sh is missing"
    exec sh "$REPO/tools/docker/docker-build.sh" -r "$REPO" -p "$PLATFORM" \
        -w . -n template -- sh plugins/template/build.sh "$NAME" "$VERSION" "$PLATFORM"
fi

. "$REPO/tools/cross-env.sh"
svcd_cross_apply "$PLATFORM" || die "$SVCD_CROSS_ERROR"
if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed 2>/dev/null | grep -qx "$PLATFORM"; then
    die "current toolchain has no $PLATFORM target: rustup target add $PLATFORM"
fi

host_is_windows() {
    case "$(uname -s 2>/dev/null || echo unknown)" in
        *_NT-*|MINGW*|MSYS*|CYGWIN*|Windows*) return 0 ;;
        *) return 1 ;;
    esac
}

cd "$HERE"
TARGET_DIR=${CARGO_TARGET_DIR:-$HERE/target}
case "$PLATFORM" in
x86_64-pc-windows-msvc)
    if host_is_windows; then
        cargo build --release --target "$PLATFORM"
    else
        cargo xwin build --release --target "$PLATFORM"
    fi
    ;;
*)
    cargo build --release --target "$PLATFORM"
    ;;
esac

mkdir -p "$HERE/out" "$HERE/package/payload"
case "$PLATFORM" in
*windows*) cp "$TARGET_DIR/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe" ;;
*) cp "$TARGET_DIR/$PLATFORM/release/$NAME" "$HERE/out/$NAME" ;;
esac

# The installed component must create projects with no checkout: ship the
# templates and the SDK trees themselves. Build output inside sdk/ is never
# part of the package.
ASSETS="$HERE/package/payload/template-repo"
rm -rf "$ASSETS"
mkdir -p "$ASSETS/templates" "$ASSETS/sdk"
cp -R "$REPO/templates/." "$ASSETS/templates/"
mkdir -p "$ASSETS/sdk/c" "$ASSETS/sdk/shell" "$ASSETS/sdk/powershell" "$ASSETS/sdk/web" "$ASSETS/sdk/secret" "$ASSETS/sdk/rust"
cp "$REPO/sdk/c/svcd_plugin.h" "$ASSETS/sdk/c/"
cp "$REPO/sdk/shell/svcd-plugin.sh" "$ASSETS/sdk/shell/"
cp "$REPO/sdk/powershell/SvcdPlugin.ps1" "$ASSETS/sdk/powershell/"
cp "$REPO/sdk/web/plugin-ui.mjs" "$REPO/sdk/web/plugin-ui.d.ts" "$ASSETS/sdk/web/"
cp "$REPO/sdk/secret/Cargo.toml" "$REPO/sdk/secret/Cargo.lock" "$ASSETS/sdk/secret/"
cp -R "$REPO/sdk/secret/src" "$ASSETS/sdk/secret/src"
cp "$REPO/sdk/rust/Cargo.toml" "$REPO/sdk/rust/Cargo.lock" "$ASSETS/sdk/rust/"
cp -R "$REPO/sdk/rust/src" "$ASSETS/sdk/rust/src"

echo "template: $HERE/out/$NAME" >&2
