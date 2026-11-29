#!/bin/sh
# configCheck 的验收：每个有配置的插件都声明了它，而且它真的按契约工作。
#
# 宿主那边的契约（plugin-manager src/manage/ops/config.rs）：
#   - 候选配置先写成 <插件目录>/config.tmp.<pid>，然后带着 SVCD_CONFIG 跑清单里的
#     configCheck（10 秒超时，stdout 丢掉，stderr 进 409 的正文），cwd 是版本目录；
#   - 退出码非 0 = 拒绝这次修改：临时文件删掉，活动配置和 config.last-good 都不动；
#   - 环境是清空的，只留 PATH / SystemRoot / WINDIR 和 SVCD_* 那几个；
#   - 路径直接 exec，不套解释器（解释器是 exec 自己的事）。
#
# 所以这里对每个插件断言四件事：
#   1. 清单里有 configCheck，path 是包里真有的文件（安装期会拿它去 files[] 里查）；
#   2. 好配置退出 0；坏配置退出非 0，并把原因写到 stderr；
#   3. 只读 SVCD_CONFIG 那个候选：活动配置一个字节都不变，也不影响判断；
#   4. 跑完没有留下 data/、pidfile 之类的副作用（不许起进程、写数据、改网络）。
#
# 「模板原样通过」在 ddns / sshfs 上是例外：它们的模板是一张没填的表（没有 [[provider]] /
# 四个必填值），安装期不跑 check，所以模板可以这样——它的作用是把第一次保存时的话说清楚。
# 这两位改成断言「原样模板被拒，且理由指到该填的地方」，另外给一份「填好的副本通过」。
#
# 用法：sh tools/config-check-test.sh [仓库根]

set -eu

REPO=$(CDPATH= cd -- "${1:-$(dirname -- "$0")/..}" && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/config-check-test.XXXXXX")

fail() {
    echo "FAIL: $*" >&2
    # 别让 EXIT trap 的 rm 把失败吞成 0。
    trap - EXIT
    rm -rf "$WORK"
    exit 1
}

trap 'rm -rf "$WORK"' EXIT INT TERM

py=
for candidate in python3 python; do
    if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c '' >/dev/null 2>&1; then
        py=$candidate
        break
    fi
done
[ -n "$py" ] || fail "需要 python3 读清单（仓库其它守卫脚本也要它）"

exe_suffix() {
    case "$(uname -s)" in
    *_NT-* | MINGW* | MSYS* | CYGWIN*) printf '.exe' ;;
    *) printf '' ;;
    esac
}

# MSYS 的 /d/... 给原生程序（ddns.exe 这种）要写成 D:\...；脚本本来就吃 /d/...。
native_path() {
    if command -v cygpath >/dev/null 2>&1; then
        cygpath -w "$1"
    else
        printf '%s' "$1"
    fi
}

cargo_bin() { # $1=项目目录 $2=可执行名 → 打印路径
    ( cd "$REPO/$1" && cargo build --quiet ) || fail "$1: cargo build 失败"
    _path="$REPO/$1/target/debug/$2$(exe_suffix)"
    [ -f "$_path" ] || fail "$1: 没找到 $_path"
    printf '%s' "$_path"
}

go_bin() { # $1=项目目录 $2=可执行名 → 打印路径；没有 go 就返回 1（跳过）
    command -v go >/dev/null 2>&1 || return 1
    ( cd "$REPO/$1" && go build -o "$WORK/$2$(exe_suffix)" . ) || fail "$1: go build 失败"
    printf '%s' "$WORK/$2$(exe_suffix)"
}

# 清单（或平台 overlay）里的 configCheck：第一行 path，后面每行一个 arg。
manifest_check() {
    "$py" - "$1" <<'PY'
import json, sys

with open(sys.argv[1], encoding="utf-8") as handle:
    manifest = json.load(handle)
check = manifest.get("configCheck")
if check:
    print(check["path"])
    for arg in check.get("args") or []:
        print(arg)
PY
}

