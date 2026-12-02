#!/bin/sh
# meow 的配置层：
#   <插件目录>/config            我们自己那份（端口/DNS/规则集/监听器），唯一真源，允许占位符
#   <插件目录>/data/config.yaml  meow 实际启动用的那份：config 渲染 + 订阅那几块
#   <插件目录>/state             我们自己的，缓存代理类型（off / pc / router）和 pc 的防火墙引擎
#
# 用一个假布局（伪 meow / 伪规则脚本）跑 meow.sh 的配置相关子命令，检查三件事：
# 受管键按形态写进了 meow 的配置、代理类型落在 state、迁移把老布局收拾干净。
# 渲染那一步（config → data/config.yaml，含订阅合并）是真实现：现编 plugins/meow/cfg。
# 用法：sh tools/meow-config-test.sh [仓库根]
set -eu

REPO=$(CDPATH= cd -- "${1:-$(dirname -- "$0")/..}" && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/meow-config-test.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

fail() {
    echo "FAIL: $*" >&2
    # 退出码别被 EXIT trap 的 rm 掩盖掉：不然 CI 里看见 FAIL 却是绿的。
    trap - EXIT
    rm -rf "$WORK"
    exit 1
}

# 渲染是 Rust 那份（plugins/meow/cfg，零依赖）。这里现编一个，假布局里也用它——
# 合并语义（订阅那几块、占位符、幂等）由它自己的 cargo test 盯着，这里只看脚本有没有接上。
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null 2>&1 || fail '需要 cargo 来编 plugins/meow/cfg'
cargo build --quiet --release --manifest-path "$REPO/plugins/meow/cfg/Cargo.toml" ||
    fail 'meow-cfg 编译失败'
# 同一个 target 目录里可能同时躺着两个平台的产物（仓库挂在共享盘上时），按当前平台挑。
case "$(uname -s)" in
    *_NT-*|MINGW*|MSYS*|CYGWIN*) CFG_BIN=meow-cfg.exe ;;
    *)                           CFG_BIN=meow-cfg ;;
esac
CFG_BIN="$REPO/plugins/meow/cfg/target/release/$CFG_BIN"
[ -f "$CFG_BIN" ] || fail "找不到编出来的 meow-cfg（$CFG_BIN）"

# 引擎探测走 PATH 里的 nft / iptables。测试环境（CI 容器、开发机）不一定两个都装，
# 所以默认塞两个成功的假命令；需要测“只有 iptables”或“两个都没有”时换一个 PATH。
FAKEBIN="$WORK/fakebin"
mkdir -p "$FAKEBIN"
for _cmd in nft iptables; do
    if [ "$_cmd" = iptables ]; then
        # -D 必须失败，否则 meow-pc-fw.sh 的 detach 循环会一直删下去。
        printf '#!/bin/sh\ncase " $* " in *" -D "*) exit 1;; esac\nexit 0\n' > "$FAKEBIN/$_cmd"
    else
        printf '#!/bin/sh\nexit 0\n' > "$FAKEBIN/$_cmd"
    fi
    chmod +x "$FAKEBIN/$_cmd"
done
export PATH="$FAKEBIN:$PATH"

meow_config() {
    cat <<'YAML'
# 订阅配置（示例）
mixed-port: 7891
proxies:
  - name: node-1
    type: direct
tun:
  enable: true
  auto-route: true
dns:
  enable: true
  listen: 127.0.0.1:5353
  nameserver:
    - 223.5.5.5
rules:
  - MATCH,DIRECT
YAML
}

# 假插件目录：<root>/plugin/{config,state} + <root>/plugin/1.3.0/payload/{bin,lib,config.yaml}
fixture() {
    _root=$1
    rm -rf "$_root"
    _plugin="$_root/plugin"
    _bin="$_plugin/1.3.0/payload/bin"
    mkdir -p "$_bin" "$_plugin/1.3.0/payload/yacd" "$_plugin/1.3.0/payload/lib"
    cp "$REPO/plugins/meow/platforms/meow.sh" "$_bin/meow.sh"
    cp "$REPO/plugins/meow/platforms/meow-pc-fw.sh" "$_bin/meow-pc-fw.sh"
    cp "$REPO/plugins/meow/platforms/lib/svcd-plugin.sh" "$_plugin/1.3.0/payload/lib/svcd-plugin.sh"
    cp "$REPO/plugins/meow/package/payload/config.yaml" "$_plugin/1.3.0/payload/config.yaml"
    cp "$REPO/plugins/meow/package/payload/Country.mmdb" "$_plugin/1.3.0/payload/Country.mmdb"
    cp "$REPO/plugins/meow/package/payload/cn_domains.yaml" "$_plugin/1.3.0/payload/cn_domains.yaml"
    cp "$CFG_BIN" "$_bin/"
    meow_config > "$_plugin/config"
    # 伪 meow：-t 时按真 meow 的脾气来——顶层键写两遍就直接报 duplicate entry with key "x"，
    # 整份配置一个字符都不认；其余情况（真正启动）赖着不退，好让看护循环有东西可等。
    cat > "$_bin/meow" <<'FAKE'
#!/bin/sh
cfg=''
dir=''
check=0
while [ $# -gt 0 ]; do
    case "$1" in
        -d) dir=$2; shift 2 ;;
        -f) cfg=$2; shift 2 ;;
        -t) check=1; shift ;;
        *) shift ;;
    esac
done
if [ "$check" = 1 ]; then
    dup=$(sed -n 's/^\([A-Za-z0-9_.-][A-Za-z0-9_.-]*\):.*/\1/p' "$cfg" 2>/dev/null |
        sort | uniq -d | head -n 1)
    [ -z "$dup" ] || { echo "Error: duplicate entry with key \"$dup\""; exit 1; }
    # 模拟「导入进来的节点 meow 不认」：import 那条路要用它验证失败回滚。
    if grep -q 'name: broken-node' "$cfg" 2>/dev/null; then
        echo "Error: proxy 'broken-node' uses an unsupported type"
        exit 1
    fi
    # 模拟「这台机器上 pc 形态起不来」（TUN 没权限、nft 不存在之类）：只看受管键在不在，
    # 降成 off 之后 tproxy-port 会被删掉，校验自然就过了。
    if [ -f "$dir/fail-pc" ] && grep -q '^tproxy-port:' "$cfg" 2>/dev/null; then
        echo "Error: tproxy: operation not permitted"
        exit 1
    fi
    exit 0
fi
# started 的用例要一个真监听：<data>/listen 第一行是端口。其余用例没有这个文件，
# 照旧只是赖着不退。
if [ -f "$dir/listen" ]; then
    port=$(sed -n '1p' "$dir/listen" 2>/dev/null)
    [ -n "$port" ] || port=7893
    exec python3 -c 'import socket, sys, time
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", int(sys.argv[1])))
s.listen(8)
time.sleep(20)' "$port" "$0"
fi
while :; do sleep 1; done
FAKE
    printf '#!/bin/sh\necho "fw-stub: $*"\n' > "$_bin/meow-fw.sh"
    chmod +x "$_bin/meow" "$_bin/meow.sh" "$_bin/meow-fw.sh" "$_bin/meow-pc-fw.sh"
}

run_meow() {
    PATH="$FAKEBIN:$PATH" SVCD_PLUGIN_DIR="$_plugin" \
        sh "$_plugin/1.3.0/payload/bin/meow.sh" "$@" 2>&1
}

# 只有 iptables 的内核：nft 存在但执行失败，iptables 成功。
IPTBIN="$WORK/iptbin"
mkdir -p "$IPTBIN"
printf '#!/bin/sh\nexit 1\n' > "$IPTBIN/nft"
printf '#!/bin/sh\ncase " $* " in *" -D "*) exit 1;; esac\nexit 0\n' > "$IPTBIN/iptables"
chmod +x "$IPTBIN/nft" "$IPTBIN/iptables"
run_meow_ipt() {
    PATH="$IPTBIN:$PATH" SVCD_PLUGIN_DIR="$_plugin" \
        sh "$_plugin/1.3.0/payload/bin/meow.sh" "$@" 2>&1
}

# 两个都没有：pc 必须明确失败并降成 off，不能起一个不接管流量的 tun。
NONEBIN="$WORK/nonebin"
mkdir -p "$NONEBIN"
printf '#!/bin/sh\nexit 1\n' > "$NONEBIN/nft"
printf '#!/bin/sh\nexit 1\n' > "$NONEBIN/iptables"
chmod +x "$NONEBIN/nft" "$NONEBIN/iptables"
run_meow_none() {
    PATH="$NONEBIN:$PATH" SVCD_PLUGIN_DIR="$_plugin" \
        sh "$_plugin/1.3.0/payload/bin/meow.sh" "$@" 2>&1
}

# 解析器后备：假 getent 只认 node.example.com，假 nslookup 永远失败——这样
# 「只靠 getent」「getent 不行时走 meow-cfg」两条路都能在 CI 里离线复现。
RESOLVBIN="$WORK/resolvbin"
mkdir -p "$RESOLVBIN"
cat > "$RESOLVBIN/getent" <<'GETENT'
#!/bin/sh
case "$1 $2" in
    "ahostsv4 node.example.com"|"hosts node.example.com")
        echo "203.0.113.7 STREAM node.example.com" ;;
    *) exit 1 ;;
esac
GETENT
printf '#!/bin/sh\nexit 1\n' > "$RESOLVBIN/nslookup"
chmod +x "$RESOLVBIN/getent" "$RESOLVBIN/nslookup"
run_meow_resolv() {
    PATH="$RESOLVBIN:$PATH" SVCD_PLUGIN_DIR="$_plugin" \
        sh "$_plugin/1.3.0/payload/bin/meow.sh" "$@" 2>&1
}

state_of() {
    sed -n 's/^proxy-mode:[[:space:]]*//p' "$_plugin/state" 2>/dev/null | head -n 1
}

