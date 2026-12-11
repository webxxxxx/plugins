#!/bin/sh
# 构建 Obscura 离线镜像插件。
#
# 每个平台下载固定版本、固定 SHA-256 的 Obscura 官方包，只取 CLI（不取
# obscura-worker），再编译本仓库的 Rust 协议壳。页面渲染、JS 执行和截图都在
# Obscura 进程里完成，宿主不需要 Python / Node / Chromium。
#
# 官方包覆盖：Linux x86_64 / aarch64（glibc 2.35+）、macOS Intel / Apple
# Silicon、Windows x86_64。Windows 包里的 vcruntime DLL 会一起放进 payload。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "obscura: $*" >&2; exit 1; }

case "$PLATFORM" in
    x86_64-unknown-linux-gnu)
        ASSET=obscura-x86_64-linux.tar.gz
        SHA256=c96b3997f6a9993b113d3f680d4c0799583dace51bc6329803b34d9ec9c71b25
        KIND=tar
        ;;
    aarch64-unknown-linux-gnu)
        ASSET=obscura-aarch64-linux.tar.gz
        SHA256=ef709abd0ebe8f1c777c8bf6b143420a9469a4982e3426f3eb626adcf029a527
        KIND=tar
        ;;
    x86_64-apple-darwin)
        ASSET=obscura-x86_64-macos.tar.gz
        SHA256=0d5a69b6a6cdecb3632df354962fe539f51640b8e0b8f79476a9134ceab817ef
        KIND=tar
        ;;
    aarch64-apple-darwin)
        ASSET=obscura-aarch64-macos.tar.gz
        SHA256=4b3dbc9326c935954c6e7f7f119d5e0919b7e9c8647e713f415b87bd036813ca
        KIND=tar
        ;;
    x86_64-pc-windows-msvc)
        ASSET=obscura-x86_64-windows.zip
        SHA256=3f0b770e5eee4aa2f3de8c0fff871cab47f5ec3c315312f7659b420acc9554e9
        KIND=zip
        ;;
    *)
        die "Obscura 没有 $PLATFORM 的官方构建；支持 linux x86_64/aarch64、macOS x86_64/aarch64、Windows x86_64"
        ;;
esac

[ -f "$HERE/package/payload/licenses/Obscura-LICENSE" ] ||
    die "缺少 package/payload/licenses/Obscura-LICENSE（Apache-2.0 全文）"
[ -f "$HERE/package/payload/licenses/NotoSansSC-OFL.txt" ] ||
    die "缺少 package/payload/licenses/NotoSansSC-OFL.txt（OFL 全文）"

URL="https://github.com/h4ckf0r0day/obscura/releases/download/v0.2.9/$ASSET"
CACHE_DIR="$HERE/out/obscura-cache"
CACHE="$CACHE_DIR/$ASSET"
EXTRACT="$CACHE_DIR/$PLATFORM"
mkdir -p "$CACHE_DIR" "$HERE/package/payload/bin" "$HERE/package/payload/fonts"

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$1" | awk '{print $NF}'
    else
        die "找不到 sha256sum / shasum / openssl，无法校验 Obscura 下载"
    fi
}

if [ -f "$CACHE" ] && [ "$(sha256_of "$CACHE")" = "$SHA256" ]; then
    :
else
    echo "obscura: 下载 $ASSET（固定 0.2.9）…" >&2
    rm -f "$CACHE.part"
    # 部分网络对 GitHub 的 HTTP/2 流会断，重试时用 HTTP/1.1。
    curl --http1.1 -fL --retry 6 --retry-all-errors --retry-delay 3 -C - \
        -o "$CACHE.part" "$URL" || true
    if [ ! -f "$CACHE.part" ] || [ "$(sha256_of "$CACHE.part")" != "$SHA256" ]; then
        rm -f "$CACHE.part"
        curl --http1.1 -fL --retry 6 --retry-all-errors --retry-delay 3 \
            -o "$CACHE.part" "$URL"
    fi
    [ "$(sha256_of "$CACHE.part")" = "$SHA256" ] ||
        die "$ASSET 的 SHA-256 不匹配；删除 $CACHE.part 后重试"
    mv "$CACHE.part" "$CACHE"
fi

rm -rf "$EXTRACT"
mkdir -p "$EXTRACT"
case "$KIND" in
    tar)
        # Git Bash 的 tar 会把 `D:/...` 当成远程主机；先进入缓存目录，
        # 只把相对文件名交给 tar，Windows 和 Unix 都能认。
        ( cd "$CACHE_DIR" && tar xzf "$ASSET" -C "$EXTRACT" obscura )
        ;;
    zip)
        if command -v unzip >/dev/null 2>&1; then
            unzip -oq "$CACHE" -d "$EXTRACT" obscura.exe vcruntime140.dll vcruntime140_1.dll
        else
            case "$(uname -s)" in
                MINGW*|MSYS*|CYGWIN*)
                    # Git Bash 的 tar 是 GNU tar，不认 zip；用 Windows 自带的
                    # Expand-Archive。相对路径避开 `D:/...` 被当成远程主机。
                    ( cd "$CACHE_DIR" && powershell.exe -NoProfile -NonInteractive \
                        -Command "Expand-Archive -LiteralPath '$ASSET' -DestinationPath '$PLATFORM' -Force" )
                    ;;
                *)
                    ( cd "$CACHE_DIR" && tar -xf "$ASSET" -C "$EXTRACT" )
                    ;;
            esac
        fi
        ;;