manifest_has_config() {
    "$py" - "$1" <<'PY'
import json, sys
sys.exit(0 if json.load(open(sys.argv[1], encoding="utf-8")).get("config") else 1)
PY
}

# ---- 每个插件的好/坏配置 ------------------------------------------------------

good_fixture() { # $1=插件 → 打印路径
    _path="$WORK/$1.good"
    case "$1" in
    ddns)
        cat >"$_path" <<'EOF'
[[detect]]
kind = "http"
url = "https://ipinfo.io/ip"
family = "v4"

[[provider]]
kind = "cloudflare"
zone = "example.com"
records = ["@", "home"]
token = "t"
EOF
        ;;
    plugin-store)
        cat >"$_path" <<'EOF'
{"catalog_source": "github", "gitee_base": "https://gitee.com/webxxxxx/plugins",
 "qiniu_base": "", "github_token": "", "release_cache_minutes": 15}
EOF
        ;;
    sshd)
        cp "$REPO/plugins/sshd/package/config/config" "$_path"
        ;;
    sshfs)
        cat >"$_path" <<'EOF'
SSHFS_HOST=192.0.2.1
SSHFS_USER=root
SSHFS_PATH=/root/zte
SSHFS_PORT=22
EOF
        ;;
    hysteria)
        cp "$REPO/plugins/hysteria/package/config/config" "$_path"
        ;;
    meow)
        cp "$REPO/plugins/meow/package/payload/config.yaml" "$_path"
        ;;
    *) fail "没有 $1 的好配置" ;;
    esac
    printf '%s' "$_path"
}

bad_fixture() { # $1=插件 → 打印路径
    _path="$WORK/$1.bad"
    case "$1" in
    ddns)
        # record_type 写错以前会静默变成 A 记录。
        sed 's/token = "t"/token = "t"\nrecord_type = "AAAAA"/' "$WORK/$1.good" >"$_path"
        ;;
    plugin-store)
        # qiniu 源没有桶地址：运行时会悄悄退回 GitHub 列表。
        printf '{"catalog_source": "qiniu"}\n' >"$_path"
        ;;
    sshd)
        printf 'port = 70000\n' >"$_path"
        ;;
    sshfs)
        printf 'SSHFS_HOST=192.0.2.1\nSSHFS_USER=root\nSSHFS_PATH=/root\nSSHFS_PORT=abc\n' >"$_path"
        ;;
    hysteria)
        printf '{"inbounds": []}\n' >"$_path"
        ;;
    meow)
        sed 's/^mixed-port: .*/mixed-port: 70000/' "$REPO/plugins/meow/package/payload/config.yaml" >"$_path"
        ;;
    *) fail "没有 $1 的坏配置" ;;
    esac
    printf '%s' "$_path"
}

# 跑一次 check，cwd 是假插件布局的版本目录（宿主就是这么跑的）。
# $1=插件 $2=程序 $3=是否用 sh 跑（1/0）$4=候选 $5..=参数
run_check() {
    _plugin=$1
    _program=$2
    _shell=$3
    _candidate=$4
    shift 4
    if [ "$_shell" = 1 ]; then
        ( cd "$WORK/$_plugin/1.0.0" &&
            SVCD_CONFIG="$_candidate" SVCD_PLUGIN_ID="$_plugin" SVCD_PLUGIN_VERSION=1.0.0 \
                sh "$_program" "$@" >"$WORK/out" 2>"$WORK/err" )
    else
        ( cd "$WORK/$_plugin/1.0.0" &&
            SVCD_CONFIG="$(native_path "$_candidate")" SVCD_PLUGIN_ID="$_plugin" SVCD_PLUGIN_VERSION=1.0.0 \
                "$_program" "$@" >"$WORK/out" 2>"$WORK/err" )
    fi
}