# 把一份 YAML 塞进宿主送进来的那种 arguments JSON（{"yaml":"…"}）里。
json_yaml() {
    awk '{ gsub(/\\/, "\\\\"); gsub(/"/, "\\\""); printf "%s\\n", $0 }' "$1" |
        sed -e '$ s/\\n$//'
}

# ---- 缺省 off：刚装好不接管流量，只留 mixed-port（tun/tproxy 都不该出现） ----
# 默认要是 pc（tun）就会把整机流量导进一个没有可用出口的内核，表现就是断网。
fixture "$WORK/default"
cp "$_plugin/config" "$WORK/config.before"
run_meow mode >/dev/null
grep -qx 'mixed-port: 7891' "$_plugin/config" || fail 'default: 用户写的 mixed-port 被改掉了'
grep -qx 'tproxy-port:.*' "$_plugin/config" && fail 'default: 缺省不该有 tproxy-port'
grep -qx 'routing-mark:.*' "$_plugin/config" && fail 'default: 缺省不该有 routing-mark'
grep -A1 -x 'tun:' "$_plugin/config" | grep -qx '  enable: false' || fail 'default: tun 没关掉'
grep -q 'node-1' "$_plugin/config" || fail 'default: 订阅内容被弄丢了'
grep -qx 'proxy-mode: off' "$_plugin/state" || fail 'default: state 缺省不是 off'
cmp -s "$WORK/config.before" "$_plugin/state" && fail 'default: state 跟配置混在一起了'

# ---- pc（页面上的 tun）：tproxy 端口和 mark 写进去，tun 关掉，代理类型落进 state ----
fixture "$WORK/pc"
cp "$_plugin/config" "$WORK/config.before"
run_meow set-mode tun >/dev/null
run_meow mode >/dev/null
grep -qx 'mixed-port: 7891' "$_plugin/config" || fail 'pc: 用户写的 mixed-port 被改掉了'
grep -qx 'tproxy-port: 7893' "$_plugin/config" || fail 'pc: tproxy-port 没写进去'
grep -qx 'routing-mark: 9527' "$_plugin/config" || fail 'pc: routing-mark 没写进去'
grep -A1 -x 'tun:' "$_plugin/config" | grep -qx '  enable: false' || fail 'pc: tun 没关掉'
grep -q 'node-1' "$_plugin/config" || fail 'pc: 订阅内容被弄丢了'
grep -qx 'proxy-mode: pc' "$_plugin/state" || fail 'pc: state 里没有 proxy-mode'
if [ "$(uname -s)" = Linux ]; then
    grep -qx 'pc-firewall: nft' "$_plugin/state" || fail 'pc: state 没记 nft 引擎'
else
    grep -qx 'pc-firewall: managed' "$_plugin/state" ||
        fail 'pc: state 没记托管引擎'
fi
cmp -s "$WORK/config.before" "$_plugin/state" && fail 'pc: state 跟配置混在一起了'

# ---- 没有 nft、只有 iptables：入口改到 listeners，交给 meow-pc-fw.sh ----
if [ "$(uname -s)" = Linux ]; then
    fixture "$WORK/pc-iptables"
    run_meow_ipt set-mode tun >/dev/null
    run_meow_ipt mode >/dev/null
    grep -qx 'pc-firewall: iptables' "$_plugin/state" ||
        fail 'pc-iptables: state 没记 iptables 引擎'
    grep -qE '^tproxy-port:[ \t]*[0-9]' "$_plugin/config" &&
        fail 'pc-iptables: 顶层 tproxy-port 会和 listeners 里的入口抢端口'
    grep -qx '  - name: tproxy-pc' "$_plugin/config" ||
        fail 'pc-iptables: 没补 tproxy-pc 入口'
    grep -qx '    type: tproxy' "$_plugin/config" ||
        fail 'pc-iptables: tproxy-pc 没有 type: tproxy'
    grep -qx '    listen: 127.0.0.1' "$_plugin/config" ||
        fail 'pc-iptables: tproxy-pc 没绑 127.0.0.1'
    grep -qx '    firewall: false' "$_plugin/config" ||
        fail 'pc-iptables: tproxy-pc 没写 firewall: false'
    grep -qx 'routing-mark: 9527' "$_plugin/config" ||
        fail 'pc-iptables: routing-mark 没写进去'
    run_meow_ipt set-mode off >/dev/null
    run_meow_ipt mode >/dev/null
    grep -q 'name: tproxy-pc' "$_plugin/config" &&
        fail 'pc-iptables: 切到 off 之后 tproxy-pc 入口还在'
    grep -q '^pc-firewall:' "$_plugin/state" &&
        fail 'pc-iptables: 切到 off 之后 state 里还留着 pc-firewall'

    # ---- 两个引擎都没有：prepare 明确降成 off，而不是留一个假的 tun ----
    fixture "$WORK/pc-none"
    printf 'proxy-mode: pc\n' > "$_plugin/state"
    if ! _out=$(run_meow_none prepare 2>&1); then
        fail "pc-none: prepare 应该降级成功，而不是失败：$_out"
    fi
    printf '%s\n' "$_out" | grep -q '需要 nft 或 iptables' ||
        fail "pc-none: 没有说明缺少 nft/iptables：$_out"
    grep -qx 'proxy-mode: off' "$_plugin/state" ||
        fail 'pc-none: 没有降成 off'
    grep -qE '^tproxy-port:[ \t]*[0-9]' "$_plugin/config" &&
        fail 'pc-none: 降成 off 之后还留着 tproxy-port'

    # ---- 上游放行名单：OpenWrt / BusyBox / Android 没有 getent，不能因此得到空名单 ----
    # 空名单会让 catch-all REDIRECT 把 meow 连上游代理的流量也抓回来（节点全超时、外网全断）。
    fixture "$WORK/pc-bypass"
    mkdir -p "$_plugin/data"
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxies:
  - name: node-domain
    type: ss
    server: node.example.com
    port: 443
  - name: node-ip
    type: ss
    server: 198.51.100.9
    port: 443
  - {name: node-flow, type: ss, server: 203.0.113.9, port: 443}
BYP
    if ! _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: 解析上游地址失败：$_out"
    fi
    printf '%s\n' "$_out" | grep -qx '203.0.113.7' ||
        fail "pc-bypass: 没用 getent 解析出域名地址：$_out"
    printf '%s\n' "$_out" | grep -qx '198.51.100.9' ||
        fail "pc-bypass: IP 字面量没进名单：$_out"
    printf '%s\n' "$_out" | grep -qx '203.0.113.9' ||
        fail "pc-bypass: 行内写法的节点没进名单：$_out"

    # getent 不认这个域名时走 meow-cfg resolve（和 meow 同一个系统解析器）。
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxies:
  - name: node-local
    type: ss
    server: localhost
    port: 443
BYP
    if ! _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: meow-cfg 后备没生效：$_out"
    fi
    printf '%s\n' "$_out" | grep -qx '127.0.0.1' ||
        fail "pc-bypass: meow-cfg 没解析出 localhost：$_out"

    # 个别解析不出来：跳过并告警，其余照常放行（死节点连不上，不会被抓回来）。
    # 独立的 fixture + helper 桩，别原地改主 fixture 的 payload。
    fixture "$WORK/pc-bypass-bad"
    mkdir -p "$_plugin/data"
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxies:
  - name: node-ip
    type: ss
    server: 198.51.100.9
    port: 443
  - name: node-bad
    type: ss
    server: no-such-host.invalid
    port: 443
BYP
    printf '#!/bin/sh\nexit 1\n' > "$_plugin/1.3.0/payload/bin/meow-cfg"   # 1 = 解析不出来（不是旧包）
    if ! _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: 个别节点失败不该整体失败：$_out"
    fi
    printf '%s\n' "$_out" | grep -qx '198.51.100.9' ||
        fail "pc-bypass: 好节点没进名单：$_out"
    printf '%s\n' "$_out" | grep -q 'no-such-host.invalid' ||
        fail "pc-bypass: 没告警坏节点：$_out"

    # 一个都解析不出来：不装规则（装了必然打环）。
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxies:
  - name: node-bad
    type: ss
    server: no-such-host.invalid
    port: 443
BYP
    if _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: 全都解析不出来时应该失败，实际成功了：$_out"
    fi
    printf '%s\n' "$_out" | grep -q '一个上游代理地址都解析不出来' ||
        fail "pc-bypass: 没说明是一个都解析不出来：$_out"

    # 预算用完就不再解析：过期订阅里的死域名不能把 started 的 90 秒拖爆。
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxies:
  - name: node-domain
    type: ss
    server: node.example.com
    port: 443
BYP
    MEOW_PC_RESOLVE_BUDGET=0
    export MEOW_PC_RESOLVE_BUDGET
    if _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: 预算为 0 时应该拒绝，实际成功了：$_out"
    fi
    printf '%s\n' "$_out" | grep -q '一个上游代理地址都解析不出来' ||
        fail "pc-bypass: 预算用完没说明原因：$_out"
    unset MEOW_PC_RESOLVE_BUDGET

    # OpenWrt 上真正的最后一级：BusyBox nslookup（getent 没有、旧版 meow-cfg 也没
    # 有 resolve 子命令 → exit 2）。BusyBox 和 glibc 两种输出格式都要认。
    fixture "$WORK/pc-bypass-old"
    mkdir -p "$_plugin/data"
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxies:
  - name: node-bb
    type: ss
    server: bb.example
    port: 443
  - name: node-glibc
    type: ss
    server: glibc.example
    port: 443
BYP
    printf '#!/bin/sh\nexit 2\n' > "$_plugin/1.3.0/payload/bin/meow-cfg"
    cp "$RESOLVBIN/nslookup" "$WORK/nslookup.saved"
    cat > "$RESOLVBIN/nslookup" <<'NS'
#!/bin/sh
echo "Server:		127.0.0.1"
echo "Address:	127.0.0.1:53"
echo ""
echo "Name:	bb.example"
echo "Address 1: 203.0.113.88"
NS
    chmod +x "$RESOLVBIN/nslookup"
    if ! _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: BusyBox nslookup 后备没生效：$_out"
    fi
    printf '%s\n' "$_out" | grep -qx '203.0.113.88' ||
        fail "pc-bypass: 没认出 BusyBox nslookup 的地址：$_out"

    # glibc 的 nslookup 格式（Address: 1.2.3.4，没有序号）。
    cat > "$RESOLVBIN/nslookup" <<'NS'
