#!/bin/sh
# 提交并推送「推导出来的」目录文件（docs/plugins.json、各插件 changelog 等）。
#
# 这些文件的内容只取决于 main 上的清单和 GitHub 上的 release，而每个 release 的流水线
# 都会改同一批文件（不同 tag 的 concurrency 组是分开的，会同时跑）。所以每次都从最新的
# main 重新生成、再直接 push；不要先生成再 rebase——两边都改了同一段 JSON，rebase 必然
# 冲突（plugin-store v0.1.66 就是这么挂的），而重新生成本来就是正确的合并结果。
#
# usage: push_catalog.sh <commit-message> <fail|warn> <pathspec>... -- <generator...>
#   commit-message  提交信息
#   fail|warn       推不上去时让这一步失败，还是只记一条 warning（镜像那种尽力而为的）
#   pathspec...     要带进提交的路径，可写 git 的 glob（如 'plugins/*/changelog.json'）
#   generator       重新生成这些文件的命令；每次重试都先跑它
#
# PUSH_CATALOG_SLEEP 可以钉住重试间隔（测试用）；缺省按 attempt×3 秒退避。
set -eu

if [ "$#" -lt 4 ]; then
    echo "usage: push_catalog.sh <commit-message> <fail|warn> <pathspec>... -- <generator...>" >&2
    exit 2
fi

msg=$1
mode=$2
shift 2
files=
while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do
    files="$files $1"
    shift
done
if [ "${1:-}" = "--" ]; then
    shift
fi
if [ -z "$files" ] || [ "$#" -eq 0 ]; then
    echo "push_catalog: 需要至少一个 pathspec 和一条生成命令" >&2
    exit 2
fi

pushed=0
attempt=1
while [ "$attempt" -le 5 ]; do
    git fetch origin main --depth=1
    git checkout -B main origin/main
    "$@"
    # shellcheck disable=SC2086
    git add -A -- $files
    if git diff --cached --quiet; then
        echo "$msg: 没有变化"
        pushed=1
        break
    fi
    git config user.name "github-actions[bot]"
    git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
    git commit -m "$msg"
    if git push origin HEAD:main; then
        pushed=1
        break
    fi
    echo "::warning::main moved while pushing '$msg' (attempt $attempt); regenerating on the new head"
    sleep "${PUSH_CATALOG_SLEEP:-$((attempt * 3))}"
    attempt=$((attempt + 1))
done

if [ "$pushed" != 1 ]; then
    if [ "$mode" = fail ]; then
        echo "::error::failed to push '$msg'" >&2
        exit 1
    fi
    echo "::warning::could not push '$msg'; the next release will retry" >&2
fi
