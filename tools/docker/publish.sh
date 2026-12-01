#!/bin/sh
# 把 rust-cross 打包镜像推到 registry（默认 ghcr.io/<git 远端的 owner>/rust-cross）。
#
#   sh tools/docker/publish.sh                        # 两个变体都推
#   sh tools/docker/publish.sh --dry-run              # 只打印要打的 tag 和 push 命令
#   sh tools/docker/publish.sh docker.io/yourname     # 换 Docker Hub
#   sh tools/docker/publish.sh --no-build             # 本地没有就报错，不现建
#
# 推两个 tag：<tag>（trixie，musl / windows-msvc）与 <tag>-bookworm（gnu）；
# 默认变体再推一个 latest。版本号来自 tools/docker/image.sh 的 SVCD_CROSS_TAG。
#
# 推完在新机器上这样用（image.sh 先 docker pull，不再本地建）：
#
#   SVCD_CROSS_IMAGE=ghcr.io/<owner>/rust-cross:<tag> \
#   SVCD_CROSS_IMAGE_GNU=ghcr.io/<owner>/rust-cross:<tag>-bookworm sh tools/pack.sh meow all
#
# 认证（第一次，手上要有能写包的 token）：
#   GHCR        PAT 要 write:packages
#               echo "$GH_TOKEN" | docker login ghcr.io -u <user> --password-stdin
#   Docker Hub  docker login
#
# CI 不用这个脚本：.github/workflows/docker-image.yml 用 GITHUB_TOKEN 直接推 GHCR。
set -eu

SELF_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$SELF_DIR/../.." && pwd)

usage() { sed -n '2,/^set -eu/p' "$0" | sed -e 's/^# \{0,1\}//' -e '${/^set -eu/d;}'; }
die() { echo "publish: $*" >&2; exit 1; }
say() { echo "publish: $*" >&2; }

build=1
dry_run=0
dest=
while [ $# -gt 0 ]; do
    case "$1" in
    -h | --help) usage; exit 0 ;;
    --no-build) build=0; shift ;;
    --dry-run) dry_run=1; shift ;;
    -*) die "未知选项 $1（--help 看用法）" ;;
    *) [ -z "$dest" ] || die "只认一个仓库：$dest / $1"; dest=$1; shift ;;
    esac
done

command -v docker >/dev/null 2>&1 || die "找不到 docker"

# 默认仓库：ghcr.io/<owner>，owner 从 git 远端猜；猜不出来就让人显式写。
if [ -z "$dest" ]; then
    owner=${SVCD_CROSS_OWNER:-}
    if [ -z "$owner" ]; then
        remote=$(git -C "$REPO" config --get remote.origin.url 2>/dev/null || true)
        case "$remote" in
        *github.com[:/]*) owner=${remote#*github.com} ;;
        *gitlab.com[:/]*) owner=${remote#*gitlab.com} ;;
        esac
        owner=${owner#/}
        owner=${owner#:}
        owner=${owner%%/*}
        [ -n "$owner" ] || owner=${USER:-}
    fi
    [ -n "$owner" ] || die "算不出 owner，直接写仓库：sh tools/docker/publish.sh docker.io/<user>"
    dest=ghcr.io/$owner
fi
dest=${dest%/}

name=${SVCD_CROSS_NAME:-rust-cross}
tag=$(sh "$SELF_DIR/image.sh" --tag)
tag_gnu=$(sh "$SELF_DIR/image.sh" --tag x86_64-unknown-linux-gnu)
l_img=$(sh "$SELF_DIR/image.sh" --name)
g_img=$(sh "$SELF_DIR/image.sh" --name x86_64-unknown-linux-gnu)

l_dst=$dest/$name:$tag
g_dst=$dest/$name:$tag_gnu
latest=$dest/$name:latest

ensure_image() {
    img=$1
    triple=$2
    docker image inspect "$img" >/dev/null 2>&1 && return 0
    [ "$build" = 1 ] || die "本地没有 $img（--no-build）；去掉 --no-build 让它现建"
    if [ -n "$triple" ]; then
        sh "$SELF_DIR/image.sh" "$triple" >/dev/null
    else
        sh "$SELF_DIR/image.sh" >/dev/null
    fi
}

push_ref() {
    src=$1
    dst=$2
    say "tag  $src → $dst"
    if [ "$dry_run" = 1 ]; then
        say "push $dst"
        return 0
    fi
    docker tag "$src" "$dst"
    docker push "$dst" || die "推 $dst 失败；没登录的话先 docker login（见 --help 上面的认证说明）"
}

ensure_image "$l_img" ""
ensure_image "$g_img" x86_64-unknown-linux-gnu

push_ref "$l_img" "$l_dst"
push_ref "$l_img" "$latest"
push_ref "$g_img" "$g_dst"

if [ "$dry_run" = 1 ]; then
    say "--dry-run：上面的命令没有执行"
    exit 0
fi

say "推完了"
for ref in "$latest" "$l_dst" "$g_dst"; do
    digest=$(docker image inspect --format '{{index .RepoDigests 0}}' "$ref" 2>/dev/null || true)
    printf '  %-56s %s\n' "$ref" "${digest#*@}"
done

cat >&2 <<EOF

新机器上不用再建镜像，直接编（image.sh 发现镜像名带 registry 就先 pull）：

  SVCD_CROSS_IMAGE=$l_dst \\
  SVCD_CROSS_IMAGE_GNU=$g_dst \\
      sh tools/pack.sh meow all

私有包要先 docker login ghcr.io；想让人免登录拉，去 GitHub → Packages 把包改成 public。
EOF