#!/bin/sh
echo "Server: 127.0.0.1"
echo "Address: 127.0.0.1#53"
echo ""
echo "Non-authoritative answer:"
echo "Name: glibc.example"
echo "Address: 203.0.113.89"
NS
    chmod +x "$RESOLVBIN/nslookup"
    if ! _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: glibc nslookup 后备没生效：$_out"
    fi
    printf '%s\n' "$_out" | grep -qx '203.0.113.89' ||
        fail "pc-bypass: 没认出 glibc nslookup 的地址：$_out"
    cp "$WORK/nslookup.saved" "$RESOLVBIN/nslookup"

    # provider 里的节点在远端，核对不到地址：块写法和行内非空都要拒绝。
    fixture "$WORK/pc-bypass-providers"
    mkdir -p "$_plugin/data"
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxy-providers:
  sub:
    type: http
    url: https://example.com/sub.yaml
proxies: []
BYP
    if _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: proxy-providers 应该拒绝，实际成功了：$_out"
    fi
    printf '%s\n' "$_out" | grep -q 'proxy-providers' ||
        fail "pc-bypass: 没说明是 provider 拿不到地址：$_out"

    cat > "$_plugin/data/config.yaml" <<'BYP'
proxy-providers: {sub: {type: http, url: "https://example.com/sub.yaml"}}
proxies: []
BYP
    if _out=$(run_meow_resolv pc-bypass 2>&1); then
        fail "pc-bypass: 行内 proxy-providers 应该拒绝：$_out"
    fi
    printf '%s\n' "$_out" | grep -q 'proxy-providers' ||
        fail "pc-bypass: 行内 provider 没说明原因：$_out"

    # null / {} / [] 是 meow 对「这个段没设过」的序列化：不能当成有 provider。
    for _empty in 'null' '{}' '[]' '~'; do
        cat > "$_plugin/data/config.yaml" <<BYP
proxy-providers: $_empty
proxies: []
BYP
        if ! _out=$(run_meow_resolv pc-bypass 2>&1); then
            fail "pc-bypass: proxy-providers: $_empty 不该被当成 provider：$_out"
        fi
        printf '%s\n' "$_out" | grep -q . &&
            fail "pc-bypass: proxy-providers: $_empty 不该产生放行 IP：$_out"
    done

    # ---- started：一个都解析不出来时拒绝装规则；有可用地址时真的挂上 MEOW_PC ----
    # 这一层以前只测到 pc-bypass，started 自己「拒绝/挂链」没有断言。
    command -v python3 >/dev/null 2>&1 || fail 'started 用例需要一个 python3 来占端口'
    fixture "$WORK/pc-started"
    mkdir -p "$_plugin/data" "$WORK/logbin"
    printf '7893\n' > "$_plugin/data/listen"
    LOG="$WORK/iptables.log"
    : > "$LOG"
    cat > "$WORK/logbin/iptables" <<'IPT'
#!/bin/sh
printf '%s\n' "$*" >> "$IPT_LOG"
case " $* " in *" -D "*) exit 1 ;; esac
exit 0
IPT
    printf '#!/bin/sh\nexit 1\n' > "$WORK/logbin/nft"
    printf '#!/bin/sh\nexit 1\n' > "$WORK/logbin/getent"
    printf '#!/bin/sh\nexit 1\n' > "$WORK/logbin/nslookup"
    chmod +x "$WORK/logbin/iptables" "$WORK/logbin/nft" "$WORK/logbin/getent" "$WORK/logbin/nslookup"
    run_started() {
        IPT_LOG="$LOG" PATH="$WORK/logbin:$PATH" SVCD_PLUGIN_DIR="$_plugin" \
            sh "$_plugin/1.3.0/payload/bin/meow.sh" "$@" 2>&1
    }
    printf 'proxy-mode: pc\n' > "$_plugin/state"
    run_started prepare >/dev/null
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxies:
  - name: bad
    type: ss
    server: no-such-host.invalid
    port: 443
BYP
    printf '#!/bin/sh\nexit 1\n' > "$_plugin/1.3.0/payload/bin/meow-cfg"
    IPT_LOG="$LOG" PATH="$WORK/logbin:$PATH" SVCD_PLUGIN_DIR="$_plugin" \
        sh "$_plugin/1.3.0/payload/bin/meow.sh" run >/dev/null 2>&1 &
    _meow_pid=$!
    if _out=$(run_started started); then
        fail "started: 一个都解析不出来时应该失败：$_out"
    fi
    if grep -q -- '-I OUTPUT' "$LOG"; then
        fail 'started: 解析失败时不该挂 OUTPUT 跳转'
    fi
    cat > "$_plugin/data/config.yaml" <<'BYP'
proxies:
  - name: ok
    type: ss
    server: 198.51.100.9
    port: 443
BYP
    if ! _out=$(run_started started); then
        fail "started: 有可用地址时不该失败：$_out"
    fi
    grep -q -- '-I OUTPUT 1 -j MEOW_PC' "$LOG" ||
        fail 'started: 成功后没挂 MEOW_PC'
    kill "$_meow_pid" 2>/dev/null || true
    wait "$_meow_pid" 2>/dev/null || true

    # ---- stop：崩溃残留的 nft 表要清掉（meow 自己只在下次启动时扫） ----
    fixture "$WORK/stop-nft"
    mkdir -p "$WORK/nftbin"
    NFLOG="$WORK/nft.log"
    : > "$NFLOG"
    cat > "$WORK/nftbin/nft" <<'NFT'
#!/bin/sh
case "$1" in
  list) echo "table inet meow_tproxy_123_0" ;;
  delete) printf '%s\n' "$*" >> "$NFT_LOG" ;;
esac
exit 0
NFT
    printf '#!/bin/sh\nexit 1\n' > "$WORK/nftbin/iptables"
    chmod +x "$WORK/nftbin/nft" "$WORK/nftbin/iptables"
    NFT_LOG="$NFLOG" PATH="$WORK/nftbin:$PATH" SVCD_PLUGIN_DIR="$_plugin" \
        sh "$_plugin/1.3.0/payload/bin/meow.sh" stop >/dev/null 2>&1
    grep -qx 'delete table inet meow_tproxy_123_0' "$NFLOG" ||
        fail 'stop: 没清掉残留的 meow_tproxy_* 表'

    # ---- stop：state 丢了也要尝试摘 iptables 跳转 ----
    fixture "$WORK/stop-ipt-nostate"
    mkdir -p "$WORK/iptbin2"
    IPTLOG="$WORK/ipt2.log"
    : > "$IPTLOG"
    cat > "$WORK/iptbin2/iptables" <<'IPT'
#!/bin/sh
printf '%s\n' "$*" >> "$IPT_LOG"
case " $* " in *" -D "*) exit 1 ;; esac
exit 0
IPT
    printf '#!/bin/sh\nexit 1\n' > "$WORK/iptbin2/nft"
    chmod +x "$WORK/iptbin2/iptables" "$WORK/iptbin2/nft"
    IPT_LOG="$IPTLOG" PATH="$WORK/iptbin2:$PATH" SVCD_PLUGIN_DIR="$_plugin" \
        sh "$_plugin/1.3.0/payload/bin/meow.sh" stop >/dev/null 2>&1
    grep -q -- '-D OUTPUT -j MEOW_PC' "$IPTLOG" ||
        fail 'stop: state 缺失时没尝试摘 MEOW_PC'
fi

# 用户改 mixed-port，跟着走（配置是 meow 的，端口以它为准）
# started 的 fixture 把 meow-cfg 换成了桩，这里重新起一个干净的（前面那些 fixture
# 的 _plugin 已经被后面的用例覆盖了）。
fixture "$WORK/pc-mixed"
printf 'proxy-mode: pc\n' > "$_plugin/state"
sed -i 's/^mixed-port: 7891/mixed-port: 1080/' "$_plugin/config"
run_meow mode >/dev/null
grep -qx 'mixed-port: 1080' "$_plugin/config" || fail 'pc: 改 config 的 mixed-port 没生效'

# ---- off：从 pc 切回来，只留 mixed-port，tproxy/mark/tun 全撤 ----
fixture "$WORK/off"
run_meow set-mode tun >/dev/null
run_meow mode >/dev/null
run_meow set-mode off >/dev/null
grep -qx 'proxy-mode: off' "$_plugin/state" || fail 'off: state 里的代理类型没改成 off'
run_meow mode >/dev/null
grep -qx 'mixed-port: 7891' "$_plugin/config" || fail 'off: mixed-port 被动过'
grep -qx 'tproxy-port:.*' "$_plugin/config" && fail 'off: 不该有 tproxy-port'
grep -qx 'routing-mark:.*' "$_plugin/config" && fail 'off: 不该有 routing-mark'
grep -A1 -x 'tun:' "$_plugin/config" | grep -qx '  enable: false' || fail 'off: tun 没关掉'

# ---- meow 序列化出来的 "tun: null" 和我们补的真块：同一个键两份，meow 直接拒 ----
# 订阅一更新，meow 就把 config 重写一遍，没设过的段写成 "tun: null"；老版本又在末尾补过
# 一份 "tun:"。两份凑到一起就是 duplicate entry with key "tun"，插件再也起不来。启动时
# 要丢掉 null 那份、只留真块，而且真块里的内容一个字不能动。
fixture "$WORK/duplicate-null"
cat > "$_plugin/config" <<'DUP'
mixed-port: 7891
proxies:
  - name: node-1
    type: direct
tun: null
rules:
  - MATCH,DIRECT

tun:
  enable: false
  stack: gvisor
DUP
run_meow mode >/dev/null
[ "$(grep -c '^tun:' "$_plugin/config")" = 1 ] ||
    fail "duplicate-null: tun 还有 $(grep -c '^tun:' "$_plugin/config") 份"
