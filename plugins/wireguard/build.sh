#!/bin/sh
# 打包前编译 payload 里要用的二进制。
#
#   DEVICE 为空      -> 通用包：gotatun（用户态）+ wg，两个都从 vendor/ 源码编
#   DEVICE=sr6110    -> SR6110 变体：内核模块 wireguard.ko 是唯一预编译件
#                       （要对着厂商 5.4.196 内核树编，CI 里没有那棵树），
#                       仓库里就有 variants/sr6110/payload/bin/wireguard.ko，
#                       这里只校验；wg 仍然从源码编
#
# 交叉工具链走仓库里那张唯一的表 tools/cross-env.sh（别在这里另拼 CC/AR）。
# 有 docker 的机器可以 SVCD_DOCKER=1，把编译丢进 rust-cross 镜像，宿主什么都不用装。
set -eu
NAME=${1:-wireguard}
VERSION=${2:-0.0.0}
PLATFORM=${3:?platform is required}
DEVICE=${4:-${SVCD_DEVICE:-}}
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../.." && pwd)
OUT="$HERE/out/$PLATFORM"
VENDOR="$HERE/vendor"

die() { echo "wireguard: $*" >&2; exit 1; }

# 在容器里编：宿主只要 docker（WSL/Linux 上的 docker-build.sh）。
if [ "${SVCD_DOCKER:-0}" = 1 ] && [ "${SVCD_IN_DOCKER:-0}" != 1 ]; then
    [ -f "$REPO/tools/docker/docker-build.sh" ] || die "SVCD_DOCKER=1 但找不到 tools/docker/docker-build.sh"
    echo "wireguard: docker 里编 $PLATFORM（device=${DEVICE:-none}）" >&2
    exec sh "$REPO/tools/docker/docker-build.sh" -r "$REPO" -w . -n wireguard -- \
        sh plugins/wireguard/build.sh "$NAME" "$VERSION" "$PLATFORM" "$DEVICE"
fi

