#!/bin/sh
# 本机打包插件：编译在 docker 镜像里做，产物统一拷到仓库的 dist/。
#
#   sh tools/pack.sh                                # meow：windows-msvc + linux-gnu
#   sh tools/pack.sh meow x86_64-unknown-linux-musl # 换/加平台
#   sh tools/pack.sh sshd                           # 别的插件（它的 build.sh 支持 SVCD_DOCKER 就行）
#
# 宿主只需要：docker（当前用户在 docker 组）+ 宿主的 `plugin` 二进制（bundle 用）。
# plugin-tools（打包器）缺失、太旧或跑不起来时会在容器里现编，编好的副本放 bin/。
# 那份副本在本机跑，所以固定编成静态 musl：容器镜像的 glibc 比本机新也不影响启动。
set -eu

REPO=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
OUT_DIR=${OUT_DIR:-$REPO/dist}
WORKSPACE=${SVCD_BUILD_WORKSPACE:-/usr/soft/build_workspace}

die() { echo "pack: $*" >&2; exit 1; }

usage() {
    cat >&2 <<'USAGE'
用法：sh tools/pack.sh [插件] [平台...]

  不带参数            meow 的 windows-msvc + linux-gnu
  <插件>              插件目录名（plugins/ 下面那个），默认 meow
  <三元组>            想打哪个平台就写哪个，可以写多个
  -p, --platform <t>  同上，显式写法；也可以写 <三元组>:<device> 打设备变体
  -d, --device <id>   设备变体（如 sr6110），只能配单个平台用
  all                 这个插件 .plugin.json 里除 mac 之外的全部，含 variants（本地能编的都编一遍）
  linux               只要 linux 那几个（gnu + 三个 musl）
  musl                只要 musl 那几个
  OUT_DIR=<dir>       产物落哪（默认 <仓库>/dist）

  除了 mac，镜像 + 交叉工具链能把 5 个目标全打出来（gnu、x86_64/aarch64/armv7 musl、
  windows-msvc）；mac 两个目标要 Xcode，只能在 mac 上编，所以 `all` 会把它们跳掉。

资源上限（环境变量，透传给 tools/docker/docker-build.sh）：
  JOBS=2                      并行度（默认 4），cargo / cmake / make 一起管
  SVCD_DOCKER_MEMORY=6g       容器内存上限（默认虚拟机内存的 3/4）
  SVCD_DOCKER_CPUS=4          容器能用几个核（默认不限）
  4 GB 的 WSL 里 meow 的 release LTO 链接很容易 OOM——要么 JOBS=2，要么把
  %UserProfile%\.wslconfig 的 [wsl2] memory 调到 8GB（改完 wsl --shutdown 生效）。

例子：
  sh tools/pack.sh                         # windows-msvc + linux-gnu
  sh tools/pack.sh meow all                # 除 mac 外全打（测试用）
  sh tools/pack.sh meow linux              # 只打 linux 的四个
  sh tools/pack.sh meow x86_64-unknown-linux-musl
  sh tools/pack.sh -p x86_64-pc-windows-msvc -p x86_64-unknown-linux-gnu
  sh tools/pack.sh sshd x86_64-unknown-linux-musl
USAGE
}

NAME=meow
PLATFORMS=
DEVICE=
want_some=   # all / linux / musl：按 .plugin.json 展开成三元组（plugin-tools units 算）
while [ $# -gt 0 ]; do
    case "$1" in
    -h|--help) usage; exit 0 ;;
    -p|--platform) [ $# -ge 2 ] || die "-p 后面要跟平台"; PLATFORMS="$PLATFORMS $2"; shift 2 ;;
    --platform=*) PLATFORMS="$PLATFORMS ${1#--platform=}"; shift ;;
    -d|--device) [ $# -ge 2 ] || die "-d 后面要跟设备 id"; DEVICE=$2; shift 2 ;;
    --device=*) DEVICE=${1#--device=}; shift ;;
    -*) die "未知选项 $1（--help 看用法）" ;;
    all|every) want_some=all; shift ;;
    linux) want_some=linux; shift ;;
    musl) want_some=musl; shift ;;
    *-*-*) PLATFORMS="$PLATFORMS $1"; shift ;;   # 三元组长这样
    *) NAME=$1; shift ;;
    esac
done

[ -f "$REPO/plugins/$NAME/package/manifest.json" ] || die "没有这个插件：plugins/$NAME"

[ -n "$(printf '%s' "$PLATFORMS" | tr -d ' ')" ] || PLATFORMS="x86_64-pc-windows-msvc x86_64-unknown-linux-gnu"

# -d 只能配单个平台：变体本来就只属于某一个三元组。
if [ -n "$DEVICE" ]; then
    count=$(printf '%s' "$PLATFORMS" | tr ' ' '\n' | grep -c . || true)
    [ "$count" = 1 ] || die "--device 要和单个平台一起用（现在有 $count 个）"
    PLATFORMS="$(printf '%s' "$PLATFORMS" | tr -d ' '):$DEVICE"