grep -A2 -x 'tun:' "$_plugin/config" | grep -qx '  enable: false' ||
    fail 'duplicate-null: tun 没关掉'
grep -qx '  stack: gvisor' "$_plugin/config" || fail 'duplicate-null: 真块里的 stack 被删了'
grep -q 'node-1' "$_plugin/config" || fail 'duplicate-null: 订阅内容被弄丢了'
grep -q 'MATCH,DIRECT' "$_plugin/config" || fail 'duplicate-null: 规则被弄丢了'
cp "$_plugin/config" "$WORK/duplicate-null.once"
run_meow mode >/dev/null
cmp -s "$WORK/duplicate-null.once" "$_plugin/config" || fail 'duplicate-null: 第二次跑改了文件'

# ---- 只有 "tun: null"：空段补成真块，tun.enable 写成 false ----
# "tun: null" 是 meow 对「这个段没设过」的序列化；留着也能跑，但订阅里带进来的 tun 块
# 必须关掉（非 root 的桌面去开真 TUN 会半死不活），所以统一补出 `tun:` 块并写 false。
# Windows 那份用例（tools/meow-config-test.ps1 的 null-only）盯的是同一条。
fixture "$WORK/null-only"
cat > "$_plugin/config" <<'NUL'
mixed-port: 7891
tun: null
NUL
run_meow mode >/dev/null
[ "$(grep -c '^tun:' "$_plugin/config")" -eq 1 ] || fail 'null-only: tun 写成了两份'
grep -A1 -x 'tun:' "$_plugin/config" | grep -qx '  enable: false' ||
    fail 'null-only: tun.enable 没写成 false'
grep -q 'tun: null' "$_plugin/config" && fail 'null-only: null 还留着'

# ---- router 形态碰到 "dns: null"：同样换成真块头，不能补出第二个 dns ----
fixture "$WORK/dns-null"
cat > "$_plugin/config" <<'DN'
mixed-port: 7891
dns: null
tun:
  enable: false
DN
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
[ "$(grep -c '^dns:' "$_plugin/config")" = 1 ] || fail 'dns-null: dns 写成了两份'
grep -A1 -x 'dns:' "$_plugin/config" | grep -qx '  enable: true' || fail 'dns-null: dns.enable 没写进去'

# ---- 页面上的三个值 ↔ 形态：tun=pc / tproxy=router / off=off ----
fixture "$WORK/labels"
run_meow set-mode tun >/dev/null
[ "$(state_of)" = pc ] || fail 'labels: tun 没落成 pc'
if [ "$(uname -s)" = Linux ]; then
    run_meow set-mode tproxy >/dev/null
    [ "$(state_of)" = router ] || fail 'labels: tproxy 没落成 router'
else
    # 网关形态只有 Linux 有；别的平台要明确拒绝，而不是写进 state。
    if run_meow set-mode tproxy >/dev/null 2>&1; then fail 'labels: 非 Linux 上 tproxy 应该被拒'; fi
    [ "$(state_of)" = pc ] || fail 'labels: 被拒的 tproxy 改了 state'
fi
run_meow set-mode off >/dev/null
[ "$(state_of)" = off ] || fail 'labels: off 没落成 off'
if run_meow set-mode turbo >/dev/null 2>&1; then fail 'labels: 非法值应该被拒'; fi
[ "$(state_of)" = off ] || fail 'labels: 非法值把 state 改了'
run_meow status | grep -q '"proxy":"off"' || fail 'labels: status 没报出代理类型'

# ---- router：删掉顶层 tproxy-port，DNS 绑 0.0.0.0，自带一条 tproxy 入口 ----
fixture "$WORK/router"
# 直接写缓存：网关形态的平台检查不走这里，这里只测受管键怎么写。
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow fw status >/dev/null
# 顶层 tproxy-port 会和 listeners 里的入口抢端口：置空（不删行，用户的注释留着）
grep -qE '^tproxy-port:[ \t]*[0-9]' "$_plugin/config" &&
    fail 'router: 顶层 tproxy-port 应该置空（会和 listeners 里的入口抢端口）'
grep -qx '  listen: 0.0.0.0:1053' "$_plugin/config" || fail 'router: dns.listen 没改成 0.0.0.0:1053'
grep -qx '    type: tproxy' "$_plugin/config" || fail 'router: 没补 tproxy 入口'
grep -qx '    firewall: false' "$_plugin/config" || fail 'router: tproxy 入口没写 firewall: false'
grep -qx '  enable: false' "$_plugin/config" || fail 'router: tun 没关掉'

# ---- 切来切去：入口被摘掉之后，端口要记得住 ----
# off / pc 形态下那条 tproxy 入口必须摘掉（顶层 tproxy-port 和它抢同一个端口），但端口
# 是用户写过的：切回网关形态时还得是它，不能被重置成默认的 7893。
fixture "$WORK/router-port"
mkdir -p "$_plugin/data"
cat > "$_plugin/config" <<'RP'
mixed-port: 7890
tproxy-port: 7895
dns:
  enable: true
  listen: 0.0.0.0:1053
listeners:
- name: tproxy-tcp
  type: tproxy
  port: 7895
  listen: "0.0.0.0"
  firewall: false
RP
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
run_meow set-mode off >/dev/null
run_meow mode >/dev/null
grep -q 'type: tproxy' "$_plugin/config" && fail 'router-port: off 形态下不该留着 tproxy 入口'
grep -qx 'tproxy-port: 7895' "$_plugin/state" ||
    fail "router-port: 摘入口时没记住端口（$(grep tproxy-port "$_plugin/state" 2>/dev/null)）"
run_meow set-mode tproxy >/dev/null
run_meow mode >/dev/null
awk '/^listeners:/ { inb = 1; next } /^[^ \t]/ { inb = 0 } inb && /^[ \t]+port:/ { print }' \
    "$_plugin/config" | grep -qx '    port: 7895' ||
    fail "router-port: 切回网关形态后入口端口变了（$(grep -A3 'name: tproxy' "$_plugin/config" | tr '\n' ' ')）"
grep -qx '    max-connections: 4096' "$_plugin/config" ||
    fail 'router-port: 补出来的入口没带 max-connections: 4096'

# ---- 重复跑要幂等 ----
cp "$_plugin/config" "$WORK/once.yaml"
run_meow fw status >/dev/null
cmp -s "$WORK/once.yaml" "$_plugin/config" || fail 'router: 第二次跑改了文件'

# ---- router 切回 pc / off：listeners 里那条 tproxy 要摘掉，dns.listen 收回 loopback ----
# 留着那条 tproxy，pc 形态的顶层 tproxy-port 就和它抢同一个端口：meow 报
# "port 7893 already used by listener 'tproxy'"，插件直接起不来（页面上先选 tproxy 再选
# tun 就撞这个）。dns.listen 只把地址收回 127.0.0.1，端口保留（见 #39：写死 5353 会和
# mDNS/avahi 撞），所以这里认 127.0.0.1:1053 而不是 5353。
fixture "$WORK/router-leave"
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
grep -qx '    type: tproxy' "$_plugin/config" || fail 'router-leave: 没补上 tproxy 入口'
grep -qx '  listen: 0.0.0.0:1053' "$_plugin/config" || fail 'router-leave: dns.listen 没改成 0.0.0.0'
printf 'proxy-mode: pc\n' > "$_plugin/state"
run_meow mode >/dev/null
grep -q 'type: tproxy' "$_plugin/config" && fail 'router-leave: 切回 pc 之后 tproxy 入口还在'
grep -qx '  listen: 127.0.0.1:1053' "$_plugin/config" ||
    fail "router-leave: 切回 pc 之后 dns.listen 没收回 loopback（$(grep '  listen:' "$_plugin/config" | head -1)）"
grep -qx 'tproxy-port: 7893' "$_plugin/config" || fail 'router-leave: pc 的 tproxy-port 没写进去'
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
printf 'proxy-mode: off\n' > "$_plugin/state"
run_meow mode >/dev/null
grep -q 'type: tproxy' "$_plugin/config" && fail 'router-leave: 切到 off 之后 tproxy 入口还在'
grep -qx '  listen: 127.0.0.1:1053' "$_plugin/config" ||
    fail "router-leave: 切到 off 之后 dns.listen 没收回 loopback（$(grep '  listen:' "$_plugin/config" | head -1)）"
grep -qx 'tproxy-port:.*' "$_plugin/config" && fail 'router-leave: 切到 off 之后 tproxy-port 还在'

# ---- 手写的网关配置：格式原样保留，只改该改的那几行 ----
# 路由器上那份是顶格写 listeners、带行尾注释、routing-mark / tun: null 都在的写法。
# 插件只该动 behavior、provider 的绝对路径，再把空段 tun: null 补成真块（tun.enable
# 必须写成 false）；别重排缩进、别补第二条入口、别删 mark。
fixture "$WORK/surgical"
cat > "$_plugin/config" <<'SG'
mixed-port: null                                   # 网关不需要 LAN 侧 HTTP/SOCKS
mode: rule
log-level: warning
dns:
  enable: true
  listen: "0.0.0.0:1053"                            # 必须配 meow-fw.sh 的 DNS_PORT
geodata:
  mmdb-path: '@DATA@/Country.mmdb'
rule-providers:
  cn_domains:
    type: file
    behavior: domain
    path: /etc/sr/meow/cn_domains.yaml
strict: null
tproxy-port: null
# tproxy-sni 已废弃，改用上面的 sniffer
routing-mark: 9527
listeners:
- name: tproxy-tcp
  type: tproxy
  port: 7893
  listen: "0.0.0.0"
  firewall: false
  max-connections: 4096
tun: null
max-connections: 4096
rules:
  - MATCH,DIRECT
SG
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
[ "$(grep -c 'type: tproxy' "$_plugin/config")" = 1 ] || fail 'surgical: 又补了一条 tproxy 入口'
grep -qx 'routing-mark: 9527' "$_plugin/config" || fail 'surgical: routing-mark 被删了'
grep -qx '# tproxy-sni 已废弃，改用上面的 sniffer' "$_plugin/config" ||
    fail 'surgical: 顶格注释被吞了'