esac

# 每个平台只留自己的引擎，避免上一次构建的其它平台文件进包。
rm -f "$HERE/package/payload/bin/obscura-engine" \
    "$HERE/package/payload/bin/obscura-engine.exe" \
    "$HERE/package/payload/bin/vcruntime140.dll" \
    "$HERE/package/payload/bin/vcruntime140_1.dll"
case "$PLATFORM" in
    *windows*)
        cp "$EXTRACT/obscura.exe" "$HERE/package/payload/bin/obscura-engine.exe"
        cp "$EXTRACT/vcruntime140.dll" "$HERE/package/payload/bin/vcruntime140.dll"
        cp "$EXTRACT/vcruntime140_1.dll" "$HERE/package/payload/bin/vcruntime140_1.dll"
        ;;
    *)
        install -m 755 "$EXTRACT/obscura" "$HERE/package/payload/bin/obscura-engine" 2>/dev/null ||
            { cp "$EXTRACT/obscura" "$HERE/package/payload/bin/obscura-engine"; chmod 755 "$HERE/package/payload/bin/obscura-engine"; }
        ;;
esac
echo "obscura: engine ($PLATFORM) $HERE/package/payload/bin" >&2

# 截图用的中文字体：Obscura 的渲染器依赖宿主/包内字体，没有 CJK 字体时中文
# 会渲染成方框。字体随包分发，避免要求宿主机预装中文字体。
FONT_NAME=NotoSansSC-VF.ttf
FONT_SHA256=d68bafcb48a2707749396aa12bbbd833cb70401f3a9a689fd2902c7e0d295964
FONT_URL="https://raw.githubusercontent.com/notofonts/noto-cjk/main/Sans/Variable/TTF/Subset/$FONT_NAME"
FONT_CACHE="$CACHE_DIR/$FONT_NAME"
FONT_DEST="$HERE/package/payload/fonts/$FONT_NAME"

if [ -f "$FONT_CACHE" ] && [ "$(sha256_of "$FONT_CACHE")" = "$FONT_SHA256" ]; then
    :
else
    echo "obscura: 下载 $FONT_NAME（Noto Sans SC）…" >&2
    rm -f "$FONT_CACHE.part"
    curl -fL --retry 6 --retry-all-errors --retry-delay 3 -C - \
        -o "$FONT_CACHE.part" "$FONT_URL" || true
    if [ ! -f "$FONT_CACHE.part" ] || [ "$(sha256_of "$FONT_CACHE.part")" != "$FONT_SHA256" ]; then
        rm -f "$FONT_CACHE.part"
        curl -fL --retry 6 --retry-all-errors --retry-delay 3 \
            -o "$FONT_CACHE.part" "$FONT_URL"
    fi
    [ "$(sha256_of "$FONT_CACHE.part")" = "$FONT_SHA256" ] ||
        die "$FONT_NAME 的 SHA-256 不匹配；删除 $FONT_CACHE.part 后重试"
    mv "$FONT_CACHE.part" "$FONT_CACHE"
fi

install -m 644 "$FONT_CACHE" "$FONT_DEST" 2>/dev/null ||
    { cp "$FONT_CACHE" "$FONT_DEST"; chmod 644 "$FONT_DEST"; }
echo "obscura: font $FONT_DEST" >&2

if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed 2>/dev/null | grep -qx "$PLATFORM"; then
    die "当前工具链没有 $PLATFORM 目标：rustup target add $PLATFORM"
fi

# aarch64 Linux 官方包是 glibc；在 x86_64 上交叉编译壳子时，ring 的 C 部分也
# 需要目标编译器。CI/本机请装 gcc-aarch64-linux-gnu；在 ARM 主机上则不需要。
if [ "$PLATFORM" = aarch64-unknown-linux-gnu ] && [ "$(uname -m)" != aarch64 ]; then
    command -v aarch64-linux-gnu-gcc >/dev/null 2>&1 ||
        die "交叉编译 aarch64-unknown-linux-gnu 需要 aarch64-linux-gnu-gcc（Debian/Ubuntu: gcc-aarch64-linux-gnu）"
    export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
    export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
    export RANLIB_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ranlib
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
fi

cd "$HERE"
cargo build --release --target "$PLATFORM"
mkdir -p "$HERE/out"
case "$PLATFORM" in
    *windows*) cp "$HERE/target/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe" ;;
    *)         cp "$HERE/target/$PLATFORM/release/$NAME" "$HERE/out/$NAME" ;;
esac
echo "obscura: wrapper $HERE/out/$NAME" >&2