# payload 里的脚本必须是 LF：CRLF 会让设备上的 `set -u` 报 “illegal option”。
check_lf() {
    for f in "$HERE/package/payload/bin"/*.sh; do
        [ -f "$f" ] || continue
        if grep -q "$(printf '\r')" "$f" 2>/dev/null; then
            die "$f 里有 CRLF；payload 脚本必须用 LF"
        fi
    done
}
check_lf

case "$PLATFORM" in
x86_64-unknown-linux-musl | aarch64-unknown-linux-musl | \
    armv7-unknown-linux-musleabihf | x86_64-unknown-linux-gnu | \
    aarch64-apple-darwin | x86_64-apple-darwin | x86_64-pc-windows-msvc) ;;
*) die "不支持的平台 $PLATFORM" ;;
esac

case "$DEVICE" in
"") BACKEND=userspace ;;
sr6110) BACKEND=kernel ;;
*) die "未知的设备变体 $DEVICE（只支持 sr6110）" ;;
esac
if [ "$BACKEND" = kernel ] && [ "$PLATFORM" != aarch64-unknown-linux-musl ]; then
    die "sr6110 变体只对 aarch64-unknown-linux-musl 有意义（当前 $PLATFORM）"
fi

need() { command -v "$1" >/dev/null 2>&1 || die "缺少 $1（$2）"; }

# 三元组 → 工具链：唯一来源是 tools/cross-env.sh（它也会导出 CARGO_TARGET_*_LINKER）。
. "$REPO/tools/cross-env.sh"
svcd_cross_apply "$PLATFORM" || die "cross-env: $SVCD_CROSS_ERROR"
target_cc=${SVCD_CROSS_CC:-cc}

build_wg() {
    need make "构建 wg"

    # macOS 没有静态 libc：wg 动态链，二进制跟着系统走。两个 darwin 目标里
    # x86_64 常常是在 arm64 的 runner 上交叉编的，clang 要显式给 -arch。
    case "$PLATFORM" in
    aarch64-apple-darwin)
        wg_platform=darwin
        wg_cc=cc
        wg_ldflags=
        need "$wg_cc" "目标 C 工具链"
        ;;
    x86_64-apple-darwin)
        wg_platform=darwin
        if [ "$(uname -m)" = arm64 ]; then
            wg_cc="clang -arch x86_64"
            need clang "交叉到 x86_64 要用 clang"
        else
            wg_cc=cc
            need "$wg_cc" "目标 C 工具链"
        fi
        wg_ldflags=
        ;;
    *)
        wg_platform=linux
        wg_cc=$target_cc
        wg_ldflags=-static
        need "$wg_cc" "目标 C 工具链"
        ;;
    esac

    build="$HERE/out/build/$PLATFORM/wireguard-tools"
    rm -rf "$build"
    mkdir -p "$(dirname "$build")"
    cp -R "$VENDOR/wireguard-tools" "$build"
    make -C "$build/src" clean >/dev/null 2>&1 || true
    # shellcheck disable=SC2086  # wg_ldflags / wg_cc 可能是空的或带空格（-arch x86_64）
    make -C "$build/src" CC="$wg_cc" LDFLAGS=$wg_ldflags PLATFORM="$wg_platform" >/dev/null ||
        die "wg 编译失败（CC=$wg_cc，platform=$wg_platform）"
    [ -x "$build/src/wg" ] || die "wg 编出来不在 $build/src/wg"
    cp -f "$build/src/wg" "$OUT/wg-tool"
    chmod 755 "$OUT/wg-tool"
}

build_gotatun() {
    need cargo "构建 gotatun"
    mkdir -p "$HERE/variants/universal/payload/bin"
    # macOS 的 x86_64 包通常在 arm64 的 runner 上交叉编；cc/ring 的 C 那一半
    # 要显式给 -arch，否则会编成本机架构、链接期报 architecture mismatch。
    if [ "$PLATFORM" = x86_64-apple-darwin ] && [ "$(uname -m)" = arm64 ]; then
        CFLAGS_x86_64_apple_darwin="-arch x86_64"
        export CFLAGS_x86_64_apple_darwin
    fi
    # AEAD 后端：Linux 用默认的 aws-lc-rs（已有构建缓存）；apple / Windows
    # 换成纯 Rust 的 ring —— aws-lc 的 cmake 在跨架构 macOS 上会按宿主架构编，
    # Windows 上还要 NASM 和 MSVC 的 cmake 配置。
    case "$PLATFORM" in
    *-apple-darwin | x86_64-pc-windows-msvc)
        # --locked：Cargo.lock 进仓库，不许解析出新版本；--target-dir 放到 out/ 里，
        # vendor/ 保持原始源码。
        cargo build --locked --release -p gotatun-cli --bin gotatun \
            --no-default-features --features ring --target "$PLATFORM" \
            --manifest-path "$VENDOR/gotatun-0.9.2/Cargo.toml" \
            --target-dir "$HERE/out/cargo" >/dev/null ||
            die "gotatun 编译失败（target $PLATFORM）"
        ;;
    *)
        cargo build --locked --release --bin gotatun --target "$PLATFORM" \
            --manifest-path "$VENDOR/gotatun-0.9.2/Cargo.toml" \
            --target-dir "$HERE/out/cargo" >/dev/null ||
            die "gotatun 编译失败（target $PLATFORM，CC=$target_cc）"
        ;;
    esac
    case "$PLATFORM" in
    *-windows-*) gotatun_name=gotatun.exe ;;
    *) gotatun_name=gotatun ;;
    esac
    cp -f "$HERE/out/cargo/$PLATFORM/release/$gotatun_name" \
        "$HERE/variants/universal/payload/bin/$gotatun_name"
    chmod 755 "$HERE/variants/universal/payload/bin/$gotatun_name"
}

# Windows 的插件本体：settings/peer/密钥/UAPI/netsh/看守全在 win/ 这个 crate 里。
# 产物按 build.json 的 artifact 名落到 out/<platform>/wg-tool.exe，打包器会把它
# 拷进 payload/bin/。
build_plugin_exe() {
    need cargo "构建 Windows 插件"
    [ -f "$HERE/win/Cargo.toml" ] || die "缺少 win/Cargo.toml"
    cargo build --locked --release --target "$PLATFORM" \
        --manifest-path "$HERE/win/Cargo.toml" \
        --target-dir "$HERE/out/cargo" ||
        die "Windows 插件编译失败（target $PLATFORM）"
    cp -f "$HERE/out/cargo/$PLATFORM/release/wireguard.exe" "$OUT/wg-tool.exe"
    chmod 755 "$OUT/wg-tool.exe"
}

mkdir -p "$OUT"
# 包内文件属于哪个包，写在目录上：`variants/<unit>/` 只进那个单元自己的包（打包器
# 在 stage 时按 unit 盖上去），`package/` 才是所有包共用的。所以这里只往两处写：
#   variants/sr6110/payload/bin/wireguard.ko   仓库里就有，构建只校验
#   variants/universal/payload/bin/gotatun     这次编出来的用户态引擎
#
# 旧布局把这两份后端文件直接写在共用的 package/payload/bin/ 下（构建产物，不进
# 仓库）。本地树上如果还留着，会被打进每个包——清掉。
rm -f "$HERE/package/payload/bin/wireguard.ko" "$HERE/package/payload/bin/gotatun"
# 上一个平台在同一棵树里编出来的后端也要清：Windows 的是 gotatun.exe，Linux
# 的是 gotatun，留着就会被打进别的平台的包。
rm -f "$HERE/variants/universal/payload/bin/gotatun" "$HERE/variants/universal/payload/bin/gotatun.exe"

case "$PLATFORM" in
x86_64-pc-windows-msvc)
    # Windows 没有 wg 工具（wireguard-tools 的 Windows 目标要 llvm-mingw 和
    # wincompat 那一套），生命周期入口、UAPI 客户端、密钥全在 win/ 这个 Rust
    # 程序里：它编出来的 wg-tool.exe 同时是 exec、lifecycle 和能力钩子。
    build_gotatun
    build_plugin_exe
    ;;
*)
    build_wg
    if [ "$BACKEND" = kernel ]; then
        KO="$HERE/variants/sr6110/payload/bin/wireguard.ko"
        [ -f "$KO" ] || die "缺少设备专属的内核模块 $KO"
        if [ -f "$HERE/variants/sr6110/SHA256SUMS" ] && command -v sha256sum >/dev/null 2>&1; then
            ( cd "$HERE/variants/sr6110" && sha256sum -c --quiet SHA256SUMS ) ||
                die "wireguard.ko 校验失败（$KO）"
        fi
    else
        build_gotatun
    fi
    ;;
esac