grep -qx '  max-connections: 4096' "$_plugin/config" || fail 'surgical: 用户的 max-connections 被动过'
grep -qx '    behavior: classical' "$_plugin/config" || fail 'surgical: behavior 没改成 classical'
grep -qx '    path: cn_domains.yaml' "$_plugin/config" || fail 'surgical: provider 的绝对路径没换'
[ "$(grep -c '^mixed-port: 7890' "$_plugin/config")" = 0 ] || fail 'surgical: 网关形态不该塞 mixed-port'
grep -q '^  listen: "0.0.0.0:1053"' "$_plugin/config" || fail 'surgical: dns.listen 被重写了'
grep -q 'tun: null' "$_plugin/config" && fail 'surgical: tun: null 还留着'
grep -A1 -x 'tun:' "$_plugin/config" | grep -qx '  enable: false' ||
    fail 'surgical: tun: null 没补成 tun.enable: false'

# ---- 1.3.11/1.3.12 模板里那套 DNS fallback：国内连不上，境外域名卡满 5 秒还返回空答案 ----
# fallback-filter 把默认解析器给的境外答案判成「该走 fallback」，于是每条查询都等 fallback
# 超时，最后一条答案都没有（实测 5009 ms、无 Answer；删掉这段是 54 ms、有 Answer）。1.3.10
# 及更早的模板没有这一段，所以同一个 provider 在老设备上并不慢——升级上来的那份要就地删掉。
fixture "$WORK/dns-fallback"
cat > "$_plugin/config" <<'FB'
mixed-port: 7891
dns:
  enable: true
  listen: 127.0.0.1:5353
  nameserver:
  - 223.5.5.5
  nameserver-policy:
    "rule-set:cn_domains": [223.5.5.5]
  fallback-filter:
    geoip: true
    domain:
      - '+.google.com'
  fallback:
    - https://dns.google/dns-query
    - https://1.1.1.1/dns-query
    - tls://8.8.8.8:853
rules:
  - MATCH,DIRECT
FB
run_meow mode >/dev/null
grep -q 'dns\.google' "$_plugin/config" && fail 'dns-fallback: 模板那套 fallback 还在'
grep -q 'fallback-filter' "$_plugin/config" && fail 'dns-fallback: fallback-filter 还在'
grep -qx '  - 223.5.5.5' "$_plugin/config" || fail 'dns-fallback: nameserver 被删了'
grep -q 'rule-set:cn_domains' "$_plugin/config" || fail 'dns-fallback: nameserver-policy 被删了'
grep -q 'MATCH,DIRECT' "$_plugin/config" || fail 'dns-fallback: 规则被弄丢了'
cp "$_plugin/config" "$WORK/dns-fallback.once"
run_meow mode >/dev/null
cmp -s "$WORK/dns-fallback.once" "$_plugin/config" || fail 'dns-fallback: 第二次跑改了文件'

# 用户自己配的 fallback（不是模板那三条）一个字不动：那是他的选择，不是模板的锅。
fixture "$WORK/dns-fallback-own"
cat > "$_plugin/config" <<'FBO'
mixed-port: 7891
dns:
  enable: true
  nameserver:
  - 223.5.5.5
  fallback:
    - https://doh.example/dns-query
  fallback-filter:
    geoip: false
FBO
run_meow mode >/dev/null
# off 形态会把 tun 补成真块（enable: false），所以整份文件不再和刚才一模一样；
# 这里盯的是「用户自己写的那几行一个字不动」，以及重复跑幂等。
grep -q 'doh\.example' "$_plugin/config" || fail 'dns-fallback-own: 用户自己的 fallback 被删了'
grep -q 'fallback-filter' "$_plugin/config" || fail 'dns-fallback-own: 用户自己的 fallback-filter 被删了'
cp "$_plugin/config" "$WORK/dns-fallback-own.once"
run_meow mode >/dev/null
cmp -s "$WORK/dns-fallback-own.once" "$_plugin/config" ||
    fail 'dns-fallback-own: 第二次跑改了文件'

# ---- provider 的 path 是 '...' 包着的绝对路径：引号不能挡住就地改写 ----
# 模板里写的是 path: '@DATA@/cn_domains.yaml'，渲染完是带引号的绝对路径。只认裸绝对路径的
# 写法会漏掉它：日志说「已经换成数据目录里的那份」，文件里却一个字没动；数据目录一挪
# meow 就报 "path ... escapes the provider directory"，整份配置起不来。
fixture "$WORK/provider-quoted"
cat > "$_plugin/config" <<'PQ'
mixed-port: 7891
rule-providers:
  cn_domains:
    type: file
    behavior: classical
    path: '/etc/sr/meow/cn_domains.yaml'
PQ
run_meow mode >/dev/null
grep -qx '    path: cn_domains.yaml' "$_plugin/config" ||
    fail 'provider-quoted: 带引号的绝对路径没换成文件名'

# ---- "listeners: null" + router：补 tproxy 入口不能补出第二份 listeners ----
# meow 重写 config 时把没设过的段写成 "listeners: null"；只认 "listeners:" 空块头的代码会
# 整块追加，同一个键两份，meow 报 duplicate entry with key "listeners" 直接起不来。
fixture "$WORK/listeners-null"
cat > "$_plugin/config" <<'LN'
mixed-port: 7890
dns:
  enable: true
  listen: 127.0.0.1:5353
listeners: null
rules:
  - MATCH,DIRECT
LN
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
[ "$(grep -c '^listeners:' "$_plugin/config")" = 1 ] ||
    fail "listeners-null: listeners 有 $(grep -c '^listeners:' "$_plugin/config") 份"
grep -qx '    type: tproxy' "$_plugin/config" || fail 'listeners-null: 没补上 tproxy 入口'
grep -q 'listeners: null' "$_plugin/config" && fail 'listeners-null: null 还留着'
cp "$_plugin/config" "$WORK/listeners-null.once"
run_meow mode >/dev/null
cmp -s "$WORK/listeners-null.once" "$_plugin/config" || fail 'listeners-null: 第二次跑改了文件'

# ---- 已经被写成两份 listeners 的旧配置：启动时把 null 那份清掉 ----
fixture "$WORK/listeners-dup"
cat > "$_plugin/config" <<'LD'
mixed-port: 7890
listeners: null
listeners:
  - name: tproxy
    type: tproxy
    port: 7893
    listen: 0.0.0.0
    firewall: false
rules:
  - MATCH,DIRECT
LD
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
[ "$(grep -c '^listeners:' "$_plugin/config")" = 1 ] ||
    fail "listeners-dup: 修完还是有 $(grep -c '^listeners:' "$_plugin/config") 份 listeners"
grep -qx '    type: tproxy' "$_plugin/config" || fail 'listeners-dup: tproxy 入口被删了'

# ---- meow 自己重写过的配置：加完订阅那份，routing-mark 是 null ----
# meow 面板上"添加订阅"会把整份配置按它内存里的 raw 重写一遍：注释没了、顺序按结构体排、
# 没设过的键全部摊成 "x: null"，listeners 的条目落到顶格。启动时文件里没有 routing-mark
# 的话，它就这么写回 null —— 而 meow-fw.sh 的 "-m mark --mark 9527 -j RETURN" 认的是这个
# 值，两边对不上。插件把受管键再写一遍，其余一个字不动。
fixture "$WORK/meow-rewrite"
cat > "$_plugin/config" <<'MR'
port: null
mixed-port: null
mode: null
log-level: warning
dns:
  enable: true
  listen: 0.0.0.0:1053
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  nameserver:
  - 223.5.5.5
proxies:
- type: direct
  name: n1
proxy-groups: []
rules:
- MATCH,DIRECT
rule-providers: null
subscriptions:
- name: s1
  url: http://127.0.0.1:1/sub.yaml
  interval: null
  last-updated: 1
tproxy-port: null
routing-mark: null
listeners:
- name: tproxy-tcp
  type: tproxy
  port: 7893
  listen: 0.0.0.0
  firewall: false
  max-connections: 4096
tun: null
max-connections: 4096
MR
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
grep -qx 'routing-mark: 9527' "$_plugin/config" ||
    fail 'meow-rewrite: routing-mark: null 没补成 9527'
[ "$(grep -c '^listeners:' "$_plugin/config")" = 1 ] ||
    fail "meow-rewrite: listeners 变成了 $(grep -c '^listeners:' "$_plugin/config") 份"
[ "$(grep -c 'type: tproxy' "$_plugin/config")" = 1 ] ||
    fail 'meow-rewrite: tproxy 入口变成了两份'
grep -qx '  listen: 0.0.0.0:1053' "$_plugin/config" ||
    fail 'meow-rewrite: dns.listen 被改掉了'
grep -qE '^tproxy-port:[ \t]*[0-9]' "$_plugin/config" &&
    fail 'meow-rewrite: 顶层 tproxy-port 没置空'
grep -q 'name: s1' "$_plugin/config" || fail 'meow-rewrite: 订阅被弄丢了'
cp "$_plugin/config" "$WORK/meow-rewrite.once"
run_meow mode >/dev/null
cmp -s "$WORK/meow-rewrite.once" "$_plugin/config" ||
    fail 'meow-rewrite: 第二次跑改了文件'

# 用户自己定的 mark 要跟着走，别一律写成 9527。
fixture "$WORK/mark-keep"
printf 'mixed-port: 7890\nrouting-mark: 1234\nrules:\n  - MATCH,DIRECT\n' > "$_plugin/config"
printf 'proxy-mode: router\n' > "$_plugin/state"
run_meow mode >/dev/null
grep -qx 'routing-mark: 1234' "$_plugin/config" || fail 'mark-keep: 用户的 routing-mark 被改成 9527 了'

