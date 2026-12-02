#!/bin/sh
# meow：包装 vendor/meow-rs 编译出来的二进制。
#
# 三个文件，各管各的：
#   <插件目录>/config            我们自己那份（控制台改的就是它）：端口、DNS、规则集、
#                                监听器……是唯一真源。里面可以写 @DATA@ / %DATA% 占位符，
#                                不用自己换成真路径——渲染时才换。
#   <插件目录>/data/config.yaml  meow 实际启动用的那份（-f 指它）：每次 start 从 config
#                                渲染出来，再把订阅生成的 proxies / proxy-groups / rules
#                                合进来（从上一份运行时配置里搬）。面板上「添加订阅」时
#                                meow 重写的也是这一份——我们自己的 config 一个字不动。
#   <插件目录>/state             我们自己的：只缓存代理类型（proxy-mode），页面上的选择器写它。
#   <插件目录>/data              运行数据：meow 的 geo 库、pid、`-d` 指过来的缓存、上面那份
#                                config.yaml 与它的 .bak。宿主升级时保留它；升级前的老位置
#                                在 <data>/meow，启动时搬进来。
#
# 运行形态由 state 里的 proxy-mode 决定（缺省 off）。受管键按形态自动写进我们自己的
# config，再渲染进运行时那份；订阅的 proxies / proxy-groups / rules 只活在运行时那份里。
# 缺省值不能是 pc：刚装好既没有订阅、也没有可用的出口，这时要是在 tun / tproxy 形态下
# 起来，整机流量就被导进一个转不出去的内核，表现就是断网。页面上选了 tun / tproxy 才
# 接管流量，选择记在 state 里，升级和重启都还认。
# 三种形态：
#   off    不接管流量：只开 mixed-port 当普通 HTTP/SOCKS 代理，tproxy / tun 都不开。
#   pc     本机透明代理。Linux：优先 tproxy-port + routing-mark（meow 自己装 nft 规则）；
#          内核没有 nft 时改走 listeners 里的 tproxy-pc + meow-pc-fw.sh 的 iptables
#          nat OUTPUT 规则。Windows：tun + fake-ip（见 meow.ps1）。页面上的「tun」就是它。
#   router 网关：iptables 规则由 meow-fw.sh 成对管理，meow 只在 0.0.0.0:<tproxy-port>
#          上开 tproxy 入口（需要 root + iptables；没有 nf_tables 的内核也能用）。
#          页面上的「tproxy」就是它。
#
# 宿主监督的 exec 就是 meow 本身（exec.args = run，脚本最后 exec 掉自己）：没有看护
# shell，`ps` 里只有 meow 一个进程。宿主的三段生命周期各管一段：
#   start    每次 spawn 之前跑一次、必须退出：迁移/播 geo 库/生成 config/按形态写受管键，
#            再用 `meow -t` 校验；选中的形态起不来就先降成 off（插件照常起，页面才打得开）。
#   started  就绪之后、Running 之前跑一次：router 等端口监听再挂 LAN 的 iptables；
#            Linux 的 pc 确认 tproxy 真在监听，没 nft 时再挂本机 iptables OUTPUT。
#   stop     进程消失之后收尾：撤规则、删 pidfile；秒退（<10s）的崩溃顺手降成 off。
# 清单里 exec.ready 是 exec：宿主 spawn 完就算启动，stdout 只进日志，没有协议通道（#342）。
# 页面 A 的代理类型选择器走能力钩子（meow.sh hook mode）：宿主每次调用起一个短命进程，
# arguments 从 stdin 读，它的 stdout 就是这次调用的结果。钩子只写 state 并回 restart=true，
# 真正按新形态重建由页面调 POST /api/v1/services/meow/restart——宿主停整组、跑 start、
# 重新 exec，钩子自己既不起进程也不杀进程。
set -u

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)          # payload/：yacd、cn_domains 在这一层
# 宿主给插件的三个目录之一是 SVCD_PLUGIN_DIR（安装目录）。手跑时没有它，就按脚本
# 自己的位置往上三层推（<插件>/<版本>/payload/bin/meow.sh）。
PLUGIN_ROOT=$(CDPATH= cd -- "${SVCD_PLUGIN_DIR:-$HERE/../../..}" && pwd)
# 插件的数据只能落在插件目录里：<插件目录>/data。宿主升级、卸载（不带 --purge）都
# 保留它；meow 的 geo 库、pid、`-d` 指过来的缓存全在这里。
DATA="$PLUGIN_ROOT/data"
PIDFILE="$DATA/meow.pid"
# 这一代进程是什么时候起来的：stop 用它判断「秒退」还是「跑了一阵才死」。
STARTED_AT="$DATA/meow.started"
CONFIG="$PLUGIN_ROOT/config"                     # 我们自己那份（控制台改它）：唯一真源，允许占位符
RUNTIME="$DATA/config.yaml"                      # meow 实际启动用的：config 渲染 + 订阅那几块
HELPER="$HERE/meow-cfg"                          # 配置层的实现（Rust，Windows 那份是同一个）
[ -f "$HELPER" ] || HELPER="$HERE/meow-cfg.exe"  # 只有 Windows 上才带 .exe
LEGACY_CONFIG="$PLUGIN_ROOT/meow.yaml"           # 1.2/1.3 的布局：meow 的配置曾放这里
TEMPLATE="$ROOT/config.yaml"                     # 包里的出厂模板
STATE="$PLUGIN_ROOT/state"                       # 我们自己的：只缓存代理类型（+ router 的可选覆盖）
FW="$HERE/meow-fw.sh"                            # router 形态：iptables PREROUTING
PCFW="$HERE/meow-pc-fw.sh"                       # pc 形态没有 nft 时：iptables OUTPUT
SDK="$ROOT/lib/svcd-plugin.sh"                   # 宿主 SDK：通道循环与能力分发

# meow 的 geo 库和 rule-provider 的表都只在它的「家目录」（-d，也就是 <插件目录>/data）
# 里找：file 型 provider 的 path 还受 resolve_contained 约束，指不到数据目录外面。所以
# 放在 config 旁边（<插件目录>/<名字>，手搭的那套就是这么放的）也得搬进来才算数：
#   Country.mmdb      精简版（130 KB）：很多路由器直连不通 GitHub，meow 自己下 7 MB 会失败，
#                     而 GEOIP 规则没有库整份配置都起不来；
#   cn_domains.yaml   file 型 rule-provider 的表（古典写法，DOMAIN-SUFFIX,…）；
#   GeoLite2-ASN.mmdb / geosite.dat  见下面空的占位。
# 数据目录里已经有了就不动——那可能是 meow 自己更新过的。
seed_data_files() {
    for _name in Country.mmdb cn_domains.yaml GeoLite2-ASN.mmdb geosite.dat; do
        [ -f "$DATA/$_name" ] && continue
        _src=''
        if [ -f "$PLUGIN_ROOT/$_name" ]; then
            _src="$PLUGIN_ROOT/$_name"
        elif [ -f "$ROOT/$_name" ]; then
            _src="$ROOT/$_name"
        fi
        [ -n "$_src" ] || continue
        _seed="$DATA/$_name.tmp.$$"
        if cp "$_src" "$_seed" 2>/dev/null && mv "$_seed" "$DATA/$_name" 2>/dev/null; then
            echo "meow: 已把 $_src 放进 $DATA" >&2
        else
            rm -f "$_seed"
        fi
    done
    # 这两份 meow 只在文件缺失时去 GitHub 下，而 GEOIP / GEOSITE / IP-ASN 规则一用到就下：
    # 路由器的上游还没通时那一步会一直卡着，插件跟着起不来。放个空文件占位，meow 就当它
    # 存在——用不到就不读；用到了 GEOSITE 只是不命中，IP-ASN 会当场报「库加载失败」而不是
    # 卡在下载上。有真的库就替换掉这两个空文件。
    for _name in GeoLite2-ASN.mmdb geosite.dat; do
        [ -f "$DATA/$_name" ] && continue
        if : > "$DATA/$_name" 2>/dev/null; then
            echo "meow: 已放一个空的 $_name 占位，免得 meow 去 GitHub 下（有真的就替换掉它）" >&2
        fi
    done
    return 0
}

# 1.2/1.3 把数据放在插件目录之外，两种老位置：默认根布局下是 <data>/meow（插件目录的
# 上上级同名目录），手跑时是 <插件目录>/.data/meow。第一次启动搬进来：geo 库跟着走。
migrate_legacy() {
    [ -d "$DATA" ] && return 0
    for old in "$PLUGIN_ROOT/../../meow" "$PLUGIN_ROOT/.data/meow"; do
        [ -d "$old" ] || continue
        if mv "$old" "$DATA" 2>/dev/null; then
            echo "meow: 旧数据 $old 已搬到 $DATA" >&2
        fi
        return 0
    done
    return 0
}

migrate_legacy
mkdir -p "$DATA" 2>/dev/null || true
seed_data_files

# 能力通道（页面 A 的代理类型选择器）用 SDK；sync 会把 sdk/shell 的副本刷到 payload/lib。
if [ -f "$SDK" ]; then . "$SDK"; fi

# ---- 我们的状态（只缓存代理类型） ----

# 顶层标量：只认行首的 `键: 值`，去掉行尾注释、引号和首尾空白。
our() {
    sed -n "s/^$1:[[:space:]]*\([^#]*\).*/\1/p" "$STATE" 2>/dev/null \
        | head -n 1 \
        | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' -e 's/^"//' -e 's/"$//' -e "s/^'//" -e "s/'$//"
}

# 我们的设置里取一个键，缺省用第二个参数。
our_or() {
    _value=$(our "$1")
    if [ -z "$_value" ] || [ "$_value" = null ]; then
        printf '%s' "$2"
    else
        printf '%s' "$_value"
    fi
}

mode_of() {
    _mode=$(our proxy-mode)
    case "$_mode" in
        '') printf 'off' ;;
        off|pc|router) printf '%s' "$_mode" ;;
        *) echo "meow: 缓存里的 proxy-mode 只能是 off、pc 或 router（现在是 '$_mode'）" >&2; return 1 ;;
    esac
}

# 页面上的三个选项（代理类型）与实际形态的对应：tun ↔ pc，tproxy ↔ router。
label_of() {
    case "${1:-}" in
        pc) printf 'tun' ;;
        router) printf 'tproxy' ;;
        *) printf 'off' ;;
    esac
}

mode_of_label() {
    case "${1:-}" in
        off) printf 'off' ;;
        tun) printf 'pc' ;;
        tproxy) printf 'router' ;;
        *) return 1 ;;
    esac
}

# 网关形态（iptables + tproxy 入口）只有 Linux 有。
is_linux() {
    case "$(uname -s 2>/dev/null)" in
        Linux) return 0 ;;
    esac
    return 1
}

is_port() {
    case "${1:-}" in
        ''|*[!0-9]*) return 1 ;;
    esac
    [ "$1" -ge 1 ] && [ "$1" -le 65535 ]
}

