#!/bin/sh
# 按目标挑 rust-cross 镜像的变体（缺了现建），把镜像名打到 stdout。
#
#   sh tools/docker/image.sh                           # 默认变体：trixie，glibc 2.41 + clang 19
#   sh tools/docker/image.sh x86_64-unknown-linux-gnu   # gnu 变体：bookworm，glibc 2.36 + clang 14
#   sh tools/docker/image.sh --tag                     # 只打 tag（发布脚本 / CI 用，不碰 docker）
#   sh tools/docker/image.sh --tag x86_64-unknown-linux-gnu
#   sh tools/docker/image.sh --name                    # 只打镜像名，不检查也不构建
#
# 为什么 gnu 目标要单独一个老底子：动态链接的产物把「我要 GLIBC_2.38 的符号」刻在
# ELF 的 .gnu.version_r 里，loader 在老 glibc 上直接拒绝执行（Debian 12 是 2.36）。
# musl 目标是 static-pie，跟宿主 glibc 无关，所以照旧用 trixie；windows-msvc 那边
# xwin 带下来的 MSVC STL 要求 Clang ≥ 19，只有 trixie 够。
#
# 两个变体是同一个 Dockerfile，只换 BASE_IMAGE。想换仓库或版本：
#   SVCD_CROSS_TAG         镜像版本号（默认 1.98.1；换 Rust 版本时改这里，tag 跟着变）
#   SVCD_CROSS_IMAGE       默认变体的镜像名（默认 rust-cross:<tag>）
#   SVCD_CROSS_IMAGE_GNU   gnu 变体的镜像名（默认 rust-cross:<tag>-bookworm）
#   SVCD_CROSS_BASE / SVCD_CROSS_BASE_GNU   各自的基础镜像
#   SVCD_CROSS_PULL=0      本地没有时不要先 docker pull（默认先拉，拉不到再本地建）
#
# 镜像推到 registry 之后（tools/docker/publish.sh），把 SVCD_CROSS_IMAGE 换成
# ghcr.io/<owner>/rust-cross:<tag> 即可：本地没有就先 pull，省掉几分钟构建。
set -eu

SELF_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)

tag=${SVCD_CROSS_TAG:-1.98.1}

mode=image
triple=
for arg in "$@"; do
    case "$arg" in
    --tag) mode=tag ;;
    --name) mode=name ;;
    -h | --help) sed -n '2,/^set -eu/p' "$0" | sed -e 's/^# \{0,1\}//' -e '${/^set -eu/d;}'; exit 0 ;;
    -*) echo "image: 未知选项 $arg" >&2; exit 2 ;;
    *) triple=$arg ;;
    esac
done

case "$triple" in
*-unknown-linux-gnu)
    image=${SVCD_CROSS_IMAGE_GNU:-rust-cross:$tag-bookworm}
    base=${SVCD_CROSS_BASE_GNU:-debian:bookworm-slim}
    ;;
*)
    image=${SVCD_CROSS_IMAGE:-rust-cross:$tag}
    base=${SVCD_CROSS_BASE:-debian:trixie-slim}
    ;;
esac

# --tag / --name 只算名字，不查 docker：发布脚本和 CI 在还没建镜像时也要用。
case "$mode" in
tag) printf '%s\n' "${image##*:}"; exit 0 ;;
name) printf '%s\n' "$image"; exit 0 ;;
esac

command -v docker >/dev/null 2>&1 || {
    echo "image: 找不到 docker（WSL：apt install docker.io && sudo usermod -aG docker \$USER，重开会话）" >&2
    exit 1
}

# 名字第一段像 registry（ghcr.io、localhost:5000、registry.cn-hangzhou.aliyuncs.com）才去拉：
# 裸的 rust-cross:<tag> 是本地名，pull 只会去 Docker Hub 撞一个 404。
is_registry_ref() {
    case "$1" in
    */*) case "${1%%/*}" in *.* | *:* | localhost) return 0 ;; esac ;;
    esac
    return 1
}

if ! docker image inspect "$image" >/dev/null 2>&1; then
    if [ "${SVCD_CROSS_PULL:-1}" = 1 ] && is_registry_ref "$image"; then
        echo "image: 本地没有 $image，先拉一次（拉不到再本地建）…" >&2
        docker pull "$image" >/dev/null || true
    fi
fi

if ! docker image inspect "$image" >/dev/null 2>&1; then
    echo "image: 还没有 $image，从 $base 建一个（第一次几分钟）…" >&2
    # 构建上下文就 tools/docker：Dockerfile 里没有 COPY/ADD，上下文大小无所谓，
    # 用仓库根反而要把 vendor/、dist/、.git 全传一遍（几个 G，光 untar 就好几分钟）。
    docker build -f "$SELF_DIR/rust-cross.Dockerfile" \
        --build-arg "BASE_IMAGE=$base" -t "$image" "$SELF_DIR" >&2 || {
        echo "image: $image 构建失败" >&2
        exit 1
    }
fi

printf '%s\n' "$image"