# pc 形态同理：null 也是没设，补回 9527；0 不算 mark，别往 iptables 里塞 --mark 0。
fixture "$WORK/pc-nullmark"
printf 'mixed-port: 7890\nrouting-mark: null\nrules:\n  - MATCH,DIRECT\n' > "$_plugin/config"
run_meow set-mode tun >/dev/null
run_meow mode >/dev/null
grep -qx 'routing-mark: 9527' "$_plugin/config" || fail 'pc-nullmark: null 没补成 9527'

# ---- 加订阅把本地 rules 顶掉了：启动时提示一句，但别猜着恢复 ----
# meow 保存订阅时用订阅里那份 rules 整体替换运行时的；订阅没带 rules，运行时规则就只剩
# "rules: []"，代理按兜底规则走。提示指向 meow 自己留的 config.yaml.bak。
fixture "$WORK/rules-wiped"
mkdir -p "$_plugin/data"
printf 'mixed-port: 7890\nsubscriptions:\n- name: s1\n  url: http://127.0.0.1:1/x.yaml\nrules: []\nrouting-mark: null\n' > "$_plugin/data/config.yaml"
printf 'mixed-port: 7890\nrules:\n  - RULE-SET,cn_domains,DIRECT\n  - MATCH,DIRECT\n' > "$_plugin/data/config.yaml.bak"
_out=$(run_meow mode 2>&1)
case "$_out" in
    *'rules 是空的'*) ;;
    *) fail 'rules-wiped: 规则被订阅顶掉了没提示' ;;
esac
grep -q 'rules: \[\]' "$_plugin/data/config.yaml" || fail 'rules-wiped: 提示归提示，不该动配置'
grep -q 'RULE-SET,cn_domains' "$_plugin/data/config.yaml" && fail 'rules-wiped: 不该自动拿备份恢复（猜的）'

# 没有订阅（或者备份里也没规则）就别乱叫。
fixture "$WORK/rules-empty-ok"
mkdir -p "$_plugin/data"
printf 'mixed-port: 7890\nrules: []\n' > "$_plugin/data/config.yaml"
printf 'mixed-port: 7890\nrules:\n  - MATCH,DIRECT\n' > "$_plugin/data/config.yaml.bak"
_out=$(run_meow mode 2>&1)
case "$_out" in
    *'rules 是空的'*) fail 'rules-empty-ok: 没订阅也提示了' ;;
esac

# ---- cn_domains 的表是古典写法：behavior 不能是 domain ----
# domain 型把 "DOMAIN-SUFFIX,00cdn.com" 当成一个域名塞进 trie，永远匹配不到，日志还一声
# 不响；1.3.5 之前的模板就是这么写的，启动时就地改过来。别的 provider 一个字不动。
fixture "$WORK/cn-behavior"
cat > "$_plugin/config" <<'CB'
mixed-port: 7890
rule-providers:
  cn_domains:
    type: file
    behavior: domain
    path: cn_domains.yaml
  other:
    type: file
    behavior: domain
    path: other.yaml
rules:
  - RULE-SET,cn_domains,DIRECT
CB
run_meow mode >/dev/null
grep -qx '    behavior: classical' "$_plugin/config" ||
    fail 'cn-behavior: cn_domains 的 behavior 没改成 classical'
[ "$(grep -c 'behavior: domain' "$_plugin/config")" = 1 ] ||
    fail 'cn-behavior: 别人的 behavior 也被改了'
grep -q 'DOMAIN-SUFFIX,' "$_plugin/data/cn_domains.yaml" ||
    fail 'cn-behavior: 落下去的表不是古典写法'
grep -q '^    behavior: classical' "$REPO/plugins/meow/package/payload/config.yaml" ||
    fail 'cn-behavior: 模板里的 behavior 不是 classical'

# ---- 包里带的数据文件：第一次落地到数据目录，之后不覆盖 ----
# Country.mmdb 是 GEOIP 规则要用的库；cn_domains.yaml 是 file 型 rule-provider 的表，而
# file 型的 path 相对数据目录解析——留在安装目录里等于没带，meow 每次启动都报
# "rule-provider 'cn_domains': payload prefetch failed"，那条 RULE-SET 一直是空集。
fixture "$WORK/geodata"
run_meow mode >/dev/null
for _f in Country.mmdb cn_domains.yaml; do
    [ -f "$_plugin/data/$_f" ] || fail "geodata: 数据目录里没有 $_f"
    cmp -s "$_plugin/1.3.0/payload/$_f" "$_plugin/data/$_f" ||
        fail "geodata: 落下去的不是包里那份 $_f"
done
# meow 缺这两份库时会自己去 GitHub 下（GEOIP / GEOSITE / IP-ASN 规则一用到就下），设备
# 上游还没通时那一步会一直卡着：先放空占位，别让启动挂在下载上。
for _f in GeoLite2-ASN.mmdb geosite.dat; do
    [ -f "$_plugin/data/$_f" ] || fail "geodata: 没有 $_f 的空占位"
    [ -s "$_plugin/data/$_f" ] && fail "geodata: $_f 的占位不是空的"
done
echo 'updated-by-meow' > "$_plugin/data/Country.mmdb"
echo 'updated-by-meow' > "$_plugin/data/cn_domains.yaml"
echo 'real-asn' > "$_plugin/data/GeoLite2-ASN.mmdb"
run_meow mode >/dev/null
grep -qx 'updated-by-meow' "$_plugin/data/Country.mmdb" ||
    fail 'geodata: 覆盖了数据目录里已有的库'
grep -qx 'real-asn' "$_plugin/data/GeoLite2-ASN.mmdb" ||
    fail 'geodata: 覆盖了数据目录里已有的 ASN 库'

# ---- 放在 config 旁边（<插件目录>/<名字>）的库也算数：搬进数据目录 ----
# 手搭的那套把 config.yaml 和 geo 库、域名表放在同一个目录里，meow 在那儿自动找得到；
# 插件这边 meow 的家目录是 <插件目录>/data，所以启动时把它们搬进去。
fixture "$WORK/geodata-beside"
printf 'real-geosite\n' > "$_plugin/geosite.dat"
printf 'real-asn\n' > "$_plugin/GeoLite2-ASN.mmdb"
run_meow mode >/dev/null
grep -qx 'real-geosite' "$_plugin/data/geosite.dat" ||
    fail 'geodata: config 旁边的 geosite.dat 没搬进数据目录'
grep -qx 'real-asn' "$_plugin/data/GeoLite2-ASN.mmdb" ||
    fail 'geodata: config 旁边的 GeoLite2-ASN.mmdb 没搬进数据目录'
grep -q 'DOMAIN-SUFFIX,' "$_plugin/data/cn_domains.yaml" ||
    fail 'geodata: 包里的域名表没落地'

# ---- @DATA@ / %DATA% 占位符：渲染进 data/config.yaml 时才换成真路径 ----
# 我们自己的 config 里留着占位符是正常状态（模板就是这么写的，插件搬家它也跟着搬）；
# meow 读的是运行时那份，里面必须是真路径，否则 GeoIP 库按字面路径打不开。
fixture "$WORK/data-placeholder"
cat > "$_plugin/config" <<'OLD'
mixed-port: 7890
geodata:
  mmdb-path: '@DATA@/Country.mmdb'
  geosite-path: '%DATA%/geosite.dat'
rules:
  - GEOIP,lan,DIRECT,no-resolve
OLD
run_meow mode >/dev/null
[ -f "$_plugin/data/config.yaml" ] || fail '@DATA@: 没渲染出 data/config.yaml'
grep -q '@DATA@\|%DATA%' "$_plugin/data/config.yaml" && fail '@DATA@: 运行时配置里还剩占位符'
grep -qx "  mmdb-path: '$_plugin/data/Country.mmdb'" "$_plugin/data/config.yaml" ||
    fail "@DATA@: mmdb-path 没换成数据目录（$(grep mmdb-path "$_plugin/data/config.yaml")）"
grep -qx "  geosite-path: '$_plugin/data/geosite.dat'" "$_plugin/data/config.yaml" ||
    fail '%DATA%: geosite-path 没换成数据目录'
grep -q '@DATA@' "$_plugin/config" || fail '@DATA@: 我们自己的 config 不该被换掉'
# 幂等：再跑一次不该再改文件。
cp "$_plugin/data/config.yaml" "$WORK/data-placeholder.once"
run_meow mode >/dev/null
cmp -s "$WORK/data-placeholder.once" "$_plugin/data/config.yaml" || fail '@DATA@: 第二次渲染改了文件'

# ---- 订阅那几块：面板加订阅时 meow 重写运行时配置，我们自己的 config 一个字不动 ----
fixture "$WORK/runtime-merge"
mkdir -p "$_plugin/data"
cat > "$_plugin/data/config.yaml" <<'RT'
mixed-port: 7890
proxies:
- name: node-sub
  type: ss
  server: 1.2.3.4
proxy-groups:
- name: PROXY
  type: select
  proxies:
  - node-sub
rules:
- MATCH,PROXY
subscriptions:
- name: s1
  url: https://example.com/sub
  last-updated: 1700000000
RT
run_meow mode >/dev/null
_got="$_plugin/data/config.yaml"
# 合进来了
grep -q 'name: node-sub' "$_got" || fail 'runtime: 订阅的 proxies 没合进来'
grep -q 'name: PROXY' "$_got" || fail 'runtime: 订阅的 proxy-groups 没合进来'
grep -q -- '- MATCH,PROXY' "$_got" || fail 'runtime: 订阅的 rules 没合进来'
grep -q 'url: https://example.com/sub' "$_got" ||
    fail 'runtime: 订阅列表没搬（重启之后页面里就看不到订阅了）'
# 同一个键只有一份
for _key in proxies proxy-groups rules subscriptions; do
    [ "$(grep -c "^$_key:" "$_got")" = 1 ] || fail "runtime: $_key 出现了不止一份"
done
# 我们自己的 config 里没有订阅内容（它自己那份 proxies 是另一回事）
grep -q 'node-sub' "$_plugin/config" && fail 'runtime: 订阅内容被写进了我们自己的 config'
# 幂等
cp "$_got" "$WORK/runtime-merge.once"
run_meow mode >/dev/null
cmp -s "$WORK/runtime-merge.once" "$_got" || fail 'runtime: 第二次渲染改了文件'