# 本机 tproxy 的防火墙引擎：有 nft 就用 meow 自带的托管规则；没有就退回 iptables
# nat OUTPUT（很多路由器/老内核只有 iptables）。两者都没有时宁可报错降成 off，
# 也不要起一个看着在跑、实际没接管流量的「tun」。
nft_available() {
    command -v nft >/dev/null 2>&1 && nft list tables >/dev/null 2>&1
}

iptables_available() {
    command -v iptables >/dev/null 2>&1 &&
        iptables -t nat -L OUTPUT -n >/dev/null 2>&1
}

pc_engine() {
    if nft_available; then
        printf 'nft'
    elif iptables_available; then
        printf 'iptables'
    else
        printf 'none'
    fi
}

# 上一次启动用的是 iptables 本机规则的话，先把旧规则摘掉。prepare / stop 都会跑，
# 正好顺手清掉崩溃/强杀留下的黑洞。
# 不看 state：state 丢了、或者规则是上一版留下的，也要能摘干净——脚本自己是幂等的，
# iptables 不可用时 down 直接返回 0。
clean_pc_firewall() {
    [ -f "$PCFW" ] || return 0
    sh "$PCFW" down >/dev/null 2>&1 || true
    return 0
}

# meow 被 SIGKILL / abort 时不会走它自己的 RAII 删表，`meow_tproxy_*` 会留下来把本机
# TCP 重定向到一个没人监听的端口。stop 时 meow 已经死了，这里按前缀扫一遍删掉；
# 删不掉（还有进程在用、权限不够）就留给下一次启动，至少别静默断网。
clean_stale_nft() {
    is_linux || return 0
    command -v nft >/dev/null 2>&1 || return 0
    _with_timeout nft list tables 2>/dev/null |
        awk '$2 == "inet" && $3 ~ /^meow_tproxy(_|$)/ { print $3 }' |
        while IFS= read -r _table; do
            [ -n "$_table" ] || continue
            if _with_timeout nft delete table inet "$_table" 2>/dev/null; then
                echo "meow: 已清掉残留的 nft 表 inet $_table" >&2
            else
                echo "meow: 残留 nft 表 inet $_table 删不掉（可能还有进程在用）" >&2
            fi
        done
    return 0
}

# 订阅里上游代理的地址 → 可放进 iptables -d 的 IPv4 列表。
# 只解析 proxies 段的 server；域名用系统解析器（此时 meow 还没开始抓流量）。
# 块写法（meow 自己序列化出来的）和行内写法（导入进来的旧配置常这么写）都认。
pc_proxy_servers() {
    [ -f "$RUNTIME" ] || return 0
    awk '
    function clean(s) {
        sub(/[ \t]*#.*$/, "", s)
        gsub(/^[ \t]+|[ \t]+$/, "", s)
        gsub(/"/, "", s)
        gsub(/\047/, "", s)
        return s
    }
    # 行内写法：- {name: n, type: ss, server: 1.2.3.4, port: 443}
    function flow(s,   rest) {
        if (!match(s, /[{,][ \t]*server[ \t]*:/)) return
        rest = substr(s, RSTART + RLENGTH)
        sub(/[,}].*$/, "", rest)
        rest = clean(rest)
        if (rest != "") print rest
    }
    # proxies 的条目通常是顶格 "- name:"，不能把它当成新的顶层键；只有非列表的
    # 顶格行才结束这一段。
    /^[^ \t#]/ {
        if ($0 ~ /^proxies:[ \t]*$/) { inblock = 1; next }
        if (inblock && $0 ~ /^-/) { flow($0); next }
        inblock = 0
        next
    }
    !inblock { next }
    /^[ \t]*-[ \t]*\{/ { flow($0); next }
    /^[ \t]+server:[ \t]*/ {
        v = $0
        sub(/^[ \t]+server:[ \t]*/, "", v)
        v = clean(v)
        if (v != "") print v
    }' "$RUNTIME"
}

is_ipv4() {
    case "${1:-}" in
        ''|*[!0-9.]*) return 1 ;;
    esac
    printf '%s\n' "$1" |
        awk -F. 'NF == 4 { for (i = 1; i <= 4; i++) if ($i < 0 || $i > 255) exit 1; exit 0 } { exit 1 }'
}

# 有 timeout 就套 5 秒；没有就直接跑（Android 的 toybox 也带 timeout）。
_with_timeout() {
    if command -v timeout >/dev/null 2>&1; then
        timeout 5 "$@"
    else
        "$@"
    fi
}

# 上游代理地址 → IPv4，每行一个。三级后备：
#   1. getent（glibc、musl-utils 都有）；
#   2. 插件自带的 meow-cfg resolve（和 meow 用同一个系统解析器，BusyBox / Android 也能用；
#      它自带毫秒超时，没有 timeout applet 的机器也不会卡死）；
#   3. nslookup（OpenWrt 的 BusyBox 一般带这个；只有旧包的 meow-cfg 不认识 resolve 时才走）。
# 只留 v4：本机形态只装 iptables v4 规则，v6 地址根本不会被 REDIRECT，不需要放行。
# 总预算由 pc_proxy_ips 放进 _RESOLVE_DEADLINE；预算用完就当场返回空，不再起子进程。
_resolve_v4() {
    _host=$1
    _raw=''
    _try_nslookup=0
    [ -n "${_RESOLVE_DEADLINE:-}" ] || _RESOLVE_DEADLINE=$(( $(date +%s) + 15 ))
    _left=$(( _RESOLVE_DEADLINE - $(date +%s) ))
    [ "$_left" -gt 0 ] || return 0
    if command -v getent >/dev/null 2>&1; then
        _raw=$(_with_timeout getent ahostsv4 "$_host" 2>/dev/null) || _raw=''
        if [ -z "$_raw" ]; then
            _raw=$(_with_timeout getent hosts "$_host" 2>/dev/null) || _raw=''
        fi
    fi
    if [ -z "$_raw" ] && [ -x "$HELPER" ]; then
        _ms=$(( _left * 1000 ))
        [ "$_ms" -gt 5000 ] && _ms=5000
        _raw=$("$HELPER" resolve --timeout-ms "$_ms" "$_host" 2>/dev/null)
        case "$?" in
        # 0 = 有地址；1 = 解析不出来；3 = 超时。这几种都不再试 nslookup——同一个系统
        # 解析器，再问一遍只会多花一次时间。
        0) ;;
        # 2 = 旧包没有 resolve 子命令；126/127 = helper 根本跑不起来。这两种才退回 nslookup。
        2|126|127) _raw=''; _try_nslookup=1 ;;
        *) _raw='' ;;
        esac
    elif [ -z "$_raw" ]; then
        _try_nslookup=1
    fi
    if [ "$_try_nslookup" = 1 ] && [ -z "$_raw" ] && command -v nslookup >/dev/null 2>&1; then
        _raw=$(_nslookup_v4 "$_host")
    fi
    printf '%s\n' "$_raw" |
        awk '$1 ~ /^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$/ { print $1 }'
}

# nslookup 的两种输出都认：
#   glibc    Name: example.com / Address: 203.0.113.7
#   BusyBox  Name: example.com / Address 1: 203.0.113.7
# 只看 Name: 之后的行——前面的 Address 是 DNS 服务器自己。
_nslookup_v4() {
    _with_timeout nslookup "$1" 2>/dev/null | awk '
        /^[ \t]*Name[ \t]*:/ { named = 1; next }
        named && /^[ \t]*Address[ \t0-9]*:/ {
            for (i = 2; i <= NF; i++)
                if ($i ~ /^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$/) print $i
        }
    '
}

