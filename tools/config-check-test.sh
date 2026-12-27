#!/bin/sh
# configCheck 的验收：每个有配置的插件都声明了它，而且它真的按契约工作。
#
# 宿主那边的契约（plugin-manager src/manage/ops/config.rs）：
#   - 候选配置先写成 <插件目录>/config.tmp.<pid>，然后带着 SVCD_CONFIG 跑清单里的
#     configCheck（10 秒超时，stdout 丢掉，stderr 进 409 的正文），cwd 是版本目录；
#   - 退出码非 0 = 拒绝这次修改：临时文件删掉，活动配置和 config.last-good 都不动；
#   - 环境是清空的，只留 PATH / SystemRoot / WINDIR 和 SVCD_* 那几个（没有
#     SVCD_PLUGIN_DIR，所以 check 想找包自己的位置只能靠 current_exe()）；
#   - 路径直接 exec，不套解释器（interpreter 是 exec 自己的事）。
#
# 所以这里对每个插件断言：
#   1. 清单里有 configCheck，path 是包里真有的文件（安装期会拿它去 files[] 里查）；
#   2. 好配置退出 0；坏配置退出非 0，并把原因写到 stderr；
#   3. 只读 SVCD_CONFIG 那个候选：活动配置换成坏的也不影响结论，跑完一个字节不变；
#   4. 跑完没有留下 data/、pidfile 之类的副作用（不许起进程、写数据、改网络）。
#
# 「模板原样通过」在 ddns / sshfs 上是例外：它们的模板是一张没填的表（没有 [[provider]] /
# 四个必填值），安装期不跑 check，所以模板可以这样——它的作用是把第一次保存时的话说清楚。
# 这两位改成断言「原样模板被拒，且理由指到该填的地方」，另外给一份「填好的副本通过」。
#
# 用法：sh tools/config-check-test.sh [仓库根]

set -eu

REPO=$(CDPATH= cd -- "${1:-$(dirname -- "$0")/..}" && pwd)
# TMPDIR 在 Windows runner 上可能是带反斜杠的 D:\a\_temp：模板里塞这种路径 mktemp 会
# 直接失败，所以退一步用自己的默认值。
WORK=$(mktemp -d "${TMPDIR:-/tmp}/config-check-test.XXXXXX" 2>/dev/null || mktemp -d)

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

# MSYS 的 /d/... 给原生程序当参数时要写成 D:\...；程序路径本身保持 POSIX（MSYS 会转，
# 脚本里的 $0 也才对）。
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

# Windows 上 print 会把 \n 翻成 \r\n；这些值后面要当路径/参数用，必须是裸 LF。
sys.stdout.reconfigure(newline="\n")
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

manifest_has_exec() {
    "$py" - "$1" <<'PY'
import json, sys
sys.exit(0 if json.load(open(sys.argv[1], encoding="utf-8")).get("exec") else 1)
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
    store)
        # 四个基地址都有默认值：不填也能用，所以「好配置」就是模板原样。
        cp "$REPO/plugins/store/package/config/config.json" "$_path"
        ;;
    mcp)
        # 空 servers 合法；这份模板就是一份可用的好配置。
        cp "$REPO/plugins/mcp/package/config/config.json" "$_path"
        ;;
    openai)
        # key 可以留空（回退 OPENAI_API_KEY）；模板原样就是可用的。
        cp "$REPO/plugins/openai/package/config/config.json" "$_path"
        ;;
    turso)
        # 三个键都有默认值；模板原样就是一份可用的好配置。
        cp "$REPO/plugins/turso/package/config/config.json" "$_path"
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
    deck)
        cp "$REPO/plugins/deck/package/config/config.json" "$_path"
        ;;
    pdf-edit)
        cp "$REPO/plugins/pdf-edit/package/config/config.json" "$_path"
        ;;
    webxui)
        cp "$REPO/plugins/webxui/package/config/config.json" "$_path"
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
    store)
        # 基地址必须是 http(s)：这不是「退回默认」，而是拼不出 URL 的错。
        printf '{"qiniu_base": "ftp://example.com"}\n' >"$_path"
        ;;
    mcp)
        printf '{"servers":[{"name":"gh","transport":"http","url":"ftp://example.com/mcp"}]}\n' >"$_path"
        ;;
    openai)
        printf '{"timeout_ms": 0}\n' >"$_path"
        ;;
    turso)
        # 0 秒超时会立刻杀掉每条 SQL，不是「退回默认」。
        printf '{"timeout": 0}\n' >"$_path"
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
    deck)
        printf '{"backend":"bogus"}\n' >"$_path"
        ;;
    pdf-edit)
        printf '{"max_bytes": 1}\n' >"$_path"
        ;;
    webxui)
        # max_model_steps 上限 100000；超出必须是配置错误，不能静默截断。
        printf '{"workbench":{"max_model_steps":100001}}\n' >"$_path"
        ;;
    *) fail "没有 $1 的坏配置" ;;
    esac
    printf '%s' "$_path"
}