# ---- pre-rules：我们自己的规则排在订阅那几千条前面，而且只写一条 ----
# 订阅刷新会把 rules 整块换掉，所以本地必须排在最前面的那条（典型 SUB-RULE,cn-direct）
# 不能写在 rules 里，要写在 config 的 pre-rules 里。
fixture "$WORK/pre-rules"
mkdir -p "$_plugin/data"
printf 'mixed-port: 7890\npre-rules:\n- SUB-RULE,cn-direct\nsub-rules:\n  cn-direct:\n  - DOMAIN-SUFFIX,webx.xin,DIRECT\n' > "$_plugin/config"
printf 'mixed-port: 7890\nrules:\n- MATCH,PROXY\n' > "$_plugin/data/config.yaml"
run_meow mode >/dev/null
_got="$_plugin/data/config.yaml"
[ "$(awk '/^rules:/ { print; getline; print; exit }' "$_got" | tail -1)" = '- SUB-RULE,cn-direct' ] ||
    fail "pre-rules: 没排到 rules 的头上（$(sed -n '/^rules:/,+1p' "$_got")）"
grep -q -- '- MATCH,PROXY' "$_got" || fail 'pre-rules: 订阅的规则被弄丢了'
grep -q '^pre-rules:' "$_got" && fail 'pre-rules: 这个键不能留在运行时配置里（meow 不认识）'
grep -q 'SUB-RULE,cn-direct' "$_plugin/config" || fail 'pre-rules: 我们自己的 config 被改了'
# 再渲染一次：meow 保存后 rules 第一行就是它，不能再叠一条
run_meow mode >/dev/null
[ "$(grep -c 'SUB-RULE,cn-direct' "$_got")" = 1 ] || fail 'pre-rules: 渲染了两遍'

# ---- 能力 hook import：只取上传配置里的 proxies / proxy-groups / rules ----
# 面板「订阅管理」里的「导入 config.yaml」走这条路：旧配置里的别的键一概不要，订阅列表
# 也保持原样；合出来的配置 meow 不认就退回原来那份。
fixture "$WORK/import"
mkdir -p "$_plugin/data"
cat > "$_plugin/data/config.yaml" <<'RT'
mixed-port: 7890
proxies:
- name: current-node
  type: direct
rules:
- MATCH,DIRECT
subscriptions:
- name: mj
  url: https://example.com/sub
RT
cat > "$WORK/import-old.yaml" <<'OLD'
mixed-port: 1111
secret: from-old
dns:
  listen: "[::]:5353"
proxies:
- name: old-node
  type: direct
proxy-groups:
- name: PROXY
  type: select
  proxies:
  - old-node
rules:
- MATCH,PROXY
OLD
cp "$_plugin/config" "$WORK/import.own"
_reply=$({ printf '{"yaml":"'; json_yaml "$WORK/import-old.yaml"; printf '"}'; } |
    SVCD_PLUGIN_DIR="$_plugin" sh "$_bin/meow.sh" hook import 2>&1)
case "$_reply" in
*'"ok":true'*) ;;
*) fail "import: 导入失败（$_reply）" ;;
esac
grep -q 'old-node' "$_plugin/data/config.yaml" || fail 'import: 旧配置的节点没进来'
grep -q 'url: https://example.com/sub' "$_plugin/data/config.yaml" || fail 'import: 订阅列表被弄丢了'
grep -q 'from-old' "$_plugin/data/config.yaml" && fail 'import: 旧配置里别的键也进来了'
grep -q '1111' "$_plugin/data/config.yaml" && fail 'import: 旧配置的端口也进来了'
cmp -s "$WORK/import.own" "$_plugin/config" || fail 'import: 我们自己的 config 被改了'

# meow 不认合出来的配置（伪 meow 见到 broken-node 就报错）：要退回原来那份
cp "$_plugin/data/config.yaml" "$WORK/import.runtime"
cat > "$WORK/import-bad.yaml" <<'BAD'
proxies:
- name: broken-node
  type: direct
rules:
- MATCH,DIRECT
BAD
_reply=$({ printf '{"yaml":"'; json_yaml "$WORK/import-bad.yaml"; printf '"}'; } |
    SVCD_PLUGIN_DIR="$_plugin" sh "$_bin/meow.sh" hook import 2>&1)
case "$_reply" in
*'"ok":false'*) ;;
*) fail "import: 坏配置居然成功了（$_reply）" ;;
esac
cmp -s "$WORK/import.runtime" "$_plugin/data/config.yaml" || fail 'import: 失败之后没退回原样'

# 大文件走宿主的上传：arguments 里给的是 {"yaml": {"$blob": id, "path": "…"}}，
# 内容要按 path 读，不能当成字符串。 
cat > "$WORK/import-blob.yaml" <<'BLB'
proxies:
- name: blob-node
  type: direct
rules:
- MATCH,DIRECT
BLB
_reply=$(printf '{"yaml":{"$blob":"sha256:abc","path":"%s","size":1}}' "$WORK/import-blob.yaml" |
    SVCD_PLUGIN_DIR="$_plugin" sh "$_bin/meow.sh" hook import 2>&1)
case "$_reply" in
*'"ok":true'*) ;;
*) fail "import: blob 形式导入失败（$_reply）" ;;
esac
grep -q 'blob-node' "$_plugin/data/config.yaml" || fail 'import: blob 里的节点没进来'

# 上传的东西里一块都没有：直接报错，别把运行时配置清空
_reply=$({ printf '{"yaml":"'; printf 'mixed-port: 7890\\nsecret: x'; printf '"}'; } |
    SVCD_PLUGIN_DIR="$_plugin" sh "$_bin/meow.sh" hook import 2>&1)
case "$_reply" in
*'"ok":false'*) ;;
*) fail "import: 空配置居然成功了（$_reply）" ;;
esac

# 订阅被删干净：meow 写的是空列表，那是「确实没有节点了」，不能把 config 里旧的搬回来。
fixture "$WORK/runtime-empty"
mkdir -p "$_plugin/data"
printf 'mixed-port: 7890\nproxies:\n- name: own-node\n  type: direct\nrules:\n- MATCH,DIRECT\n' > "$_plugin/config"
printf 'mixed-port: 7890\nproxies: []\nproxy-groups: []\nrules: []\nsubscriptions: []\n' > "$_plugin/data/config.yaml"
run_meow mode >/dev/null
grep -q 'own-node' "$_plugin/data/config.yaml" && fail 'runtime-empty: 订阅删了又把旧节点搬回来了'
grep -qx 'rules: \[\]' "$_plugin/data/config.yaml" || fail 'runtime-empty: rules 没跟着订阅清空'

# meow 对「没设过」的段写成 null：那不算订阅内容，config 里自己写的那份照用。
fixture "$WORK/runtime-null"
mkdir -p "$_plugin/data"
printf 'mixed-port: 7890\nproxies:\n- name: own-node\n  type: direct\n' > "$_plugin/config"
printf 'mixed-port: 7890\nproxies: null\nrules: null\nsubscriptions: null\n' > "$_plugin/data/config.yaml"
run_meow mode >/dev/null
grep -q 'own-node' "$_plugin/data/config.yaml" || fail 'runtime-null: proxies 是 null 时该用 config 里那份'

# ---- 迁移：1.2/1.3 的 meow.yaml 搬回 config，旧开关搬进 state ----
fixture "$WORK/migrate"
meow_config > "$_plugin/meow.yaml"
cat > "$_plugin/config" <<'OLD'
# meow 插件的设置：meow 不读这个文件，也不会改它。
proxy-mode: off
mixed-port: 7890
tproxy-port: 7893
routing-mark: 9527
lan-interface: br-lan
dns-port: 1053
OLD
run_meow mode >/dev/null
[ -f "$_plugin/meow.yaml" ] && fail 'migrate: meow.yaml 没搬走'
grep -q 'node-1' "$_plugin/config" || fail 'migrate: 订阅没搬进 config'
grep -qx 'proxy-mode: off' "$_plugin/state" || fail 'migrate: 旧开关没搬进 state'
grep -qx 'lan-interface: br-lan' "$_plugin/state" || fail 'migrate: lan-interface 没搬进 state'
grep -qx 'proxy-mode:.*' "$_plugin/config" && fail 'migrate: config 里还留着我们的键'

# ---- 迁移：更老的布局（开关和订阅写在一起）——把我们的键摘出去 ----
fixture "$WORK/migrate-old"
meow_config | sed -e 's/^mixed-port: 7891/mixed-port: 7891\nproxy-mode: pc\nlan-interface: br-wan/' > "$_plugin/config"
run_meow mode >/dev/null
grep -qx 'proxy-mode:.*' "$_plugin/config" && fail 'migrate-old: proxy-mode 还留在 config 里'
grep -qx 'lan-interface:.*' "$_plugin/config" && fail 'migrate-old: lan-interface 还留在 config 里'
grep -qx 'lan-interface: br-wan' "$_plugin/state" || fail 'migrate-old: lan-interface 没搬进 state'

# ---- 能力钩子：页面调 mode 读状态、切代理类型 ----
# 钩子就是一次普通执行（#342）：arguments 从 stdin 进，stdout 就是这次调用的结果。
# 这一半只用 shell，两个平台都跑。
fixture "$WORK/hook"
MEOW_SH="$_plugin/1.3.0/payload/bin/meow.sh"
hook_mode() {
    printf '%s\n' "$1" | SVCD_PLUGIN_DIR="$_plugin" sh "$MEOW_SH" hook mode
}

# 刚装好（还没写过 state）第一次读就该是缺省的 off。
if ! hook_mode '{}' > "$WORK/hook-read.out" 2> "$WORK/hook-read.err"; then
    fail "hook: 读状态退出非零（$(cat "$WORK/hook-read.err")）"
fi
grep -qF '"mode":"off"' "$WORK/hook-read.out" ||
    fail "hook: 读状态没回缺省的 off（$(cat "$WORK/hook-read.out")）"