# 配置里用了 proxy-providers 吗？provider 里的节点在远端，shell 这边核对不到地址。
pc_has_providers() {
    [ -f "$RUNTIME" ] || return 1
    awk '
    /^proxy-providers:[ \t]*$/ { inb = 1; next }
    /^proxy-providers:[ \t]*[^ \t#]/ {
        # 行内写法 proxy-providers: {p: {...}}；null / ~ / [] / {} 是「没设」。
        v = $0
        sub(/^proxy-providers:[ \t]*/, "", v)
        if (v !~ /^(null|~|\[\]|\{\})[ \t]*(#.*)?$/) found = 1
        inb = 0
        next
    }
    /^[^ \t#]/ { inb = 0 }
    inb && /^[ \t]+[A-Za-z0-9_.-]+[ \t]*:/ { found = 1 }
    END { exit(found ? 0 : 1) }
    ' "$RUNTIME"
}

# 上游代理地址 → 可放进 iptables -d 的 IPv4 列表。
# 个别域名解析不出来：跳过并告警（同一个系统解析器下它这次也连不上，不会被打环；
# 如果 meow 用 proxy-server-nameserver 另行解析，那个节点仍可能打环——这种配置把节点写成 IP）。
# 一个上游都放行不了：不装规则（那套 catch-all 必然把 meow 自己的出向抓回来，整机断网），
# 让宿主按 started 失败降成 off。
# 整个名单的解析有总预算（MEOW_PC_RESOLVE_BUDGET 秒，默认 15）：过期订阅里的死域名
# 不该把 started 的 90 秒拖爆。
pc_proxy_ips() {
    _servers=$(pc_proxy_servers)
    if pc_has_providers; then
        echo "meow: 配置里有 proxy-providers；本机 iptables 形态拿不到 provider 里的上游地址，" >&2
        echo "meow: 不装规则（装漏了会把 meow 连代理的流量抓回 tproxy）。把节点直接写在 config 里，或先选 off" >&2
        return 1
    fi
    _budget=${MEOW_PC_RESOLVE_BUDGET:-15}
    case "$_budget" in
        ''|*[!0-9]*) _budget=15 ;;
    esac
    _RESOLVE_DEADLINE=$(( $(date +%s) + _budget ))
    _ips=''
    _bad=''
    _domains=0
    for _server in $_servers; do
        # IPv6 字面量不归 iptables v4 管；meow 的 tproxy 本身也只绑 v4。
        case "$_server" in
            *:*) continue ;;
        esac
        if is_ipv4 "$_server"; then
            _ips="$_ips $_server"
            continue
        fi
        _domains=$((_domains + 1))
        _resolved=$(_resolve_v4 "$_server")
        if [ -z "$_resolved" ]; then
            _bad="$_bad $_server"
            continue
        fi
        for _ip in $_resolved; do
            _ips="$_ips $_ip"
        done
    done
    if [ -n "$_bad" ]; then
        echo "meow: 这些上游代理解析不出 IPv4，本次不放行（它们连不上，不会被抓回 tproxy）：$_bad" >&2
    fi
    if [ -z "$_ips" ] && [ "$_domains" -gt 0 ]; then
        echo "meow: 一个上游代理地址都解析不出来；不装规则（装了必然打环、整机断网）" >&2
        return 1
    fi
    printf '%s\n' $_ips | awk 'NF && !seen[$0]++'
}

# ---- meow 配置的小编辑 ----
# 只做三件事：改顶层标量、删顶层键、改块内的标量。注释、顺序和缩进都原样保留，
# 因为这份文件里还有订阅和规则，不能被重新序列化。

# set_key <文件> <键> <值>：有就替换那一行，没有就追加到末尾。值已经一样就一个字不动，
# 行尾注释跟着留着（别把 "mixed-port: null   # 网关不需要…" 改成光秃秃一行）。
set_key() {
    _tmp="$1.tmp.$$"
    awk -v key="$2" -v val="$3" '
        function same(s,   v) {
            v = s
            sub("^" key ":[ \t]*", "", v)
            sub(/[ \t]*#.*$/, "", v)
            gsub(/^[ \t]+|[ \t]+$/, "", v)
            gsub(/^["\047]|["\047]$/, "", v)
            return v == val
        }
        BEGIN { done = 0 }
        $0 ~ "^" key ":[ \t]*" {
            if (same($0)) { print; done = 1; next }
            comment = ""
            if (match($0, /#.*/)) comment = " " substr($0, RSTART)
            print key ": " val comment
            done = 1
            next
        }
        { print }
        END { if (!done) print key ": " val }
    ' "$1" > "$_tmp" && mv "$_tmp" "$1"
}

# del_key <文件> <键>：删掉键本身和它下面的缩进行（块也跟着走）。
# 顶格注释是和键平级的，不在块里，原样留着（删 tproxy-port 时别把下面那行
# "# tproxy-sni 已废弃 …" 一起吃掉）。
del_key() {
    _tmp="$1.tmp.$$"
    awk -v key="$2" '
        BEGIN { skip = 0 }
        /^[^ \t]/ {
            skip = ($0 ~ ("^" key ":[ \t]*"))
            if (skip) next
            print; next
        }
        { if (!skip) print }
    ' "$1" > "$_tmp" && mv "$_tmp" "$1"
}

# 渲染：把我们自己的 config（可以带 @DATA@ / %DATA% 占位符）连同上一份运行时配置里
# 订阅生成的那几块，一起写成 meow 真正启动用的 $DATA/config.yaml。
# 这件事在 Rust 那份里（plugins/meow/cfg，打包进 payload/bin/meow-cfg）：Linux 和
# Windows 共用一套实现，不用在这两个脚本里各写一遍。
render_runtime() {
    if [ ! -f "$HELPER" ]; then
        echo "meow: 缺少 $HELPER（打包时没把 meow-cfg 放进 payload/bin？）" >&2
        return 1
    fi
    "$HELPER" render --config "$CONFIG" --runtime "$RUNTIME" --data "$DATA"
}

# set_block_key <文件> <块> <键> <值>：块里那一行替换，块里没有就补一行；
# 连块都没有就把整块追加到末尾。
# 块头只认 "<块>:"、"<块>: null"、"<块>: ~"、"<块>: {}" 这几种：后三种是 meow 对「这个段
# 没设过」的序列化，先换成真块头再补键。不这么办，键会补到文件末尾，跟原来的空块头凑成
# 同一个键的第二份，meow 直接报 duplicate entry with key。
set_block_key() {
    _tmp="$1.tmp.$$"
    awk -v block="$2" -v key="$3" -v val="$4" '
        function flush() {
            if (inblock && !done) { print "  " key ": " val; done = 1 }
        }
        function unset_header(s) {
            return s ~ ("^" block ":[ \t]*(null|~|\\{\\})[ \t]*(#.*)?$")
        }
        BEGIN { inblock = 0; seen = 0; done = 0 }
        /^[^ \t#]/ {
            flush()
            inblock = ($0 ~ ("^" block ":[ \t]*$")) || unset_header($0)
            if (inblock) {
                seen = 1
                print ((unset_header($0)) ? block ":" : $0)
                next
            }
            print; next
        }
        {
            if (inblock) {
                if ($0 ~ ("^[ \t]+" key ":[ \t]*")) { print "  " key ": " val; done = 1; next }
            }
            print
        }
        END {
            flush()
            if (!seen) {
                print ""
                print block ":"
                print "  " key ": " val
            }
        }
    ' "$1" > "$_tmp" && mv "$_tmp" "$1"
}

# 我们的全部状态就这一份：代理类型。配置在 <插件目录>/config（meow 自己的那份）。
write_state() {
    {
        echo "# meow 插件的状态：代理类型（off / tun / tproxy）和本机 tproxy 用哪套防火墙。"
        echo "# meow 的配置在 <插件目录>/config（订阅、代理组、规则、端口都在那里）。"
        echo "proxy-mode: ${1:-off}"
    } > "$STATE"
}

set_mode_cache() {
    if [ ! -f "$STATE" ]; then
        write_state "$1"
        return 0
    fi
    set_key "$STATE" proxy-mode "$1"
}

# 老布局里我们的键混在 meow 的配置里：搬进 state，再从配置里删掉。
migrate_state() {
    for _key in proxy-mode lan-interface dns-port; do
        _value=$(sed -n "s/^${_key}:[[:space:]]*//p" "$1" 2>/dev/null | head -n 1 |
            sed -e 's/[[:space:]]*#.*$//' -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')
        [ -n "$_value" ] || continue
        if [ "$_key" = proxy-mode ]; then
            case "$_value" in
                off|pc|router) set_mode_cache "$_value" ;;
                *) echo "meow: 迁移时忽略未知的 proxy-mode '$_value'" >&2 ;;
            esac
        else
            if [ ! -f "$STATE" ]; then write_state "$(mode_of 2>/dev/null || printf off)"; fi
            set_key "$STATE" "$_key" "$_value"
        fi
    done
    return 0
}

# 顶层键写两遍，YAML 一个字符都不认：meow 报 duplicate entry with key "tun" 就再也起不来。
# meow 会把没设过的段序列化成 "<键>: null"（添加订阅时它就把 config 重写一遍），老版本又在
# 末尾补过一份真块，同一个键就出现两次。这里只丢 null / ~ / {} 这种纯占位的那一份，真块（以及
# 块里的内容）原样留着；两份都是有内容的块属于没见过的写法，不猜，留给 meow 自己报错。
heal_null_duplicates() {
    _tmp="$1.tmp.$$"
    awk '
        function key_of(s) {
            if (s ~ /^[^ \t#]/ && s ~ /^[A-Za-z0-9_.-]+:/) {
                sub(/:.*/, "", s)
                return s
            }
            return ""
        }
        NR == FNR {
            k = key_of($0)
            if (k != "") count[k]++
            next
        }
        {
            k = key_of($0)
            if (k != "" && count[k] > 1 &&
                $0 ~ /^[A-Za-z0-9_.-]+:[ \t]*(null|~|\{\})[ \t]*(#.*)?$/) next
            print
        }
    ' "$1" "$1" > "$_tmp" || { rm -f "$_tmp"; return 1; }
    if cmp -s "$1" "$_tmp"; then
        rm -f "$_tmp"
        return 0
    fi
    mv "$_tmp" "$1" || { rm -f "$_tmp"; return 1; }
    echo "meow: 配置里重复的 null 占位已清掉，同一个键只留真块" >&2
}

# rule-providers 里 file 型 provider 的 path 是绝对路径时（手搭的那套常写 /etc/sr/meow/…），
# meow 会拒："path ... escapes the provider directory"——它的 provider 路径必须在 -d 里面。
# 把这种文件搬进数据目录，path 行改写成文件名（原文件不动）；找不到文件就只改路径，反正
# 原来也加载不了。
fix_provider_paths() {
    _abs=$(awk '
        /^rule-providers:[ \t]*$/ { inrp = 1; next }
        /^[^ \t#]/ { inrp = 0 }
        # 模板里这条 path 是单引号包着的（'@DATA@/cn_domains.yaml'），引号得先跳过再判绝对
        # 路径——否则它永远匹配不上，日志里却在说「已经换成数据目录里的那份」。
        inrp && /^[ \t]+path:[ \t]*["\047]?\// {
            v = $0
            sub(/^[ \t]+path:[ \t]*/, "", v)
            sub(/[ \t]*#.*$/, "", v)
            gsub(/^["\047]|["\047]$/, "", v)
            if (v ~ /^\//) print v
        }
    ' "$CONFIG" 2>/dev/null)
    [ -n "$_abs" ] || return 0
    printf '%s\n' "$_abs" | while IFS= read -r _p; do
        [ -n "$_p" ] || continue
        _b=${_p##*/}
        if [ -f "$_p" ] && [ ! -f "$DATA/$_b" ]; then
            cp "$_p" "$DATA/$_b.tmp.$$" 2>/dev/null && mv "$DATA/$_b.tmp.$$" "$DATA/$_b" 2>/dev/null
        fi
        echo "meow: rule-provider 的 $_p 换成数据目录里的 $_b（meow 只认 -d 里面的路径）" >&2
    done
    _tmp="$CONFIG.tmp.$$"
    awk '
        /^rule-providers:[ \t]*$/ { inrp = 1; print; next }
        /^[^ \t#]/ { inrp = 0; print; next }
        inrp && /^[ \t]+path:[ \t]*["\047]?\// {
            head = $0
            sub(/path:[ \t]*["\047]?\/.*$/, "path: ", head)
            v = $0
            sub(/^[ \t]+path:[ \t]*/, "", v)
            sub(/[ \t]*#.*$/, "", v)
            gsub(/^["\047]|["\047]$/, "", v)
            n = split(v, parts, "/")
            print head parts[n]
            next
        }
        { print }
    ' "$CONFIG" > "$_tmp" && mv "$_tmp" "$CONFIG"
    return 0
}

# meow 不认识我们的键（proxy-mode 现在住在 state，另外两个是 router 的可选项）。
strip_our_keys() {
    del_key "$1" proxy-mode
    del_key "$1" lan-interface
    del_key "$1" dns-port
}

# 包里那份 cn_domains.yaml 是 mihomo 的古典写法（DOMAIN-SUFFIX,… / DOMAIN,… /
# DOMAIN-WILDCARD,…），而 1.3.5 之前的模板把它声明成 behavior: domain。domain 型把每条原样
# 当域名塞进 trie，"DOMAIN-SUFFIX,00cdn.com" 于是成了一条永远匹配不到的字面域名——不报错、
# 不给警告，规则集等于空的。旧配置里的 domain 就地改成 classical；别的 provider 一个字不动。
fix_cn_domains_behavior() {
    grep -qE '^rule-providers:' "$1" 2>/dev/null || return 0
    grep -qE '^[[:space:]]+behavior:[[:space:]]*domain[[:space:]]*$' "$1" || return 0
    # 只在数据目录里那份表确实是古典写法时才动。用户自己换成一张纯域名表的话，
    # behavior: domain 反而是对的。
    grep -q 'DOMAIN-' "$DATA/cn_domains.yaml" 2>/dev/null || return 0
    _tmp="$1.tmp.$$"
    awk '
        # 顶层键：rule-providers 开始，别的顶层键结束。
        /^[^ \t#]/ {
            inproviders = ($0 ~ /^rule-providers:[ \t]*$/)
            ours = -1
            print; next
        }
        {
            if (inproviders) {
                line = $0
                sub(/^[ \t]+/, "", line)
                ind = length($0) - length(line)
                if (ind == 0) { print; next }
                # provider 名那一行：记住缩进，它就是我们的那一段的起点。
                if (line ~ /^cn_domains:[ \t]*$/) { ours = ind; print; next }
                # 回到同级或更浅的缩进，说明 cn_domains 这一段结束了。
                if (ours >= 0 && ind <= ours) { ours = -1 }
                if (ours >= 0 && line ~ /^behavior:[ \t]*domain[ \t]*$/) {
                    sub(/domain[ \t]*$/, "classical")
                }
            }
            print
        }
    ' "$1" > "$_tmp" || { rm -f "$_tmp"; return 1; }
    if cmp -s "$1" "$_tmp"; then
        rm -f "$_tmp"
        return 0
    fi
    mv "$_tmp" "$1" || { rm -f "$_tmp"; return 1; }
    echo "meow: rule-providers.cn_domains 的 behavior 改成 classical（那份表是古典写法）" >&2
    return 0
}

# 1.3.11 / 1.3.12 的出厂模板在 dns 里带了一套 fallback（dns.google、1.1.1.1 的 DoH 加
# 8.8.8.8 的 DoT），国内一条都连不上；而同一段里的 fallback-filter 会把默认解析器给的境外
# 答案判成「该走 fallback」，于是每个新域名都等满 5 秒、最后返回空答案（实测 5009 ms、
# 无答案；删掉这段是 54 ms、有答案）。1.3.10 及更早的模板没有这一段，所以同一个 provider
# 在老设备上并不慢。把老设备升级上来时那条配置还在原地，这里替它删掉——只在「模板里那三条
# 服务器一条不少」时才动手，用户自己换过的 fallback 一个字不改。
fix_dns_fallback() {
    grep -q 'https://dns\.google/dns-query' "$1" 2>/dev/null || return 0
    grep -q 'https://1\.1\.1\.1/dns-query' "$1" 2>/dev/null || return 0
    grep -q 'tls://8\.8\.8\.8:853' "$1" 2>/dev/null || return 0
    _tmp="$1.tmp.$$"
    awk '
        # 只看 dns 段：顶层键 dns: 是起点，别的顶层键是终点。
        /^[^ \t#]/ {
            indns = ($0 ~ /^dns:[ \t]*$/)
            cut = -1
            print
            next
        }
        !indns { print; next }
        {
            line = $0
            sub(/^[ \t]+/, "", line)
            ind = length($0) - length(line)
            # fallback / fallback-filter 的块头：连它自己的内容一起丢掉。
            if (line ~ /^fallback(-filter)?:[ \t]*(#.*)?$/) { cut = ind; next }
            if (cut >= 0 && ind > cut) next
            cut = -1
            print
        }
    ' "$1" > "$_tmp" || { rm -f "$_tmp"; return 1; }
    if cmp -s "$1" "$_tmp"; then
        rm -f "$_tmp"
        return 0
    fi
    mv "$_tmp" "$1" || { rm -f "$_tmp"; return 1; }
    echo "meow: 删掉了模板里那套连不上的 DNS fallback（dns.google / 1.1.1.1 的 DoH 国内不通，境外域名会卡满 5 秒还返回空答案）；要按域名分流就自己加一组能用的 DoH" >&2
    return 0
}

# meow 面板上"添加订阅"会用订阅里那份 rules 整体替换本地的：订阅里没带 rules 时，本地的
# 规则就只剩 "rules: []"（实测 3855 条规则一声不响全没），代理按最后那条兜底走。这里只提示、
# 不动文件——meow 每次保存前会把旧配置改名成 config.yaml.bak，想找回来从那儿抄。
# meow 面板上"添加订阅"会用订阅里那份 rules 整体替换运行时的规则：订阅没带 rules 时运行时
# 就只剩 "rules: []"（实测 3855 条规则一声不响全没），代理按最后那条兜底走。订阅的那几块
# 现在只活在 data/config.yaml 里，我们自己的 config 不受影响；但运行时确实没规则了，还是
# 提示一句。meow 每次保存前会把旧配置改名成 config.yaml.bak，想找回来从那儿抄。
warn_rules_wiped() {
    [ -f "$RUNTIME.bak" ] || return 0
    grep -q '^subscriptions:' "$RUNTIME" 2>/dev/null || return 0
    _items=$(awk '
        /^rules:[ \t]*(\[\])?[ \t]*(#.*)?$/ { inblock = 1; next }
        /^[^ \t#]/ { inblock = 0 }
        inblock && /^[ \t]*-[ \t]/ { n++ }
        END { print n + 0 }
    ' "$RUNTIME" 2>/dev/null)
    [ "${_items:-0}" = 0 ] || return 0
    grep -qE '^[ \t]*-[ \t]' "$RUNTIME.bak" 2>/dev/null || return 0
    echo "meow: 运行时配置的 rules 是空的（订阅里没带规则，把上一份顶掉了），上一份在 $RUNTIME.bak" >&2
    return 0
}

# 保证我们自己的 config 就位且干净。meow 实际启动用的那份（$RUNTIME）由 render_runtime
# 从这里渲染，所以这里只管这一份：1.2/1.3 把它放在 meow.yaml 的搬回 config；更老的布局
# 把我们的键和订阅写在一起的，把我们的键挪走。
prepare_config() {
    if [ -f "$LEGACY_CONFIG" ]; then
        [ -f "$CONFIG" ] && migrate_state "$CONFIG"
        mv "$LEGACY_CONFIG" "$CONFIG" || return 1
        echo "meow: 已把 meow.yaml 搬回 config（代理类型记在 $STATE）" >&2
    fi
    if [ ! -f "$CONFIG" ]; then
        [ -f "$TEMPLATE" ] || { echo 'meow: payload/config.yaml missing' >&2; return 1; }
        # 模板里的 @DATA@ 原样留着：换成真路径是渲染那一步的事，我们这份保持可搬。
        cp "$TEMPLATE" "$CONFIG" || return 1
    fi
    # 这份里留着 @DATA@ / %DATA% 是正常状态（模板就是这么写的），渲染到 data/config.yaml
    # 时才换成真路径。老版本生成的那份里可能已经是绝对路径，也一样用：没有占位符就原样照抄。
    # 更老的布局把我们的键和订阅写在一起：先搬进 state，再从配置里摘掉。
    migrate_state "$CONFIG"
    strip_our_keys "$CONFIG"
    heal_null_duplicates "$CONFIG"
    fix_cn_domains_behavior "$CONFIG"
    fix_dns_fallback "$CONFIG"
    fix_provider_paths
    warn_rules_wiped
    if [ ! -f "$STATE" ]; then
        write_state "$(mode_of 2>/dev/null || printf off)"
    fi
    return 0
}

# 要一个 tproxy 入口：有就沿用（端口以它为准），没有就往 listeners 块尾补一条。
#   - 块里的条目顶格写（"listeners:" 下面直接 "- name: …"）还是缩进写都行，按它现有的缩进
#     补——混着写 YAML 会报错；
#   - "listeners: null / ~ / []" 是 meow 对「这个段没设过」的序列化，先换成真块头再补；
#   - 连 listeners 都没有才整块追加。
# router 用默认的 tproxy / 0.0.0.0；pc 走 iptables 时传 tproxy-pc / 127.0.0.1。
ensure_tproxy_listener() {
    _port=$1
    _name=${2:-tproxy}
    _listen=${3:-0.0.0.0}
    [ -n "$(tproxy_entry)" ] && return 0
    _tmp="$CONFIG.tmp.$$"
    awk -v port="$_port" -v name="$_name" -v listen="$_listen" '
        function item(   pre_) {
            print pre_ "- name: " name
            print pre_ "  type: tproxy"
            print pre_ "  port: " port
            print pre_ "  listen: " listen
            print pre_ "  firewall: false"
            # 监听器自己的缺省上限是 256，几个家庭设备就能打满；网关形态给到 4096。
            print pre_ "  max-connections: 4096"
            done = 1
        }
        function indent_of(s) { match(s, /^[ \t]*/); return substr(s, 1, RLENGTH) }
        BEGIN { inblock = 0; seen = 0; done = 0; pre = "  " }
        {
            # 块结束：顶格的、又不是列表条目的行。补在块尾，再打印这一行。
            if (inblock && $0 !~ /^[ \t]*-/ && $0 ~ /^[^ \t]/) {
                if (!done) item(pre)
                inblock = 0
            }
            if (!inblock) {
                if ($0 ~ /^listeners:[ \t]*$/) { inblock = 1; seen = 1; print; next }
                if ($0 ~ /^listeners:[ \t]*(null|~|\[\])[ \t]*(#.*)?$/) {
                    print "listeners:"; inblock = 1; seen = 1; next
                }
            }
            if (inblock && $0 ~ /^[ \t]*-/) pre = indent_of($0)
            print
        }
        END {
            if (inblock && !done) item(pre)
            if (!seen) {
                print ""
                print "listeners:"
                print "  - name: " name
                print "    type: tproxy"
                print "    port: " port
                print "    listen: " listen
                print "    firewall: false"
                print "    max-connections: 4096"
            }
        }
    ' "$CONFIG" > "$_tmp" && mv "$_tmp" "$CONFIG"
    return 0
}

# 按形态把受管键写进 meow 的配置。这是“启动即用”的实现：你只需要在页面上选代理类型，
# tun / fake-ip / tproxy-port / routing-mark 都由这里补齐。
# 端口以 meow 的配置为准（用户改成别的就跟着走），没有才用默认值。
yaml_number() {
    _value=$(sed -n "s/^$1:[[:space:]]*\([0-9][0-9]*\).*/\1/p" "$CONFIG" 2>/dev/null | head -n 1)
    printf '%s' "${_value:-$2}"
}

# 透明代理端口：顶层 tproxy-port，或者 listeners 里那条 tproxy 的端口。
tproxy_port() {
    _value=$(sed -n 's/^tproxy-port:[[:space:]]*\([0-9][0-9]*\).*/\1/p' "$CONFIG" 2>/dev/null | head -n 1)
    [ -n "$_value" ] || _value=$(tproxy_entry | awk '{print $1}')
    # 入口被摘掉之后（off / pc 形态会摘）就用上次记下的那个端口：切回网关形态时入口要
    # 还回到原来的端口，别让用户写过的 7895 悄悄变成默认的 7893。
    [ -n "$_value" ] || _value=$(our tproxy-port)
    printf '%s' "${_value:-7893}"
}

# router 形态把入口放在 listeners: 里；切回 pc / off 时那条 tproxy 必须摘掉：顶层
# tproxy-port 和它抢同一个端口，meow 报 "port 7893 already used by listener 'tproxy'"，
# 插件直接起不来（页面上选过 tproxy 再选 tun 就撞这个）。
# 认三种写法：我们补的 "- name: tproxy"、手写的 "- name: tproxy-tcp"、任何自己写着
# "type: tproxy" 的条目（meow 重写配置之后条目是顶格的，名字照抄用户的）。别人的
# listener 一个字不动；条目顶格/缩进都认。
remove_tproxy_listener() {
    grep -qE '^listeners:' "$CONFIG" 2>/dev/null || return 0
    # 摘掉之前先记住端口：网关形态切回来时还要用原来的口（`tproxy_port` 会读 state 里的
    # 这个值），别让配置里写过的 7895 在 off → 网关这一趟里变成默认的 7893。
    _port=$(tproxy_entry | awk '{print $1}')
    if is_port "$_port" && [ -f "$STATE" ]; then
        set_key "$STATE" tproxy-port "$_port"
    fi
    _tmp="$CONFIG.tmp.$$"
    awk '
        function is_item(s) { return s ~ /^[ \t]*-[ \t]/ || s ~ /^[ \t]*-$/ }
        function clean(s) { sub(/[ \t]*#.*$/, "", s); gsub(/^[ \t]+|[ \t]+$/, "", s); return s }
        function field(line, key,   s) {
            s = line
            sub(/^[ \t]*/, "", s)
            sub(/^-[ \t]*/, "", s)
            if (index(s, key ":") != 1) return ""
            s = substr(s, length(key) + 2)
            return clean(s)
        }
        # 条目先攒着：要看它下面的 type 才知道是不是 tproxy 入口。
        function ours() {
            if (name ~ /^tproxy(-[A-Za-z0-9_.-]+)?$/) return 1
            if (type == "tproxy") return 1
            return (raw ~ /^[ \t]*-[ \t]*tproxy[ \t]*$/)
        }
        function flush(   i) {
            if (n == 0) return
            if (!ours()) for (i = 1; i <= n; i++) print buf[i]
            n = 0
        }
        BEGIN { inblock = 0; n = 0; name = ""; type = ""; raw = "" }
        {
            if (is_item($0)) {
                if (!inblock) { print; next }
                flush()
                n = 1; buf[n] = $0; raw = $0
                name = field($0, "name"); type = field($0, "type")
                next
            }
            if ($0 ~ /^[^ \t#]/) {
                flush()
                inblock = ($0 ~ /^listeners:[ \t]*$/)
                print; next
            }
            if (n > 0) {
                n++; buf[n] = $0
                if (name == "") name = field($0, "name")
                if (type == "") type = field($0, "type")
                next
            }
            print
        }
        END { flush() }
    ' "$CONFIG" > "$_tmp" && mv "$_tmp" "$CONFIG"
    return 0
}

# 5353/udp 是 mDNS（avahi）的常用端口。老版本把 dns.listen 硬改成 127.0.0.1:5353，
# 桌面上一开 meow 就 EADDRINUSE；发现这个端口已被别人占用时迁到模板端口 1053。
# 用户自己选的其它端口不动；meow 自己还活着（重启中）时不算占用。
dns_port_free() {
    _dns=$(dns_listen)
    _port=${_dns#* }
    [ -n "$_port" ] && [ "$_port" != "$_dns" ] || return 0
    if [ -f "$PIDFILE" ]; then
        _pid=$(cat "$PIDFILE" 2>/dev/null) || _pid=
        if [ -n "${_pid:-}" ] && kill -0 "$_pid" 2>/dev/null; then
            return 0
        fi
    fi
    command -v ss >/dev/null 2>&1 || return 0
    ss -lun 2>/dev/null | grep -q ":$_port " && return 1
    return 0
}

# router 形态还会把 dns.listen 改成 0.0.0.0:<dns-port>（劫持 LAN 的 DNS）。切回 pc / off 时
# 只把地址收回 127.0.0.1，端口原样保留：本机的解析器不该开给整个 LAN，但用户配置的端口
# 也不该被写死成 5353（那是 mDNS/avahi 的常用端口，桌面上一开就撞）。
clear_router_leftovers() {
    remove_tproxy_listener
    _dns=$(dns_listen)
    _addr=${_dns%% *}
    _port=${_dns#* }
    case "$_addr" in
        0.0.0.0|::)
            if [ -n "$_port" ] && [ "$_port" != "$_dns" ]; then
                set_block_key "$CONFIG" dns listen "127.0.0.1:$_port"
            fi
            ;;
    esac
    if ! dns_port_free; then
        _dns=$(dns_listen)
        _port=${_dns#* }
        if [ "$_port" = 5353 ]; then
            set_block_key "$CONFIG" dns listen 127.0.0.1:1053
            echo "meow: 5353/udp 已被占用（常见是 avahi/mDNS），dns.listen 迁到 127.0.0.1:1053" >&2
        else
            echo "meow: dns.listen 的端口 $_port 已被占用；换一个 dns.listen 端口再试" >&2
            return 1
        fi
    fi
    return 0
}

apply_settings() {
    _mode=$1
    _port=$(yaml_number mixed-port 7890)
    is_port "$_port" || { echo "meow: mixed-port 不是端口：'$_port'" >&2; return 1; }
    # 网关形态不需要 LAN 侧的 mixed-port：用户写成 null 就让它 null，别硬塞一个 7890 开给
    # 整个 LAN。off / pc 才需要这个口。
    [ "$_mode" = router ] || set_key "$CONFIG" mixed-port "$_port"
    # 订阅里带进来的 tun 块要关掉：三种形态的透明代理都不靠订阅自带的 tun。
    # "tun: null" 与缺段时 set_block_key 会补出 `tun:` 块；留着 enable: true 会让
    # 非 root 的桌面启动去开真 TUN 然后半死不活，所以无条件写成 false。
    set_block_key "$CONFIG" tun enable false

    case "$_mode" in
    off)
        # 不接管：只留 mixed-port。tproxy-port 一去掉，meow 就不装 nft 规则。
        clean_pc_firewall
        clear_router_leftovers
        del_key "$CONFIG" tproxy-port
        del_key "$CONFIG" routing-mark
        del_key "$STATE" pc-firewall
        ;;
    pc)
        _tproxy=$(tproxy_port)
        is_port "$_tproxy" || { echo "meow: tproxy-port 不是端口：'$_tproxy'" >&2; return 1; }
        _mark=$(yaml_number routing-mark 9527)
        case "$_mark" in
            *[!0-9]*) echo "meow: routing-mark 只能是数字：'$_mark'" >&2; return 1 ;;
        esac
        # Linux 优先用 meow 自带的 nft 托管；没有 nft 就换成 iptables nat OUTPUT，
        # 这时入口必须写在 listeners 里并声明 firewall: false，顶层 tproxy-port
        # 会再生成一个托管入口、和它抢端口。
        _engine=managed
        if is_linux; then
            _engine=$(pc_engine)
            if [ "$_engine" = none ]; then
                echo "meow: 本机 tun 需要 nft 或 iptables（nat OUTPUT）；两者都不可用" >&2
                return 1
            fi
        fi
        clean_pc_firewall
        clear_router_leftovers
        if [ "$_engine" = iptables ]; then
            del_key "$CONFIG" tproxy-port
            ensure_tproxy_listener "$_tproxy" tproxy-pc 127.0.0.1
        else
            set_key "$CONFIG" tproxy-port "$_tproxy"
        fi
        set_key "$CONFIG" routing-mark "$_mark"
        set_key "$STATE" pc-firewall "$_engine"
        ;;
    router)
        # 入口是 listeners 里的 tproxy 项：顶层 tproxy-port 会让 meow 再开一个入口、和它
        # 抢同一个端口，所以置空（不删行）；routing-mark 必须留着——meow 的出向靠它打
        # SO_MARK，meow-fw.sh 的 "-m mark --mark … -j RETURN" 也认这个值。
        clean_pc_firewall
        del_key "$STATE" pc-firewall
        set_key "$CONFIG" tproxy-port null
        # meow 面板上"添加订阅"时，它把整份配置按内存里的 raw 重写一遍：文件里原本没有的
        # 键会被写成 "routing-mark: null"（注释、顺序也一起没了）。meow 没有 mark 就不给
        # 自己的出向打 SO_MARK，而 meow-fw.sh 装的那条放行规则认的是这个值，于是两边对不上。
        # 所以这里把它当受管键写一遍：配置里已有的数字 → state → 9527。
        _mark=$(yaml_number routing-mark "$(our_or routing-mark 9527)")
        case "$_mark" in
            ''|*[!0-9]*) echo "meow: routing-mark 只能是数字：'$_mark'" >&2; return 1 ;;
        esac
        set_key "$CONFIG" routing-mark "$_mark"
        [ "$(dns_enable)" = true ] || set_block_key "$CONFIG" dns enable true
        _dns=$(our_or dns-port 1053)
        is_port "$_dns" || { echo "meow: dns-port 不是端口：'$_dns'" >&2; return 1; }
        # 已经是 0.0.0.0:<dns-port> 就别重写（引号、行尾注释都留着）
        [ "$(dns_listen)" = "0.0.0.0 $_dns" ] ||
            set_block_key "$CONFIG" dns listen "0.0.0.0:$_dns"
        _tproxy=$(tproxy_port)
        is_port "$_tproxy" || { echo "meow: tproxy-port 不是端口：'$_tproxy'" >&2; return 1; }
        ensure_tproxy_listener "$_tproxy"
        ;;
    *)
        echo "meow: 未知形态 '$_mode'" >&2
        return 1
        ;;
    esac
    return 0
}

# ---- router 形态 ----

# listeners: 里第一个 type: tproxy 的条目 → "端口 firewall listen"。
# 只认块写法（- name: … 换行 port: …），一行流式 map 不认；条目和字段顶格、缩进都认
# ——手写的网关配置常见 "listeners:" 下面直接顶格写 "- name: tproxy-tcp"。
tproxy_entry() {
    awk '
    function clean(s) { sub(/[ \t]*#.*$/, "", s); gsub(/^[ \t]+|[ \t]+$/, "", s); gsub(/"/, "", s); return s }
    function value(line, key,   s) {
        s = line
        sub(/^[ \t]*/, "", s)
        sub(/^-[ \t]*/, "", s)
        if (index(s, key ":") != 1) return ""
        sub("^" key ":[ \t]*", "", s)
        return clean(s)
    }
    function is_item(s) { return s ~ /^[ \t]*-[ \t]/ || s ~ /^[ \t]*-$/ }
    BEGIN { inblock = 0; done = 0; type = ""; port = ""; fw = ""; listen = "" }
    # 顶格行：新的顶层键结束 listeners 块；顶格写的 "- name: …" 仍是块里的条目。
    /^[^ \t#]/ {
        if (!is_item($0)) { inblock = ($0 ~ /^listeners:[ \t]*$/); next }
        if (!inblock) next
    }
    !inblock { next }
    is_item($0) {
        if (type == "tproxy") { print port, fw, listen; done = 1; exit }
        type = ""; port = ""; fw = ""; listen = ""
    }
    { v = value($0, "type");     if (v != "") type = v }
    { v = value($0, "port");     if (v != "") port = v }
    { v = value($0, "firewall"); if (v != "") fw = v }
    { v = value($0, "listen");   if (v != "") listen = v }
    END { if (!done && type == "tproxy") print port, fw, listen }
    ' "$CONFIG"
}

# dns.listen → "地址 端口"；没有或解析不出就什么都不输出。
dns_listen() {
    awk '
    function clean(s) { sub(/[ \t]*#.*$/, "", s); gsub(/^[ \t]+|[ \t]+$/, "", s); gsub(/"/, "", s); return s }
    BEGIN { inblock = 0 }
    /^[^ \t#]/ { inblock = ($0 ~ /^dns:[ \t]*$/); next }
    !inblock { next }
    /^[ \t]+listen:[ \t]*/ {
        v = $0
        sub(/^[ \t]+listen:[ \t]*/, "", v)
        v = clean(v)
        if (v == "") next
        i = match(v, /:[^:]*$/)
        if (i == 0) next
        addr = substr(v, 1, i - 1)
        port = substr(v, i + 1)
        gsub(/^\[|\]$/, "", addr)
        print addr, port
        exit
    }' "$CONFIG"
}

# dns.enable → true/false；没有就什么都不输出（meow 默认不开 DNS）。
dns_enable() {
    awk '
    BEGIN { inblock = 0 }
    /^[^ \t#]/ { inblock = ($0 ~ /^dns:[ \t]*$/); next }
    !inblock { next }
    /^[ \t]+enable:[ \t]*/ {
        v = $0
        sub(/^[ \t]+enable:[ \t]*/, "", v)
        sub(/[ \t]*#.*$/, "", v)
        gsub(/^[ \t]+|[ \t]+$/, "", v)
        gsub(/"/, "", v)
        print v
        exit
    }' "$CONFIG"
}

load_router_params() {
    LAN_IF=$(our_or lan-interface br0)
    set -- $(tproxy_entry)
    TPROXY_PORT=${1:-}
    TPROXY_FIREWALL=${2:-}
    TPROXY_LISTEN=${3:-}
    set -- $(dns_listen)
    DNS_ADDR=${1:-}
    DNS_PORT=${2:-}
    DNS_ENABLE=$(dns_enable)
    MARK=$(yaml_number routing-mark "$(our_or routing-mark 9527)")
    case "$MARK" in null) MARK='' ;; esac
}

router_hint() {
    echo "meow: proxy-mode: router 需要一份网关配置，当前配置不满足：" >&2
    echo "  $*" >&2
    echo "  参考 README「网关形态（router）」里的配置片段。" >&2
}

validate_router() {
    if ! is_port "${TPROXY_PORT:-}"; then
        router_hint "config 的 listeners: 里没有 type: tproxy 的入口（内置入口时要写 port）"
        return 1
    fi
    if [ "$TPROXY_FIREWALL" != false ]; then
        router_hint "tproxy 入口必须写 firewall: false —— 路由器内核没有 nf_tables，meow 内置防火墙起不来"
        return 1
    fi
    case "$TPROXY_LISTEN" in
        *:*) router_hint "tproxy 入口的 listen 是 IPv6（$TPROXY_LISTEN）；网关规则只做 v4 REDIRECT，写 0.0.0.0"; return 1 ;;
        127.*|::1|localhost)
            router_hint "tproxy 入口的 listen 是 '$TPROXY_LISTEN'，LAN 的 REDIRECT 到不了；写 0.0.0.0"
            return 1 ;;
    esac
    case "$DNS_ENABLE" in
        true) ;;
        *) echo "meow: dns.enable 不是 true，跳过 DNS 劫持（LAN 客户端的 DNS 直连）" >&2; DNS_PORT='' ;;
    esac
    if is_port "${DNS_PORT:-}"; then
        case "$DNS_ADDR" in
            127.*|::1|localhost)
                router_hint "dns.listen 绑在 '$DNS_ADDR'，LAN 的 DNS 劫持会打到没人监听的地址；改成 0.0.0.0:$DNS_PORT"
                return 1 ;;
            *:*)
                router_hint "dns.listen 是 IPv6（$DNS_ADDR）；LAN 的 v4 DNS 劫持到不了，改成 0.0.0.0:$DNS_PORT"
                return 1 ;;
        esac
    else
        echo "meow: 没有可用的 dns.listen，跳过 DNS 劫持（只劫持 TCP）" >&2
        DNS_PORT=''
    fi
    # 0 等于“不设”：iptables 的 "--mark 0" 匹配的是所有没打标的包，那条 RETURN 会把整个
    # 劫持全放过去（表上看规则都在，实际一个包都不进 meow）。
    case "$MARK" in
        '') echo "meow: config 里没有 routing-mark，跳过 SO_MARK 放行规则" >&2 ;;
        0) echo "meow: routing-mark 是 0（等于不设 mark），跳过 SO_MARK 放行规则" >&2
           MARK='' ;;
        *[!0-9]*) router_hint "routing-mark 不是数字：'$MARK'"; return 1 ;;
    esac
    case "$(sed -n 's/^ipv6:[[:space:]]*\([a-z]*\).*/\1/p' "$CONFIG" | head -n 1)" in
        true) echo "meow: ipv6: true 而规则只做 v4 REDIRECT，LAN 客户端的 AAAA 会绕过代理；网关形态建议 ipv6: false" >&2 ;;
    esac
    [ -e "/sys/class/net/$LAN_IF" ] || { router_hint "LAN 网口 '$LAN_IF' 不存在（改 config 里的 lan-interface）"; return 1; }
    return 0
}

# 规则参数打包成 meow-fw.sh 的参数（函数内的 positional 参数不影响调用方）。
# up / down / status 都从这一处拼参数，顺序与 --dns / --mark 的取舍只写一次。
fw_call() {
    set -- "$1" --lan "$LAN_IF"
    if [ -n "${TPROXY_PORT:-}" ]; then set -- "$@" --tproxy "$TPROXY_PORT"; fi
    if [ -n "${DNS_PORT:-}" ]; then set -- "$@" --dns "$DNS_PORT"; fi
    if [ -n "${MARK:-}" ]; then set -- "$@" --mark "$MARK"; fi
    sh "$FW" "$@"
}

# 拆规则不看端口：meow-fw.sh 只按 --lan 找自建链，改过端口也能清干净。
fw_clear() {
    [ -f "$FW" ] || return 0
    # 不看 proxy-mode、也不看当前端口：只按 --lan 找自建链，切形态后也能清干净。
    sh "$FW" down --lan "$(our_or lan-interface br0)" >/dev/null 2>&1
    return 0
}

# pidfile 里的 pid 是不是我们的 meow。宿主负责终止：强杀（SIGKILL）或断电之后 pidfile
# 会留下来，而那个 pid 很可能已经被系统复用给别的进程——只看 kill -0 会把它当成自己
# （status 谎报 running、切代理类型时还会杀错人）。
running() {
    _pid=$(cat "$PIDFILE" 2>/dev/null) || return 1
    [ -n "$_pid" ] || return 1
    kill -0 "$_pid" 2>/dev/null || return 1
    # 有 /proc 就按命令行认（NUL 分隔，grep -F 直接当字节串搜）。
    if [ -r "/proc/$_pid/cmdline" ]; then
        grep -qF -- "$HERE/meow" "/proc/$_pid/cmdline" 2>/dev/null
        return
    fi
    # macOS 没有 /proc：退回 ps。ps 也没有就只能信 kill -0，和以前一样。
    _argv=$(ps -o args= -p "$_pid" 2>/dev/null) || return 0
    case "$_argv" in
    *"$HERE/meow"*) return 0 ;;
    esac
    return 1
}

# /proc/net/tcp 里本地端口是十六进制，状态 0A = LISTEN（busybox 不一定有 netstat）。
# 网关形态要求 listener 绑 0.0.0.0，所以只看 v4 表。
port_listening() {
    _hex=$(printf '%04X' "$1" 2>/dev/null) || return 1
    grep -qE "^ *[0-9]+: [0-9A-F]+:$_hex [0-9A-F]+:[0-9A-F]+ 0A" /proc/net/tcp 2>/dev/null
}

report_ports() {
    for key in mixed-port port socks-port; do
        value=$(sed -n "s/^${key}:[[:space:]]*\([0-9][0-9]*\).*/\1/p" "$CONFIG" | head -n 1)
        [ -n "$value" ] && printf ',"%s":%s' "$key" "$value"
    done
    value=$(sed -n 's/^tproxy-port:[[:space:]]*\([0-9][0-9]*\).*/\1/p' "$CONFIG" | head -n 1)
    if [ -z "$value" ]; then
        value=$(tproxy_entry | awk '{print $1}')
    fi
    [ -n "$value" ] && printf ',"tproxy-port":%s' "$value"
    return 0
}

firewall_state() {
    [ -f "$FW" ] || { printf 'unknown'; return 0; }
    if sh "$FW" check --lan "$(our_or lan-interface br0)" >/dev/null 2>&1; then
        printf 'up'
    else
        printf 'down'
    fi
}

# 选中的形态没起来就退回 off：宁可只留一个 mixed-port 的普通代理，也别让插件一直起不来
# （页面打不开就什么也改不了）。只写 state，config 的受管键由下一轮 apply_settings 按 off
# 重写；调用方负责 continue。已经是 off 就返回 1，让调用方按原样退出。
fall_back_to_off() {
    [ "$1" = off ] && return 1
    # 只改 proxy-mode 那一行：router 的 lan-interface / dns-port 留着，用户重新选 tproxy
    # 时不用再填一遍。
    set_mode_cache off || return 1
    echo "meow: $1 形态没起来，代理类型已经降成 off（插件照常起；修好之后在页面上重新选 tun / tproxy）" >&2
    return 0
}

# ---- 能力：代理类型（页面 A 的顶部选择器） ----
# 不带参数是读，带 mode 是写。写只落 state 里的 proxy-mode，并告诉页面要不要重启：
# 受管键由下一次 lifecycle.start 按新形态重写，所以一次调用里不会出现「配置已改、
# 进程还没换」——那中间的活归宿主的重启（停整组 → start → 重新 exec）。

# meow 的面板密钥（subscription 常常自带一个 secret）。它就是 YACD 要的那串；页面把它
# 传给 iframe，面板就不用每次手输。列表写法取第一个元素。
secret_of() {
    _line=$(sed -n 's/^secret:[[:space:]]*//p' "$CONFIG" 2>/dev/null | head -n 1)
    printf '%s' "$_line" |
        sed -e 's/[[:space:]]*#.*$//' -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' \
            -e 's/^\[//' -e 's/\]$//' -e 's/,.*$//' \
            -e 's/^"//' -e 's/"$//' -e "s/^'//" -e "s/'$//"
}

# 读：{"mode":"off|tun|tproxy","proxy-mode":"off|pc|router","running":bool,"secret":...}
report_mode() {
    _mode=$(mode_of 2>/dev/null) || _mode=off
    _running=false
    running && _running=true
    _ports=''
    [ -f "$CONFIG" ] && _ports=$(report_ports)
    if is_linux; then
        _allowed='"off","tun","tproxy"'
    else
        _allowed='"off","tun"'
    fi
    _secret=''
    [ -f "$CONFIG" ] && _secret=$(secret_of | svcd_json_escape)
    printf '{"mode":"%s","proxy-mode":"%s","running":%s,"allowed":[%s],"secret":"%s"%s}\n' \
        "$(label_of "$_mode")" "$_mode" "$_running" "$_allowed" "$_secret" "$_ports"
}

# 写：把页面上的 off/tun/tproxy 落成 proxy-mode，并回「要不要重启」。
do_set_mode() {
    _want=$1
    _target=$(mode_of_label "$_want") || {
        echo "meow: 代理类型只能是 off / tun / tproxy（收到 '$_want'）" >&2
        return 1
    }
    if [ "$_target" = router ] && ! is_linux; then
        echo "meow: tproxy（网关形态）只能在 Linux 上开" >&2
        return 1
    fi
    _now=$(mode_of 2>/dev/null) || _now=''
    if [ "$_now" = "$_target" ] && running; then
        printf '{"mode":"%s","restart":false}\n' "$_want"
        return 0
    fi
    # 只落我们自己的 state；meow 的配置由下一次 lifecycle.start 按新形态重写受管键。
    set_mode_cache "$_target" || return 1
    # 钩子是短命进程：不起进程、不杀进程，重启交给宿主。页面拿到 restart=true 后调
    # POST /api/v1/services/meow/restart，宿主会停整组 → stop → start → 重新 exec。
    if running; then
        printf '{"mode":"%s","restart":true}\n' "$_want"
    else
        printf '{"mode":"%s","restart":false}\n' "$_want"
    fi
}

handle() {
    case "$1" in
    mode) handle_mode "$2" ;;
    tray_state) handle_tray_state ;;
    import) handle_import "$2" ;;
    *) echo "unknown tool: $1" >&2; return 1 ;;
    esac
}

# 托盘单选态（tray.state）：返回 {"checked":{"mode":"off|tun|tproxy"}}，
# 与页面顶部的代理类型读的是同一个 proxy-mode。
handle_tray_state() {
    _tray_mode=$(mode_of) || _tray_mode=off
    printf '{"checked":{"mode":"%s"}}\n' "$(label_of "$_tray_mode")"
}

# 导入一份旧的 config.yaml：只取 proxies / proxy-groups / rules 三块，合进运行时那份
# （data/config.yaml）。我们自己的 config 不动、面板里的订阅列表也不动。
# 参数是宿主的 arguments JSON（{"yaml": "…"}），整段交给 meow-cfg——解转义是它的事，
# 这里只管备份、校验和失败回滚：导入的是别人机器上的配置，合成完能不能跑要 meow 说了算。
handle_import() {
    _args=${1:-}
    if [ ! -f "$HELPER" ]; then
        printf '{"ok":false,"error":"缺少 %s（打包时没把 meow-cfg 放进 payload/bin？）"}\n' "$HELPER"
        return 0
    fi
    if [ ! -f "$RUNTIME" ]; then
        printf '{"ok":false,"error":"还没有 %s：先 plugin start meow 再导入"}\n' "$RUNTIME"
        return 0
    fi
    _backup="$DATA/config.import.$$"
    if ! cp "$RUNTIME" "$_backup" 2>/dev/null; then
        _backup=''
    fi
    if ! _out=$(printf '%s' "$_args" |
        "$HELPER" import --config "$CONFIG" --runtime "$RUNTIME" --data "$DATA" --json 2>&1); then
        [ -n "$_backup" ] && cp "$_backup" "$RUNTIME" 2>/dev/null
        [ -n "$_backup" ] && rm -f "$_backup"
        printf '{"ok":false,"error":"%s"}\n' "$(printf '%s' "$_out" | svcd_json_escape)"
        return 0
    fi
    if ! _check=$("$HERE/meow" -d "$DATA" -f "$RUNTIME" -t 2>&1 < /dev/null); then
        if [ -n "$_backup" ]; then cp "$_backup" "$RUNTIME" 2>/dev/null; fi
        [ -n "$_backup" ] && rm -f "$_backup"
        # meow 的日志带颜色：把 ANSI 转义抹掉再回给页面，挑两行说清楚就行。
        _why=$(printf '%s\n' "$_check" | grep -iE 'error|invalid|failed' | head -n 2)
        [ -n "$_why" ] || _why=$(printf '%s\n' "$_check" | tail -n 2)
        _why=$(printf '%s' "$_why" | tr -d '\033' | sed -e 's/\[[0-9;]*m//g' | tr '\n' ' ')
        printf '{"ok":false,"error":"导入的配置 meow 不认（%s），已经退回原来那份"}\n' \
            "$(printf '%s' "$_why" | svcd_json_escape)"
        return 0
    fi
    rm -f "$_backup"
    printf '%s\n' "$_out"
}

handle_mode() {
    _want=$(svcd_field "${1:-}" mode)
    if [ -z "$_want" ]; then
        report_mode
        return 0
    fi
    do_set_mode "$_want"
}

# 能力钩子入口（清单里的 capabilities[].hook）：宿主每次 tools/call 起一次本脚本，
# arguments 从 stdin 读（写完就关），我们的 stdout 原样成为这次调用的文本结果。
# $1 是能力名，与通道那侧 handle <name> <arguments> 同形，所以直接交给 handle。
do_hook() {
    if [ ! -f "$SDK" ]; then
        echo "meow: 缺少 $SDK（能力钩子要用它解析 arguments）" >&2
        return 1
    fi
    _args=$(cat)
    [ -n "$_args" ] || _args='{}'
    handle "${1:-}" "$_args"
}

# ---- 生命周期 ----

# 每次 spawn exec 之前跑一次，必须退出。崩溃重试、页面切形态后的 restart 都会再跑，
# 所以这里写的每一样东西都必须是幂等的。
do_prepare() {
    prepare_config || return 1
    # 上次是 iptables 本机形态的话，先把 OUTPUT 里的旧跳转摘掉；否则新进程还没
    # 把监听拉起来之前，本机 TCP 会继续打到一个已经不存在的端口上。崩溃留下的
    # nft 表也在这里扫一遍（meow 自己的 sweep 要等它起来，起不来就没人扫了）。
    clean_pc_firewall
    clean_stale_nft
    MODE=$(mode_of) || return 1
    # 选中的形态起不来就退回 off 再试一轮：插件得起来，页面才打得开。已经是 off 还不行
    # 就是真错误（配置坏了、二进制跑不起来），交给宿主报启动失败。
    while :; do
        if ! apply_settings "$MODE"; then
            fall_back_to_off "$MODE" && {
                MODE=off
                continue
            }
            return 1
        fi
        # 受管键写完之后才渲染：meow 启动用 data/config.yaml，不直接读我们那份。
        render_runtime || return 1
        if [ "$MODE" = router ]; then
            load_router_params
            if ! validate_router; then
                fall_back_to_off "$MODE" && {
                    MODE=off
                    continue
                }
                return 1
            fi
        else
            # pc/off 形态先做一次配置校验，别起一个秒退进程。别把失败一律算成配置问题：
            # 二进制在这台机器上根本跑不起来（glibc 比构建机老、架构不对）也是这里失败，
            # 所以把 meow 自己的话带出来，一眼能分清是哪一种。
            _check=$("$HERE/meow" -d "$DATA" -f "$RUNTIME" -t 2>&1 < /dev/null) || {
                case "$_check" in
                    *GLIBC*|*"not found"*|*"No such file"*|*"cannot execute"*)
                        echo "meow: 这个 meow 二进制在这台机器上跑不起来（不是配置问题）：" >&2
                        echo "meow:   Linux 的 gnu 包要求宿主的 glibc 不比构建机老（本地是 Debian 12 / 2.36，CI 是 Ubuntu 22.04 / 2.35）；" >&2
                        echo "meow:   老一点的发行版（Debian 12 / 很多路由器固件）请用 x86_64-unknown-linux-musl 包。" >&2
                        ;;
                    *)
                        echo "meow: 配置校验没通过（meow -t）：" >&2
                        ;;
                esac
                printf '%s\n' "$_check" | head -n 5 >&2
                # glibc 老、架构不对这种，降成 off 也一样跑不起来：照样退回去再试，
                # 让退回来的那一轮把真正的原因留在日志里。
                fall_back_to_off "$MODE" && {
                    MODE=off
                    continue
                }
                return 1
            }
        fi
        break
    done
    echo "meow prepared mode=$MODE (config=$CONFIG → $RUNTIME)" >&2
    return 0
}

# 被监督进程：exec 掉自己，宿主看着的 pid 就是 meow。pidfile 先写——exec 不换 pid，
# 所以里面记的就是 meow 的 pid（status / running / started 都靠它认人）。
do_run() {
    # 跑的是渲染出来的那一份：我们自己的 config 里可能还留着 @DATA@ 占位符。
    if [ ! -f "$RUNTIME" ]; then
        echo "meow: 缺少 $RUNTIME（lifecycle.start 没跑成功？）" >&2
        return 1
    fi
    echo $$ > "$PIDFILE"
    date +%s > "$STARTED_AT"
    # stdout/stderr 就是宿主的插件日志；meow 自己往 stderr 写，和以前一样。
    # 宿主的进程组终止照旧收得走它——它就是被监督进程本身。
    exec "$HERE/meow" -d "$DATA" -f "$RUNTIME" --ext-ui "$ROOT/yacd"
}

# 就绪之后、Running 之前跑一次。router 形态要等 tproxy 端口起来再挂规则：规则先挂、
# 端口没开，客户端会拿到 connection refused。非零即本次启动失败，宿主会停整组、跑 stop。
do_started() {
    _mode=$(mode_of) || return 1

    if [ "$_mode" = pc ] && is_linux; then
        _engine=$(our pc-firewall)
        case "$_engine" in
            nft|iptables) ;;
            *)
                echo "meow: state 里没有有效的 pc-firewall（'${_engine:-}'），tun 形态起不来" >&2
                return 1
                ;;
        esac
        _port=$(tproxy_port)
        is_port "$_port" || {
            echo "meow: tproxy 端口无效：'$_port'" >&2
            return 1
        }

        n=0
        while [ "$n" -lt 50 ] && ! running; do
            sleep 0.1
            n=$((n + 1))
        done
        if ! running; then
            echo "meow: 起来之后 5 秒还没看到 meow 进程（exec 没成功？）" >&2
            return 1
        fi

        n=0
        while [ "$n" -lt 50 ]; do
            port_listening "$_port" && break
            if ! running; then
                echo "meow: 进程在监听 :$_port 前退出（端口被占或 listener 配置有问题）" >&2
                return 1
            fi
            sleep 0.1
            n=$((n + 1))
        done
        if [ "$n" -ge 50 ]; then
            echo "meow: 5s 内 :$_port 没有监听；tproxy 没起来（看上面的 listener setup failed）" >&2
            return 1
        fi

        if [ "$_engine" = iptables ]; then
            [ -f "$PCFW" ] || {
                echo "meow: 缺少 $PCFW（打包时没把 meow-pc-fw.sh 放进 payload/bin？）" >&2
                return 1
            }
            _mark=$(yaml_number routing-mark 9527)
            # 一个上游都放行不了才拒绝：具体原因 pc_proxy_ips 已经写进日志了。
            if ! _bypass=$(pc_proxy_ips); then
                echo "meow: 本机 tun 没有装 iptables 规则（原因见上）" >&2
                return 1
            fi
            set -- --port "$_port" --mark "$_mark"
            _bypass_n=0
            for _ip in $_bypass; do
                set -- "$@" --bypass "$_ip"
                _bypass_n=$((_bypass_n + 1))
            done
            if ! sh "$PCFW" up "$@"; then
                echo "meow: 装本机 iptables OUTPUT 规则失败（stop 会撤干净）" >&2
                sh "$PCFW" down >/dev/null 2>&1 || true
                return 1
            fi
            echo "meow pc ready: engine=iptables port=$_port mark=$_mark bypass=$_bypass_n ip=${_bypass:-none}" >&2
            return 0
        fi

        # nft 托管：meow 会在 listener ready 后建表；表没出来说明 setup 失败，不能
        # 把「进程还在」当成「流量被接管」。
        n=0
        while [ "$n" -lt 50 ]; do
            if nft_available && nft list tables 2>/dev/null | grep -q 'meow_tproxy'; then
                echo "meow pc ready: engine=nft port=$_port" >&2
                return 0
            fi
            if ! running; then
                break
            fi
            sleep 0.1
            n=$((n + 1))
        done
        echo "meow: nft 表 meow_tproxy_* 没有出现；tun 形态没有接管流量" >&2
        return 1
    fi

    [ "$_mode" = router ] || return 0
    load_router_params
    validate_router || return 1
    # 宿主是 spawn 完就当就绪（ready: exec），脚本可能还没来得及 exec，先等进程立住。
    n=0
    while [ "$n" -lt 50 ] && ! running; do
        sleep 0.1
        n=$((n + 1))
    done
    if ! running; then
        echo "meow: 起来之后 5 秒还没看到 meow 进程（exec 没成功？）" >&2
        return 1
    fi
    # 厂商网络服务可能在别处把 ip_forward 刷回 0（meow-fw.sh up 里也会再设一次）。
    echo 1 > /proc/sys/net/ipv4/ip_forward 2>/dev/null \
        || echo "meow: 无法打开 ip_forward" >&2
    # 端口一般 1–2 秒就起来了：前 3 秒按 0.1 秒问一次，之后按 1 秒一问，仍然封顶 60 秒。
    n=0
    while [ "$n" -lt 600 ]; do
        port_listening "$TPROXY_PORT" && break
        if ! running; then
            echo "meow: 进程在监听前退出（配置或端口有问题）" >&2
            return 1
        fi
        if [ "$n" -lt 30 ]; then
            sleep 0.1
            n=$((n + 1))
        else
            sleep 1
            n=$((n + 10))
        fi
    done
    if [ "$n" -ge 600 ]; then
        echo "meow: 60s 内 :$TPROXY_PORT 没有监听" >&2
        return 1
    fi
    if ! fw_call up; then
        echo "meow: 装 nat 规则失败（stop 会把半套规则撤干净）" >&2
        fw_clear
        return 1
    fi
    echo "meow router ready: lan=$LAN_IF tproxy=:$TPROXY_PORT dns=:${DNS_PORT:-off}" >&2
    return 0
}

# 宿主负责终止（Unix 进程组 SIGTERM → 10 秒 → SIGKILL；Windows 直接强杀整棵树），stop
# 跑到这里时看护进程和 meow 都已经不在了：它只收尾，不杀进程。宿主强杀或断电之后
# pidfile 会留下来，而那个 pid 可能已经被复用给别的进程，所以只删不按它发信号。
do_stop() {
    # 先撤规则：撤完立刻回到直连，不会打到一个没人监听的端口。
    # 不看 proxy-mode：从 pc 切回 router / off 之后也要能把旧规则清掉。
    clean_pc_firewall
    clean_stale_nft
    if [ -f "$FW" ] && [ "$(firewall_state 2>/dev/null)" = up ]; then
        LAN_IF=$(our_or lan-interface br0)
        sh "$FW" down --lan "$LAN_IF" >/dev/null 2>&1
    fi
    if running; then
        echo "meow: pid $(cat "$PIDFILE") 还在跑（宿主应该已经结束了它）" >&2
    fi
    # 秒退 = 根本没起来（TUN 没权限、端口被占、网卡不存在都在这一刻暴露）：退回 off，
    # 别让插件一直撞同一堵墙——页面打不开就什么也改不了。跑了一阵才死的算真退出，原样
    # 交给宿主的退避重试。用户切形态走的是 restart（停止原因是 stop），这里不碰。
    case "${SVCD_STOP_REASON:-}" in
    crash)
        _started_at=$(cat "$STARTED_AT" 2>/dev/null || true)
        if [ -n "$_started_at" ] && [ $(($(date +%s) - _started_at)) -lt 10 ]; then
            _mode=$(mode_of 2>/dev/null) || _mode=off
            fall_back_to_off "$_mode" || true
        fi
        ;;
    start-failed)
        # started 钩子没过（router 等不到端口 / 装规则失败）：这个形态在这台机器上起不来，
        # 退回 off 让插件至少能起。prepare 自己失败时这里多半已经是 off，无副作用。
        _mode=$(mode_of 2>/dev/null) || _mode=off
        fall_back_to_off "$_mode" || true
        ;;
    esac
    rm -f "$PIDFILE" "$STARTED_AT"
    echo "stopped"
}

do_status() {
    mode=$(mode_of 2>/dev/null) || mode=off
    fw=''
    if [ "$mode" = router ]; then
        state=$(firewall_state)
        fw=$(printf ',"firewall":"%s"' "$state")
        if running && [ "$state" != up ]; then
            echo "meow: running but nat rules are down (sh $0 fw up 或重跑 start)" >&2
        elif ! running && [ "$state" = up ]; then
            echo "meow: not running but nat rules are still up (sh $0 fw down)" >&2
        fi
    elif [ "$mode" = pc ] && is_linux && [ "$(our pc-firewall 2>/dev/null)" = iptables ]; then
        state=down
        [ -f "$PCFW" ] && sh "$PCFW" check >/dev/null 2>&1 && state=up
        fw=$(printf ',"firewall":"%s"' "$state")
        if running && [ "$state" != up ]; then
            echo "meow: running but pc iptables rules are down (sh $0 stop && sh $0 prepare)" >&2
        elif ! running && [ "$state" = up ]; then
            echo "meow: not running but pc iptables rules are still up (sh $0 stop)" >&2
        fi
    fi
    ports=''
    if [ -f "$CONFIG" ]; then
        ports=$(report_ports)
    fi
    proxy=$(printf ',"proxy":"%s"' "$(label_of "$mode")")
    if running; then
        printf '{"running":true,"pid":%s,"mode":"%s"%s,"controller":"127.0.0.1:9090"%s%s}\n' \
            "$(cat "$PIDFILE")" "$mode" "$proxy" "$fw" "$ports"
    else
        # 不要在这里删 pidfile：宿主可能在 start 写到一半时先跑 status，
        # 删掉会把刚起来的进程变成“看不见”。
        printf '{"running":false,"mode":"%s"%s,"controller":"127.0.0.1:9090"%s%s}\n' \
            "$mode" "$proxy" "$fw" "$ports"
    fi
}

# 调试用：只按当前配置跑规则脚本，不动 meow 进程。
do_fw() {
    prepare_config || return 1
    _mode=$(mode_of) || return 1
    apply_settings "$_mode" || return 1
    render_runtime || return 1
    load_router_params
    _cmd=${1:-status}
    if [ "$_cmd" = up ]; then
        validate_router || return 1
    fi
    fw_call "$_cmd"
}

# 调试用：打印解析出来的形态与参数，不启动任何东西。
# 会先把受管键写一遍（和 prepare 一样），所以看到的就是 meow 实际要用的配置。
do_mode() {
    prepare_config || return 1
    echo "meow  : $CONFIG"
    echo "runtime: $RUNTIME"
    echo "state : $STATE"
    _mode=$(mode_of) || return 1
    echo "mode  : $_mode"
    echo "pc-fw : $(our pc-firewall 2>/dev/null || true)"
    apply_settings "$_mode" || return 1
    echo "pc-fw : $(our pc-firewall 2>/dev/null || true)"
    render_runtime || return 1
    # 只有网关形态才需要这些参数；pc 形态去读 lan-interface 只会多一条告警。
    [ "$_mode" = router ] || return 0
    load_router_params
    echo "lan   : ${LAN_IF:-}"
    echo "tproxy: ${TPROXY_PORT:-} (firewall=${TPROXY_FIREWALL:-?} listen=${TPROXY_LISTEN:-?})"
    echo "dns   : ${DNS_ADDR:-} ${DNS_PORT:-}"
    echo "mark  : ${MARK:-}"
}

case "${1:-}" in
    run)      do_run ;;
    prepare)  do_prepare ;;
    started)  do_started ;;
    stop)     do_stop ;;
    status)   do_status ;;
    hook)     shift; do_hook "$@" ;;
    mode)     do_mode ;;
    # 调试：只打印本机 iptables 形态要放行的上游代理 IP（不读配置、不动状态）。
    # 起不来时先跑它：空输出 + 非零退出就是「解析不出上游地址」。
    pc-bypass)
        [ -f "$RUNTIME" ] || {
            echo "meow: 还没有 $RUNTIME；先让插件 start 一次再跑 pc-bypass" >&2
            exit 1
        }
        pc_proxy_ips
        ;;
    set-mode) shift; do_set_mode "${1:-}" ;;
    fw)       shift; do_fw "$@" ;;
    *)        echo "usage: $0 run|prepare|started|stop|status|hook <capability>|mode|pc-bypass|set-mode off|tun|tproxy|fw [up|down|status]" >&2; exit 2 ;;
esac