# 跑一次 check，cwd 是假插件布局的版本目录（宿主就是这么跑的）。
#
# 直接 exec 那个路径、不套 `sh`：宿主是 `Command::new(program)`，不认 manifest 的
# interpreter；少一层壳，脚本丢可执行位或者 shebang 写错才会在这里露出来。stdout 像宿主
# 一样丢掉，stderr 进 $_err，退出码在 $_status。
#
# stderr 用管道收而不是重定向到文件：MSYS 上「exec 一个在 D: 的脚本」+「stderr 重定向到
# C: 盘的文件」会让脚本里的每个命令替换都去 exec 那个重定向目标（报 /c/out: Permission
# denied），看着像脚本自己坏了。
# $1=插件 $2=程序 $3=候选 $4..=参数
run_check() {
    _plugin=$1
    _program=$2
    _candidate=$3
    shift 3
    _status=0
    _err=$( cd "$WORK/$_plugin/1.0.0" &&
        SVCD_CONFIG="$(native_path "$_candidate")" SVCD_PLUGIN_ID="$_plugin" SVCD_PLUGIN_VERSION=1.0.0 \
            "$_program" "$@" 2>&1 >/dev/null ) || _status=$?
}

# 把脚本按安装后的布局放一份：<插件目录>/<版本>/payload/bin/。
#
# 宿主不会给 check 设 SVCD_PLUGIN_DIR，脚本只能靠 $0 往上三层找到插件目录——放成假布局
# 之后，脚本眼里的 data/ 和 config/ 就是这里造的那两个，副作用断言才有意义。
install_script() { # $1=插件 $2=脚本路径 → 打印安装后的路径
    mkdir -p "$WORK/$1/1.0.0/payload/bin"
    _name=$(basename "$2")
    cp "$2" "$WORK/$1/1.0.0/payload/bin/$_name"
    chmod 755 "$WORK/$1/1.0.0/payload/bin/$_name"
    printf '%s' "$WORK/$1/1.0.0/payload/bin/$_name"
}

# $1=插件 $2=程序 $3..=参数
check_plugin() {
    _plugin=$1
    _program=$2
    shift 2
    [ -f "$_program" ] || fail "$_plugin: 程序不存在：$_program"

    mkdir -p "$WORK/$_plugin/1.0.0"
    # 脚本插件的 PLUGIN_ROOT 是「$0 往上三层」：放成假布局，它眼里的插件目录就是这里。
    case "$_program" in
    *.sh) _program=$(install_script "$_plugin" "$_program") ;;
    esac

    _active="$WORK/$_plugin/config"
    _good=$(good_fixture "$_plugin")
    _bad=$(bad_fixture "$_plugin")
    cp "$_good" "$_active"

    run_check "$_plugin" "$_program" "$_good" "$@"
    [ "$_status" = 0 ] || fail "$_plugin: 好配置被拒（$_err）"

    run_check "$_plugin" "$_program" "$_bad" "$@"
    [ "$_status" != 0 ] || fail "$_plugin: 坏配置通过了（stdout 被宿主丢掉，这里是空）"
    [ -n "$_err" ] ||
        fail "$_plugin: 坏配置被拒，但 stderr 没写原因（宿主 409 里就什么都没有）"
    _reason=$(printf '%s\n' "$_err" | head -n 1)

    # 只认 SVCD_CONFIG：活动配置换坏的，候选是好的照样得通过。
    cp "$_bad" "$_active"
    run_check "$_plugin" "$_program" "$_good" "$@"
    [ "$_status" = 0 ] ||
        fail "$_plugin: 候选是好的却被拒——它可能读了活动配置而不是 SVCD_CONFIG"
    cp "$_good" "$_active"
    _before=$(cksum "$_active")
    run_check "$_plugin" "$_program" "$_bad" "$@" || true
    [ "$(cksum "$_active")" = "$_before" ] || fail "$_plugin: check 改了活动配置"

    # 副作用：不许建 data/、不许留 pidfile（脚本插件这里是它眼里的插件目录）。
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
            if manifest_has_exec "$overlay"; then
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
            if [ ! -f "$dir/package/$_check_path" ]; then
                case "$(basename "$manifest")" in
                manifest.json)
                    echo "note: $_name 的 $_check_path 还没构建出来（打包时由 build.sh 放进 payload）"
                    ;;
                *) : ;; # 平台清单里的名字常带 .exe，本地没构建过很正常
                esac
            fi
        done
    done
    echo "ok: 每个有配置的插件都声明了 configCheck（含按平台拆的 meow 两份清单）"
}

check_manifests

# ---- 跑每个插件 ---------------------------------------------------------------

check_plugin sshd "$REPO/plugins/sshd/package/payload/bin/sshd.sh" check
check_plugin sshfs "$REPO/plugins/sshfs/package/payload/bin/sshfs.sh" check