fi

# ---- docker 与镜像 ----
command -v docker >/dev/null 2>&1 || die "找不到 docker"
docker info >/dev/null 2>&1 || die "连不上 docker daemon（当前用户在 docker 组里吗？重开一个 WSL 会话）"
# 镜像按平台挑，缺了现建：x86_64-unknown-linux-gnu 用 bookworm（glibc 2.36，老发行版能跑），
# 其余用 trixie。plugin-tools 是纯 Rust，用默认那个就够——拷出来的是静态 musl，
# 跟镜像的 glibc 无关（见下面 build_tools）。
IMAGE=$(sh "$REPO/tools/docker/image.sh") || die "镜像准备失败"
export SVCD_CROSS_IMAGE=$IMAGE

# ---- plugin-tools：优先用已有的副本，没有（太旧 / 本机跑不起来）就在容器里编一个 ----
# 这个二进制在**本机**跑：units 摊单元、build 起 docker，只有真正编译那一步进容器。
# 所以它得跟本机的 libc 合得上。容器里编出来的动态链接副本跟着**镜像**的 glibc 走：
# 默认 trixie 是 2.41，拷到 Debian 12（2.36）上 loader 直接拒绝（GLIBC_2.39 not found）。
# 固定编静态 musl：跟宿主发行版无关，拷到哪台同架构 Linux 上都能跑。
TOOLS=${PLUGIN_TOOLS:-$REPO/bin/plugin-tools}
case "$(uname -s)/$(uname -m)" in
Linux/x86_64 | Linux/amd64) TOOLS_TARGET=x86_64-unknown-linux-musl ;;
Linux/aarch64 | Linux/arm64) TOOLS_TARGET=aarch64-unknown-linux-musl ;;
*) TOOLS_TARGET= ;; # 非 Linux 宿主（MSYS 等）：照老样子编，产物本来就只给同架构同 libc 用
esac

build_tools() {
    if [ -n "$TOOLS_TARGET" ]; then
        echo "pack: 在容器里编 plugin-tools（静态 $TOOLS_TARGET）…" >&2
        sh "$REPO/tools/docker/docker-build.sh" -r "$REPO" -w tools/cli -n plugin-tools -- \
            cargo build --release --locked --target "$TOOLS_TARGET" || die "plugin-tools 编译失败"
        _built=$WORKSPACE/plugin-tools/target/$TOOLS_TARGET/release/plugin-tools
    else
        echo "pack: 在容器里编 plugin-tools…" >&2
        sh "$REPO/tools/docker/docker-build.sh" -r "$REPO" -w tools/cli -n plugin-tools -- \
            cargo build --release --locked || die "plugin-tools 编译失败"
        _built=$WORKSPACE/plugin-tools/target/release/plugin-tools
    fi
    [ -f "$_built" ] || die "plugin-tools 编完了但找不到 $_built"
    mkdir -p "$REPO/bin"
    cp "$_built" "$REPO/bin/plugin-tools"
    TOOLS=$REPO/bin/plugin-tools
}

[ -x "$TOOLS" ] || build_tools

# bin/ 里那份是某次编出来的副本，可能比源码旧。`units` 探测只抓「子命令都没有」的
# 极老副本；源码里后来修的打包行为（例如 Windows 的 configCheck.path 跟着 .exe
# 改名）不会改变 `units`，旧副本照样能跑，却会打出坏包。默认副本按源码 mtime
# 重编；PLUGIN_TOOLS 指到别处时尊重调用方，不碰。
if [ "$TOOLS" = "$REPO/bin/plugin-tools" ] && [ -x "$TOOLS" ]; then
    _newer=$(find "$REPO/tools/cli/src" "$REPO/tools/cli/Cargo.toml" "$REPO/tools/cli/Cargo.lock" \
        -newer "$TOOLS" -print -quit 2>/dev/null || true)
    if [ -n "$_newer" ]; then
        echo "pack: bin/plugin-tools 比源码旧（${_newer#$REPO/}），重编一个…" >&2
        build_tools
    fi
fi

# bin/ 里那份是某次编出来的副本，可能是两种"看起来像插件配错、其实是工具不对"的情况：
#   - 太旧：`units` 是后加的子命令，旧副本只回一句 "unknown verb units"；
#   - 跟本机 glibc 对不上：trixie 里编的动态副本在 Debian 12 上回 "GLIBC_2.39 not found"。
# 两种都重编一份再试；别的失败照实报出来（别把真正的错误盖成"工具不对"）。
probe_units() { "$TOOLS" units --dir "$REPO/plugins/$NAME" 2>&1; }
_rebuild=
if ! _probe=$(probe_units); then
    case "$_probe" in
    *"unknown verb"*) _rebuild="太旧（不认 units）" ;;
    *GLIBC_* | *"error while loading shared libraries"* | *"cannot execute"* | *"Exec format error"* | *"No such file or directory"*)
        _rebuild="跟本机的库对不上" ;;
    *) die "plugin-tools units 失败：$_probe" ;;
    esac