# 写：只落 state。进程没在跑就不用重启——下一次 start 会按新形态准备。
if ! hook_mode '{"mode":"tun"}' > "$WORK/hook-set.out" 2> "$WORK/hook-set.err"; then
    fail "hook: 切代理类型退出非零（$(cat "$WORK/hook-set.err")）"
fi
grep -qF '"restart":false' "$WORK/hook-set.out" || fail 'hook: 没在跑的时候不该要重启'
[ "$(state_of)" = pc ] || fail 'hook: 切完没落到 state'

# 参数不认识就报错退出，state 一个字都不许动。
if hook_mode '{"mode":"bogus"}' >/dev/null 2>&1; then
    fail 'hook: 非法代理类型没被拒'
fi
grep -qx 'proxy-mode: pc' "$_plugin/state" || fail 'hook: 被拒的调用改动了 state'

# ---- prepare：每次 spawn 之前把配置按形态准备好 ----
# 没有看护循环了，宿主在 spawn exec 之前跑一次 lifecycle.start（meow.sh prepare）。
fixture "$WORK/prepare"
MEOW_SH="$_plugin/1.3.0/payload/bin/meow.sh"
if ! SVCD_PLUGIN_DIR="$_plugin" sh "$MEOW_SH" prepare > "$WORK/prepare.out" 2> "$WORK/prepare.err"; then
    fail "prepare: 缺省形态就退出了（$(cat "$WORK/prepare.err")）"
fi
[ "$(state_of)" = off ] || fail 'prepare: 缺省没落成 off'
grep -qx 'tproxy-port:.*' "$_plugin/config" && fail 'prepare: off 形态不该有 tproxy-port'

# 页面上切到 tun 之后，下一次 prepare 就该按 pc 写受管键（Linux 有 nft 时是
# tproxy-port + routing-mark；只有 iptables 时是 listeners 里的 tproxy-pc）。
hook_mode '{"mode":"tun"}' >/dev/null 2>&1
SVCD_PLUGIN_DIR="$_plugin" sh "$MEOW_SH" prepare > "$WORK/prepare-pc.out" 2> "$WORK/prepare-pc.err" ||
    fail "prepare: pc 形态没准备好（$(cat "$WORK/prepare-pc.err")）"
grep -qx 'tproxy-port: 7893' "$_plugin/config" || fail 'prepare: pc 形态的 tproxy-port 没写进去'
grep -qx 'routing-mark: 9527' "$_plugin/config" || fail 'prepare: pc 形态的 routing-mark 没写进去'

# 选中的形态在这台机器上起不来：降成 off 继续，别让插件起不来（页面就打不开了）。
fixture "$WORK/prepare-fallback"
MEOW_SH="$_plugin/1.3.0/payload/bin/meow.sh"
mkdir -p "$_plugin/data"
: > "$_plugin/data/fail-pc"
printf 'proxy-mode: pc\n' > "$_plugin/state"
if ! SVCD_PLUGIN_DIR="$_plugin" sh "$MEOW_SH" prepare > "$WORK/pf.out" 2> "$WORK/pf.err"; then
    fail "prepare: pc 起不来时该降成 off 而不是失败（$(cat "$WORK/pf.err")）"
fi
grep -q '降成 off' "$WORK/pf.err" || fail "prepare: 降级没写进日志（$(cat "$WORK/pf.err")）"
[ "$(state_of)" = off ] || fail "prepare: state 没降成 off（$(state_of)）"
grep -qx 'tproxy-port:.*' "$_plugin/config" && fail 'prepare: 降成 off 之后 tproxy-port 还在'

# ---- stop：按「为什么结束」决定要不要降级 ----
# 秒退的崩溃说明这个形态在这台机器上起不来，降成 off 让插件至少能起；
# 用户切形态走的是 restart（停止原因是 stop），不许把它当成崩溃。
fixture "$WORK/stop-crash"
MEOW_SH="$_plugin/1.3.0/payload/bin/meow.sh"
mkdir -p "$_plugin/data"
printf 'proxy-mode: pc\n' > "$_plugin/state"
printf '%s\n' "$(($(date +%s) - 2))" > "$_plugin/data/meow.started"
SVCD_PLUGIN_DIR="$_plugin" SVCD_STOP_REASON=crash sh "$MEOW_SH" stop >/dev/null 2>&1 ||
    fail 'stop: 退出非零'
[ "$(state_of)" = off ] || fail 'stop: 秒退的崩溃没降成 off'
[ -f "$_plugin/data/meow.started" ] && fail 'stop: 没清掉启动时间戳'

fixture "$WORK/stop-switch"
MEOW_SH="$_plugin/1.3.0/payload/bin/meow.sh"
mkdir -p "$_plugin/data"
printf 'proxy-mode: pc\n' > "$_plugin/state"
printf '%s\n' "$(($(date +%s) - 2))" > "$_plugin/data/meow.started"
SVCD_PLUGIN_DIR="$_plugin" SVCD_STOP_REASON=stop sh "$MEOW_SH" stop >/dev/null 2>&1 ||
    fail 'stop: 退出非零'
[ "$(state_of)" = pc ] || fail 'stop: 切形态被当成崩溃降级了'

# ---- 一个进程：run 把 shell exec 掉，跑的是渲染出来的 data/config.yaml ----
# 只在 Linux 上跑：认进程靠 /proc/<pid>/cmdline。
if [ "$(uname -s)" != Linux ]; then
    echo "skip: exec 的验证只在 Linux 上跑（当前 $(uname -s)）" >&2
else
fixture "$WORK/exec"
MEOW_SH="$_plugin/1.3.0/payload/bin/meow.sh"
# 宿主先跑 lifecycle.start（prepare），再 spawn exec（run）。
SVCD_PLUGIN_DIR="$_plugin" sh "$MEOW_SH" prepare > "$WORK/exec.prepare" 2>&1 ||
    fail "exec: prepare 退出非零（$(cat "$WORK/exec.prepare")）"
SVCD_PLUGIN_DIR="$_plugin" sh "$MEOW_SH" run > "$WORK/exec.out" 2> "$WORK/exec.err" &
RUNNER=$!
n=0
while [ "$n" -lt 50 ] && [ ! -s "$_plugin/data/meow.pid" ]; do
    sleep 0.1
    n=$((n + 1))
done
PID=$(cat "$_plugin/data/meow.pid" 2>/dev/null || true)
[ -n "$PID" ] || fail "exec: 没写 pidfile（$(cat "$WORK/exec.err")）"
# exec 换掉了 shell：pid 没变，但过一会儿命令行里只剩 meow 本体，没有 meow.sh。
n=0
while [ "$n" -lt 50 ] && grep -q 'meow\.sh' "/proc/$PID/cmdline" 2>/dev/null; do
    sleep 0.1
    n=$((n + 1))
done
if grep -q 'meow\.sh' "/proc/$PID/cmdline" 2>/dev/null; then
    fail 'exec: 命令行里还是 meow.sh，shell 没被 exec 掉'
fi
grep -qF "$_bin/meow" "/proc/$PID/cmdline" 2>/dev/null ||
    fail "exec: 命令行里没有 meow 本体（$(tr '\0' ' ' < "/proc/$PID/cmdline")）"
# -f 指的是运行时那份，不是我们自己的 config（/proc 里的参数用 NUL 分隔，先换成空格）。
_cmdline=$(tr '\0' ' ' < "/proc/$PID/cmdline" 2>/dev/null || true)
case "$_cmdline" in
    *"-f $_plugin/data/config.yaml"*) ;;
    *) fail "exec: -f 没指到 data/config.yaml（$_cmdline）" ;;
esac
kill -TERM "$PID" 2>/dev/null || true
wait "$RUNNER" 2>/dev/null || true

# 进程活着的时候切形态，钩子要回 restart:true（页面据此调宿主的 restart）。
fixture "$WORK/exec-mode"
MEOW_SH="$_plugin/1.3.0/payload/bin/meow.sh"
SVCD_PLUGIN_DIR="$_plugin" sh "$MEOW_SH" prepare >/dev/null 2>&1 || fail 'exec-mode: prepare 失败'
SVCD_PLUGIN_DIR="$_plugin" sh "$MEOW_SH" run >/dev/null 2>&1 &
RUNNER=$!
n=0
while [ "$n" -lt 50 ] && [ ! -s "$_plugin/data/meow.pid" ]; do
    sleep 0.1
    n=$((n + 1))
done
hook_mode '{"mode":"tun"}' > "$WORK/exec-mode.out" 2>&1 || fail 'exec-mode: 钩子失败'
grep -qF '"restart":true' "$WORK/exec-mode.out" ||
    fail "exec-mode: 进程在跑却说不用重启（$(cat "$WORK/exec-mode.out")）"
kill "$(cat "$_plugin/data/meow.pid")" 2>/dev/null || true
wait "$RUNNER" 2>/dev/null || true
fi

# ---- 包里的 YACD 外壳：service worker 把它预缓存住了，改了文件就得改 revision ----
# sw.js 用 navigate 回退把 /ui/ 的导航交给预缓存的 index.html；revision 不变，老用户
# 浏览器里永远是旧外壳——比如那份没有 theme-bridge.js，顶部栏就不会跟着面板主题变。
yacd="$REPO/plugins/meow/package/payload/yacd"
revision=$(grep -o '"revision":"[0-9a-f]*","url":"index.html"' "$yacd/sw.js" | head -n 1 |
    sed -e 's/.*"revision":"\([0-9a-f]*\)".*/\1/')
[ -n "$revision" ] || fail 'yacd: sw.js 里找不到预缓存的 index.html'
if command -v md5sum >/dev/null 2>&1; then
    actual=$(md5sum "$yacd/index.html" | cut -d' ' -f1)
else
    actual=$(md5 -q "$yacd/index.html")   # macOS
fi
[ "$revision" = "$actual" ] ||
    fail "yacd: index.html 改过了，sw.js 的 revision 还是 $revision（应该是 $actual）"

echo "meow config layer: ok"
