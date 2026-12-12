#!/bin/sh
# 构建 Turso 插件：按目标平台下载固定版本的 tursodb CLI，校验 SHA-256，
# 放进 package/payload/bin，再编译本仓库的 Rust 协议壳。
#
# 官方预编译包覆盖 Linux gnu x86_64/aarch64、macOS x86_64/aarch64 和
# Windows x86_64；musl / armv7 没有官方包，见 README 的平台表。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "turso: $*" >&2; exit 1; }

TURSO_VERSION=0.8.4
BASE="https://github.com/tursodatabase/turso/releases/download/v$TURSO_VERSION"
CACHE="$HERE/out/turso-cache"
DEST="$HERE/package/payload/bin"
mkdir -p "$CACHE" "$DEST" "$HERE/package/payload/licenses"

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" </dev/null | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" </dev/null | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$1" </dev/null | awk '{print $NF}'
    else
        die "找不到 sha256sum / shasum / openssl，无法校验下载"
    fi
}

case "$PLATFORM" in
    x86_64-unknown-linux-gnu)
        ASSET=turso_cli-x86_64-unknown-linux-gnu.tar.xz
        SHA256=8d30a4eb1b9f1d674067cbc13c9f30c33b5448488f1a90e55deafb1c5525793b
        ROOT=turso_cli-x86_64-unknown-linux-gnu
        BIN=tursodb
        KIND=tar
        ;;
    aarch64-unknown-linux-gnu)
        ASSET=turso_cli-aarch64-unknown-linux-gnu.tar.xz
        SHA256=cb1b806a090d422a9809185764fe0d94df594db1f5c8557d1d6cf365908a1086
        ROOT=turso_cli-aarch64-unknown-linux-gnu
        BIN=tursodb
        KIND=tar
        ;;
    x86_64-apple-darwin)
        ASSET=turso_cli-x86_64-apple-darwin.tar.xz
        SHA256=471de7fcb579f643128822bc4a747d2860d688aed7cf26d35fdabb7f27b1c7e3
        ROOT=turso_cli-x86_64-apple-darwin
        BIN=tursodb
        KIND=tar
        ;;
    aarch64-apple-darwin)
        ASSET=turso_cli-aarch64-apple-darwin.tar.xz
        SHA256=2325937bf6883eb5d4966f4f71fc27597c18f161b70e2d84ff011f082adedb6a
        ROOT=turso_cli-aarch64-apple-darwin
        BIN=tursodb
        KIND=tar
        ;;
    x86_64-pc-windows-msvc)
        ASSET=turso_cli-x86_64-pc-windows-msvc.zip
        SHA256=23790a5266e318f78ec859f940e96330936e94a0d19dc6b2ecc9777b05bdcbe9
        ROOT=turso_cli-x86_64-pc-windows-msvc
        BIN=tursodb.exe
        KIND=zip
        ;;
    *)
        die "Turso 没有 $PLATFORM 的官方包；支持 linux gnu x86_64/aarch64、macOS x86_64/aarch64、Windows x86_64（musl 与 armv7 要从源码编）"
        ;;
esac

ARCHIVE="$CACHE/$ASSET"
if [ ! -f "$ARCHIVE" ] || [ "$(sha256_of "$ARCHIVE")" != "$SHA256" ]; then
    echo "turso: 下载 $ASSET（固定 $TURSO_VERSION）…" >&2
    rm -f "$ARCHIVE.part"
    curl -fL --http1.1 --retry 6 --retry-all-errors --retry-delay 3 -C - \
        -o "$ARCHIVE.part" "$BASE/$ASSET" || true
    if [ ! -f "$ARCHIVE.part" ] || [ "$(sha256_of "$ARCHIVE.part")" != "$SHA256" ]; then
        rm -f "$ARCHIVE.part"
        curl -fL --http1.1 --retry 6 --retry-all-errors --retry-delay 3 \
            -o "$ARCHIVE.part" "$BASE/$ASSET"
    fi
    [ "$(sha256_of "$ARCHIVE.part")" = "$SHA256" ] ||
        die "$ASSET 的 SHA-256 不匹配；删除 $ARCHIVE.part 后重试"
    mv "$ARCHIVE.part" "$ARCHIVE"