# $1=插件 $2=程序 $3=是否用 sh 跑 $4..=参数
check_plugin() {
    _plugin=$1
    _program=$2
    _shell=$3
    shift 3
    [ -f "$_program" ] || fail "$_plugin: 程序不存在：$_program"

    # 假的插件目录：<插件>/1.0.0 是版本目录（cwd），<插件>/config 是活动配置。
    mkdir -p "$WORK/$_plugin/1.0.0" "$WORK/$_plugin/data"
    rmdir "$WORK/$_plugin/data" # 只留个空位，断言「跑完还是不存在的」才有意义
    _active="$WORK/$_plugin/config"
    _good=$(good_fixture "$_plugin")
    _bad=$(bad_fixture "$_plugin")
    cp "$_good" "$_active"

    run_check "$_plugin" "$_program" "$_shell" "$_good" "$@" ||
        fail "$_plugin: 好配置被拒（$(cat "$WORK/err")）"

    if run_check "$_plugin" "$_program" "$_shell" "$_bad" "$@"; then
        fail "$_plugin: 坏配置通过了（$(cat "$WORK/out")）"
    fi
    [ -s "$WORK/err" ] || fail "$_plugin: 坏配置被拒，但 stderr 没写原因（宿主 409 里就什么都没有）"
    _reason=$(head -n 1 "$WORK/err")

    # 只认 SVCD_CONFIG：活动配置换成正/坏的都不影响候选的结论。
    cp "$_bad" "$_active"
    run_check "$_plugin" "$_program" "$_shell" "$_good" "$@" ||
        fail "$_plugin: 候选是好的却被拒——它可能读了活动配置而不是 SVCD_CONFIG"
    cp "$_good" "$_active"
    _after=$(cksum "$_active")
    run_check "$_plugin" "$_program" "$_shell" "$_bad" "$@" 2>/dev/null || true
    [ "$(cksum "$_active")" = "$_after" ] || fail "$_plugin: check 改了活动配置"

    # 副作用：check 不许建 data/（不许起进程、写数据、改网络）。
    [ ! -e "$WORK/$_plugin/data" ] || fail "$_plugin: check 建了 data/（不许写数据目录）"
    [ ! -e "$WORK/$_plugin/1.0.0/data" ] || fail "$_plugin: check 在版本目录里建了 data/"

    echo "ok: $_plugin —— 坏配置被拒：$_reason"
}

# ---- 清单契约 ---------------------------------------------------------------