fi
if [ -n "$_rebuild" ]; then
    echo "pack: $TOOLS $_rebuild，重编一个能跑的副本…" >&2
    build_tools
    _probe=$(probe_units) || die "plugin-tools units 失败：$_probe"
fi

# ---- 宿主的 plugin（bundle 用） ----
if [ -z "${SVCD_PLUGIN_BIN:-}" ]; then
    for candidate in "$REPO/bin/plugin" "$REPO/bin/plugin.exe" "$(command -v plugin 2>/dev/null || true)"; do
        if [ -n "$candidate" ] && [ -x "$candidate" ]; then
            SVCD_PLUGIN_BIN=$candidate
            break
        fi
    done
    if [ -z "${SVCD_PLUGIN_BIN:-}" ]; then
        die "找不到宿主的 plugin 二进制。编一个放进 bin/：
      在 plugin-manager 源码里 cargo build --release --bin svcd
      然后 cp target/release/svcd $REPO/bin/plugin
    或者 SVCD_PLUGIN_BIN=/path/to/plugin 指一个"
    fi
    export SVCD_PLUGIN_BIN
fi

# ---- 单元清单：只有一个来源，plugin-tools units ----
# 「哪些包」由插件的 .plugin.json 决定（ci.platforms / platforms + variants），产物名也
# 由它拼——以前这段在这里用内联 python 摊一遍、再用 sed 从清单里抠版本手拼产物名，
# 和 `plugin-tools build` 各有一份实现。这里只留「这台机器编得了哪些」的本地知识：
# all/linux/musl 的过滤与 darwin 跳过。
units_of() {
    "$TOOLS" units --dir "$REPO/plugins/$NAME" "$@"
}

if [ -n "$want_some" ]; then
    entries=$(units_of | awk -F '\t' -v want="$want_some" '
        {
            if (want == "all") {
                if ($1 ~ /apple-darwin/) {
                    print "pack: 跳过 " $1 "（darwin 要有 Xcode，只有 mac 上能编）" > "/dev/stderr"
                    next
                }
            } else if (want == "linux") {
                if ($1 !~ /-linux-/) next
            } else if (want == "musl") {
                if ($1 !~ /-musl/) next
            }
            print $1 ":" $2 ":" $3
        }') || die "读不到 $NAME 的单元清单"
    [ -n "$entries" ] || die "$NAME 展开后没有可打的单元"
else
    entries=
    for spec in $PLATFORMS; do
        platform=${spec%%:*}
        device=
        [ "$platform" = "$spec" ] || device=${spec#*:}
        if [ -n "$device" ]; then
            line=$(units_of --platform "$platform" --device "$device") ||
                die "读不到 $NAME $platform ($device) 的单元"
        else
            line=$(units_of --platform "$platform") || die "读不到 $NAME $platform 的单元"
        fi
        [ -n "$line" ] || die "$NAME $platform 没有产物名"
        entries="$entries
$(printf '%s\n' "$line" | awk -F '\t' '{ print $1 ":" $2 ":" $3; exit }')"
    done
fi

# ---- 逐单元打包 ----
mkdir -p "$OUT_DIR"
for entry in $entries; do
    platform=${entry%%:*}
    rest=${entry#*:}
    device=${rest%%:*}
    artifact=${rest#*:}
    label=$platform
    [ -n "$device" ] && label="$platform ($device)"
    echo "pack: $NAME $label" >&2
    # 每个平台自己的镜像：gnu 用 bookworm 老底子，其余用默认（见 tools/docker/image.sh）
    platform_image=$(sh "$REPO/tools/docker/image.sh" "$platform") || die "镜像准备失败"
    set -- --dir "$REPO/plugins/$NAME" --platform "$platform"
    [ -n "$device" ] && set -- "$@" --device "$device"
    SVCD_CROSS_IMAGE=$platform_image SVCD_DOCKER=1 "$TOOLS" build "$@" ||
        die "$NAME $label 打包失败"
    # 产物名来自 units：dist/ 里可能躺着以前版本的包，按名字取就不会拷错。
    produced=$REPO/plugins/$NAME/dist/$artifact
    [ -f "$produced" ] || die "$NAME $label 没产出 $produced"
    cp "$produced" "$OUT_DIR/"
    echo "pack: → dist/$(basename "$produced")" >&2
done

echo
ls -l "$OUT_DIR"/*.spk
command -v sha256sum >/dev/null 2>&1 && sha256sum "$OUT_DIR"/*.spk
