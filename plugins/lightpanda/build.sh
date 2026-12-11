#!/bin/sh
# 构建 Lightpanda 离线镜像插件。
#
# 两件事：
#   1. 下载固定版本、固定 SHA-256 的 Lightpanda 原生可执行文件，放进
#      package/payload/bin/lightpanda-engine；
#   2. 编译本仓库的 Rust 协议壳，产物由 plugin-tools 复制到 payload/bin/lightpanda。
#
# Lightpanda 只有 Linux / macOS 原生构建，没有 Windows 原生二进制；本插件当前只
# 声明 x86_64-unknown-linux-gnu，请在 Linux（或 WSL）里构建。
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "lightpanda: $*" >&2; exit 1; }

case "$PLATFORM" in
    x86_64-unknown-linux-gnu)
        ASSET=lightpanda-x86_64-linux
        SHA256=955491863b0eec8c92a2093697205d331a8944174965ba3f772c67492e3a4d16
        ;;
    *)
        die "Lightpanda 没有 $PLATFORM 的原生构建；当前只支持 x86_64-unknown-linux-gnu"
        ;;
esac

[ -f "$HERE/package/payload/licenses/Lightpanda-LICENSE" ] ||
    die "缺少 package/payload/licenses/Lightpanda-LICENSE（AGPL 全文）"
[ -f "$HERE/package/payload/licenses/NotoSansSC-OFL.txt" ] ||
    die "缺少 package/payload/licenses/NotoSansSC-OFL.txt（OFL 全文）"

URL="https://github.com/lightpanda-io/browser/releases/download/1.0.7/$ASSET"
CACHE_DIR="$HERE/out/lightpanda-cache"
CACHE="$CACHE_DIR/$ASSET"
mkdir -p "$CACHE_DIR" "$HERE/package/payload/bin"

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$1" | awk '{print $NF}'
    else
        die "找不到 sha256sum / shasum / openssl，无法校验 Lightpanda 下载"
    fi
}

if [ -f "$CACHE" ] && [ "$(sha256_of "$CACHE")" = "$SHA256" ]; then
    :
else
    echo "lightpanda: 下载 $ASSET（固定 1.0.7）…" >&2
    rm -f "$CACHE.part"
    # -C - 续传上次中断的部分；校验失败再从头来一次。
    curl -fL --retry 6 --retry-all-errors --retry-delay 3 -C - \
        -o "$CACHE.part" "$URL" || true
    if [ ! -f "$CACHE.part" ] || [ "$(sha256_of "$CACHE.part")" != "$SHA256" ]; then
        rm -f "$CACHE.part"
        curl -fL --retry 6 --retry-all-errors --retry-delay 3 \
            -o "$CACHE.part" "$URL"
    fi
    [ "$(sha256_of "$CACHE.part")" = "$SHA256" ] ||
        die "$ASSET 的 SHA-256 不匹配；删除 $CACHE.part 后重试"
    mv "$CACHE.part" "$CACHE"
fi

install -m 755 "$CACHE" "$HERE/package/payload/bin/lightpanda-engine" 2>/dev/null ||
    { cp "$CACHE" "$HERE/package/payload/bin/lightpanda-engine"; chmod 755 "$HERE/package/payload/bin/lightpanda-engine"; }
echo "lightpanda: engine $HERE/package/payload/bin/lightpanda-engine" >&2

# 截图用的中文字体：Lightpanda 自带 DejaVu 没有 CJK 字形，不额外加载字体会把
# 中文渲染成方框。字体随包分发，避免要求宿主机预装中文字体。
FONT_NAME=NotoSansSC-VF.ttf
FONT_SHA256=d68bafcb48a2707749396aa12bbbd833cb70401f3a9a689fd2902c7e0d295964
FONT_URL="https://raw.githubusercontent.com/notofonts/noto-cjk/main/Sans/Variable/TTF/Subset/$FONT_NAME"
FONT_CACHE="$CACHE_DIR/$FONT_NAME"
FONT_DEST="$HERE/package/payload/fonts/$FONT_NAME"
mkdir -p "$HERE/package/payload/fonts"

if [ -f "$FONT_CACHE" ] && [ "$(sha256_of "$FONT_CACHE")" = "$FONT_SHA256" ]; then
    :
else
    echo "lightpanda: 下载 $FONT_NAME（Noto Sans SC）…" >&2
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
echo "lightpanda: font $FONT_DEST" >&2

if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed 2>/dev/null | grep -qx "$PLATFORM"; then
    die "当前工具链没有 $PLATFORM 目标：rustup target add $PLATFORM"
fi

cd "$HERE"
cargo build --release --target "$PLATFORM"
echo "lightpanda: wrapper $HERE/target/$PLATFORM/release/$NAME" >&2