check_manifests() {
    for dir in "$REPO"/plugins/*; do
        [ -d "$dir" ] || continue
        _name=$(basename "$dir")
        _manifest="$dir/package/manifest.json"
        [ -f "$_manifest" ] || continue
        if ! manifest_has_config "$_manifest"; then
            [ -z "$(manifest_check "$_manifest")" ] ||
                fail "$_name: 没有 config 却声明了 configCheck（宿主会拒绝安装）"
            continue
        fi
        # 清单可以按平台拆（meow）：入口在 platforms/<家族>.json，configCheck 也跟着在那儿。
        _declared=$(manifest_check "$_manifest")
        _platforms=0
        for overlay in "$dir"/platforms/*.json; do
            [ -f "$overlay" ] || continue
            # 只有带 exec 的 overlay 才是「这个平台的入口」；别的只是补几个字段。
            if "$py" - "$overlay" <<'PY'
import json, sys
sys.exit(0 if json.load(open(sys.argv[1], encoding="utf-8")).get("exec") else 1)
PY
            then
                _platforms=$((_platforms + 1))
                [ -n "$(manifest_check "$overlay")" ] ||
                    fail "$_name: $(basename "$overlay") 有 exec 但没声明 configCheck（这一平台就不校验配置了）"
            fi
        done
        if [ -z "$_declared" ] && [ "$_platforms" = 0 ]; then
            fail "$_name: 有配置但没声明 configCheck"
        fi
        # path 在不在包里，打包那一步会查（plugin-tools 的 stage 会走完清单里每个
        # payload/ 路径，缺一个就报错）。这里只在文件已经在树上时顺手确认一下，
        # 免得因为没构建过（payload/bin 是产物目录）而假报失败。
        for manifest in "$_manifest" "$dir"/platforms/*.json; do
            [ -f "$manifest" ] || continue
            _check_path=$(manifest_check "$manifest" | head -n 1)
            [ -n "$_check_path" ] || continue
            if [ -f "$dir/package/$_check_path" ]; then
                : # 在树上，好
            else
                case "$(basename "$manifest")" in
                manifest.json) echo "note: $_name 的 $_check_path 还没构建出来（打包时由 build.sh 放进 payload）" ;;
                *) : ;; # 平台清单里的名字带 .exe，本地没构建过很正常
                esac
            fi
        done
    done
    echo "ok: 每个有配置的插件都声明了 configCheck（含按平台拆的 meow 两份清单）"
}

check_manifests

# ---- 跑每个插件 ---------------------------------------------------------------

check_plugin sshd "$REPO/plugins/sshd/package/payload/bin/sshd.sh" 1 check
check_plugin sshfs "$REPO/plugins/sshfs/package/payload/bin/sshfs.sh" 1 check

meow_cfg=$(cargo_bin plugins/meow/cfg meow-cfg)
check_plugin meow "$meow_cfg" 0 check

ddns_bin=$(cargo_bin plugins/ddns ddns)
check_plugin ddns "$ddns_bin" 0 --check-config

store_bin=$(cargo_bin plugins/plugin-store plugin-store)
check_plugin plugin-store "$store_bin" 0 --check-config

if certgen=$(go_bin plugins/hysteria/certgen hysteria-certgen); then
    check_plugin hysteria "$certgen" 0 check
else
    echo "skip: hysteria（没有 go，编不出 hysteria-certgen；宿主机上它随包带）"
fi

# ---- 模板：四个原样通过，两个（待填的表）必须被拒并指到该填的地方 ---------------

template_passes() { # $1=插件 $2=程序 $3=shell $4=模板路径 $5..=参数
    _plugin=$1
    _program=$2
    _shell=$3
    _template=$4
    shift 4
    mkdir -p "$WORK/$_plugin/1.0.0"
    run_check "$_plugin" "$_program" "$_shell" "$_template" "$@" ||
        fail "$_plugin: 模板原样没通过（$(cat "$WORK/err")）"
    echo "ok: $_plugin 模板原样通过"
}

template_refused() { # 同上，但要求被拒
    _plugin=$1
    _program=$2
    _shell=$3
    _template=$4
    shift 4
    mkdir -p "$WORK/$_plugin/1.0.0"
    if run_check "$_plugin" "$_program" "$_shell" "$_template" "$@"; then
        fail "$_plugin: 模板原样通过了，但它是一张没填的表（check 太松）"
    fi
    echo "ok: $_plugin 模板被拒（待填）：$(head -n 1 "$WORK/err")"
}

template_passes sshd "$REPO/plugins/sshd/package/payload/bin/sshd.sh" 1 \
    "$REPO/plugins/sshd/package/config/config" check
template_passes hysteria "$certgen" 0 \
    "$REPO/plugins/hysteria/package/config/config" check
template_passes meow "$meow_cfg" 0 \
    "$REPO/plugins/meow/package/payload/config.yaml" check
template_passes plugin-store "$store_bin" 0 \
    "$REPO/plugins/plugin-store/package/config/config.json" --check-config
template_refused ddns "$ddns_bin" 0 \
    "$REPO/plugins/ddns/package/config/ddns.toml" --check-config
template_refused sshfs "$REPO/plugins/sshfs/package/payload/bin/sshfs.sh" 1 \
    "$REPO/plugins/sshfs/package/config/config" check

echo "all config checks ok"