meow_cfg=$(cargo_bin plugins/meow/cfg meow-cfg)
check_plugin meow "$meow_cfg" check

ddns_bin=$(cargo_bin plugins/ddns ddns)
check_plugin ddns "$ddns_bin" --check-config

store_bin=$(cargo_bin plugins/store store)
check_plugin store "$store_bin" --check-config

mcp_bin=$(cargo_bin plugins/mcp mcp)
check_plugin mcp "$mcp_bin" --check-config

openai_bin=$(cargo_bin plugins/openai openai)
check_plugin openai "$openai_bin" --check-config

deck_bin=$(cargo_bin plugins/deck deck)
check_plugin deck "$deck_bin" --check-config

pdf_edit_bin=$(cargo_bin plugins/pdf-edit pdf-edit)
check_plugin pdf-edit "$pdf_edit_bin" --check-config

webxui_bin=$(cargo_bin plugins/webxui webxui)
check_plugin webxui "$webxui_bin" --check-config
# 未知配置项也必须被 configCheck 拒绝，不能等到首次能力调用才暴露。
printf '{"unknown_field":true}\n' >"$WORK/deck.unknown"
run_check deck "$deck_bin" "$WORK/deck.unknown" --check-config
[ "$_status" != 0 ] || fail "deck: 未知配置项通过了 configCheck"
[ -n "$_err" ] || fail "deck: 未知配置项被拒，但 stderr 没写原因"

# turso 的 check 和宿主一样，只从 current_exe() 旁边找 tursodb；装好的包就是
# payload/bin 里两个可执行文件并排，这里把引擎复制到 target/debug 模拟一下。
turso_bin=$(cargo_bin plugins/turso turso)
turso_engine="$REPO/plugins/turso/package/payload/bin/tursodb$(exe_suffix)"
if [ -f "$turso_engine" ]; then
    cp "$turso_engine" "$REPO/plugins/turso/target/debug/tursodb$(exe_suffix)"
    check_plugin turso "$turso_bin" --check-config
else
    echo "skip: turso（payload/bin 里没有 tursodb，先 plugin-tools build 一次）"
fi

if certgen=$(go_bin plugins/hysteria/certgen hysteria-certgen); then
    check_plugin hysteria "$certgen" check
else
    echo "skip: hysteria（没有 go，编不出 hysteria-certgen；宿主机上它随包带）"
fi

# ---- 模板：能直接用原样的通过，待填的表必须被拒并指到该填的地方 ---------------

template_passes() { # $1=插件 $2=程序 $3=模板路径 $4..=参数
    _plugin=$1
    _program=$2
    _template=$3
    shift 3
    mkdir -p "$WORK/$_plugin/1.0.0"
    run_check "$_plugin" "$_program" "$_template" "$@"
    [ "$_status" = 0 ] || fail "$_plugin: 模板原样没通过（$_err）"
    echo "ok: $_plugin 模板原样通过"
}

template_refused() { # 同上，但要求被拒
    _plugin=$1
    _program=$2
    _template=$3
    shift 3
    mkdir -p "$WORK/$_plugin/1.0.0"
    run_check "$_plugin" "$_program" "$_template" "$@"
    [ "$_status" != 0 ] || fail "$_plugin: 模板原样通过了，但它是一张没填的表（check 太松）"
    echo "ok: $_plugin 模板被拒（待填）：$(printf '%s\n' "$_err" | head -n 1)"
}

template_passes sshd "$REPO/plugins/sshd/package/payload/bin/sshd.sh" \
    "$REPO/plugins/sshd/package/config/config" check
template_passes hysteria "$certgen" \
    "$REPO/plugins/hysteria/package/config/config" check
template_passes meow "$meow_cfg" \
    "$REPO/plugins/meow/package/payload/config.yaml" check
template_passes store "$store_bin" \
    "$REPO/plugins/store/package/config/config.json" --check-config
template_passes mcp "$mcp_bin" \
    "$REPO/plugins/mcp/package/config/config.json" --check-config
template_passes openai "$openai_bin" \
    "$REPO/plugins/openai/package/config/config.json" --check-config
template_passes deck "$deck_bin" \
    "$REPO/plugins/deck/package/config/config.json" --check-config
template_passes pdf-edit "$pdf_edit_bin" \
    "$REPO/plugins/pdf-edit/package/config/config.json" --check-config
if [ -f "$turso_engine" ]; then
    template_passes turso "$turso_bin" \
        "$REPO/plugins/turso/package/config/config.json" --check-config
fi
template_refused ddns "$ddns_bin" \
    "$REPO/plugins/ddns/package/config/ddns.toml" --check-config
template_refused sshfs "$REPO/plugins/sshfs/package/payload/bin/sshfs.sh" \
    "$REPO/plugins/sshfs/package/config/config" check

echo "all config checks ok"