fi

EXTRACT="$CACHE/$PLATFORM"
rm -rf "$EXTRACT"
mkdir -p "$EXTRACT"
# 归档和落点都用相对名字：Git Bash 的 GNU tar 会把 `D:/...` 当成远程主机，
# PowerShell 反过来不认 `/d/...` 的 MSYS 路径。
case "$KIND" in
    tar)
        ( cd "$CACHE" && tar -xJf "$ASSET" -C "$PLATFORM" ) || die "解不开 $ASSET"
        ;;
    zip)
        if command -v unzip >/dev/null 2>&1; then
            ( cd "$CACHE" && unzip -oq "$ASSET" -d "$PLATFORM" )
        elif command -v powershell.exe >/dev/null 2>&1; then
            ( cd "$CACHE" && powershell.exe -NoProfile -NonInteractive \
                -Command "Expand-Archive -LiteralPath '$ASSET' -DestinationPath '$PLATFORM' -Force" )
        else
            ( cd "$CACHE" && tar -xf "$ASSET" -C "$PLATFORM" ) ||
                die "解不开 $ASSET；装 unzip 或改用 PowerShell"
        fi
        ;;
esac

rm -f "$DEST/tursodb" "$DEST/tursodb.exe"
# tar.xz 里是 `turso_cli-<triple>/tursodb`，Windows 的 zip 是平铺在根上的。
if [ "$KIND" = zip ]; then
    ENGINE_SRC="$EXTRACT/$BIN"
    LICENSE_SRC="$EXTRACT/LICENSE.md"
else
    ENGINE_SRC="$EXTRACT/$ROOT/$BIN"
    LICENSE_SRC="$EXTRACT/$ROOT/LICENSE.md"
fi
[ -f "$ENGINE_SRC" ] || die "$ASSET 里没有 $BIN"
[ -f "$LICENSE_SRC" ] || die "$ASSET 里没有 LICENSE.md"
if [ "$BIN" = tursodb.exe ]; then
    cp "$ENGINE_SRC" "$DEST/tursodb.exe"
else
    install -m 755 "$ENGINE_SRC" "$DEST/tursodb" 2>/dev/null ||
        { cp "$ENGINE_SRC" "$DEST/tursodb"; chmod 755 "$DEST/tursodb"; }
fi
cp "$LICENSE_SRC" "$HERE/package/payload/licenses/TURSO-LICENSE.md"
echo "turso: engine ($PLATFORM) $DEST" >&2

if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed 2>/dev/null | grep -qx "$PLATFORM"; then
    die "当前工具链没有 $PLATFORM 目标：rustup target add $PLATFORM"
fi

# aarch64 gnu 官方包是 glibc；在 x86_64 上交叉编译壳子时需要目标链接器。
if [ "$PLATFORM" = aarch64-unknown-linux-gnu ] && [ "$(uname -m)" != aarch64 ]; then
    command -v aarch64-linux-gnu-gcc >/dev/null 2>&1 ||
        die "交叉编译 aarch64-unknown-linux-gnu 需要 aarch64-linux-gnu-gcc（Debian/Ubuntu: gcc-aarch64-linux-gnu）"
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
fi

cd "$HERE"
cargo build --release --target "$PLATFORM"
mkdir -p "$HERE/out"
case "$PLATFORM" in
    *windows*) cp "$HERE/target/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe" ;;
    *)         cp "$HERE/target/$PLATFORM/release/$NAME" "$HERE/out/$NAME" ;;
esac
echo "turso: wrapper $HERE/out/$NAME" >&2
