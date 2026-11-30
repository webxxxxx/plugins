#!/bin/sh
# macOS 平台层的回归测试：在 Linux/macOS 上都能跑。
#
# 办法是把 uname / ifconfig / route / sysctl / iptables 换成假命令（先挂到
# PATH 前面），再 source 真正的 wireguard-lib.sh，断言它调的是 macOS 那一套
# 命令、参数也对。macOS 的 CI runner 只负责编包，跑不到这些分支；这条测试
# 让「shell 里的 macOS 分支」至少每次提交都真的执行一遍。
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
TMP=$(mktemp -d "${TMPDIR:-/tmp}/wg-darwin.XXXXXX")
cleanup() {
    [ -f "$TMP/plugin/data/gotatun.pid" ] && kill "$(cat "$TMP/plugin/data/gotatun.pid")" 2>/dev/null || true
    rm -rf "$TMP"
}
trap cleanup EXIT INT TERM

CALLS="$TMP/calls"
: > "$CALLS"
PLUGIN="$TMP/plugin"
mkdir -p "$TMP/bin" "$TMP/run" "$PLUGIN/payload/bin" "$PLUGIN/payload/lib" "$PLUGIN/data"
cp -f "$ROOT/package/payload/lib/wireguard-lib.sh" "$PLUGIN/payload/lib/wireguard-lib.sh"
cp -f "$ROOT/package/payload/bin/wireguard.sh" "$PLUGIN/payload/bin/wireguard.sh"
# 库里会重置 PATH（固件上那是防御性的）。把假命令目录塞回去，只改测试副本。
sed -i "s|^PATH=/etc/sr/bin.*|PATH=$TMP/bin:/sbin:/usr/sbin:/bin:/usr/bin|" \
    "$PLUGIN/payload/lib/wireguard-lib.sh"

t_fail() {
    echo "FAIL: $*" >&2
    echo "--- 已调用：" >&2
    cat "$CALLS" >&2
    exit 1
}
t_ok() { printf 'ok %s\n' "$*"; }

# ---- 假命令 --------------------------------------------------------------

cat > "$TMP/bin/uname" <<'EOF'
#!/bin/sh
case "${1:-}" in
-m) echo arm64 ;;
*) echo Darwin ;;
esac
EOF

cat > "$TMP/bin/ifconfig" <<'EOF'
#!/bin/sh
echo "ifconfig $*" >> "$CALLS"
case "$1" in
en0)
    echo "en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500"
    echo "	inet 192.168.1.2 netmask 0xffffff00 broadcast 192.168.1.255"
    ;;
utun7) echo "utun7: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1420" ;;
*) exit 1 ;;
esac
EOF

cat > "$TMP/bin/route" <<'EOF'
#!/bin/sh
echo "route $*" >> "$CALLS"
case "$*" in
"-n get default")
    echo "   route to: default"
    echo "destination: default"
    echo "  interface: en0"
    ;;
esac
exit 0
EOF

cat > "$TMP/bin/sysctl" <<'EOF'
#!/bin/sh
echo "sysctl $*" >> "$CALLS"
exit 0
EOF

# macOS 上不该出现 iptables；一旦被调用就记下来，断言时能看见。
cat > "$TMP/bin/iptables" <<'EOF'
#!/bin/sh
echo "iptables $*" >> "$CALLS"
exit 1
EOF

# gotatun 的替身：把 --tun-name-file 写出来，并在 WG_RUN_DIR 里造一个 socket 文件。
cat > "$PLUGIN/payload/bin/gotatun" <<'EOF'
#!/bin/sh
echo "gotatun $*" >> "$CALLS"
name_file=
prev=
for arg in "$@"; do
    if [ "$prev" = "--tun-name-file" ]; then name_file=$arg; fi
    prev=$arg
done
[ -n "$name_file" ] && printf 'utun7' > "$name_file"
# -S 要的是真 socket：用 python 绑一个 unix socket 再关掉，文件留在原地。
python3 -c 'import socket,sys; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.close()' \
    "$WG_RUN_DIR/utun7.sock" 2>/dev/null || : > "$WG_RUN_DIR/utun7.sock"
sleep 30
EOF
chmod 755 "$PLUGIN/payload/bin/gotatun"

cat > "$PLUGIN/payload/bin/wg-tool" <<'EOF'
#!/bin/sh
echo "wg-tool $*" >> "$CALLS"
case "$1" in
genkey) echo "c2VydmVyLXByaXZhdGUta2V5LTMyLWJ5dGVzLWJhc2U2NA==" ;;
pubkey) cat >/dev/null; echo "c2VydmVyLXB1YmxpYy1rZXktMzItYnl0ZXMtYmFzZTY0" ;;
show) ;;
set) ;;
*) exit 0 ;;
esac
EOF
chmod 755 "$PLUGIN/payload/bin/wg-tool"
for f in "$TMP/bin"/*; do chmod 755 "$f"; done

# ---- 加载被测库 ----------------------------------------------------------

export PATH
export CALLS WG_RUN_DIR="$TMP/run"
# 平台探测发生在库的 PATH 重置之前，假 uname 要先挂在最前面。
PATH="$TMP/bin:$PATH"
export PATH
export SVCD_PLUGIN_DIR="$PLUGIN"
HERE="$PLUGIN/payload/bin"
export HERE
# shellcheck disable=SC1091
. "$PLUGIN/payload/lib/wireguard-lib.sh"

[ "$WG_PLATFORM" = darwin ] || t_fail "WG_PLATFORM=$WG_PLATFORM，应该是 darwin（假 uname 没生效？）"
t_ok "WG_PLATFORM=darwin"

# ---- 接口探针 ------------------------------------------------------------

iface_exists utun7 || t_fail "ifconfig utun7 应该成功，但 iface_exists 报了 false"
t_ok "iface_exists utun7"
iface_exists wg0 && t_fail "ifconfig wg0 应该失败，但 iface_exists 报了 true"
t_ok "iface_exists wg0 = false"

iface_is_up utun7 || t_fail "utun7 的 flags 里有 UP，iface_is_up 应该为真"
t_ok "iface_is_up utun7"

# ---- 配置接口 ------------------------------------------------------------

iface_set_mtu utun7 1420 || t_fail "iface_set_mtu 失败"
grep -qxF "ifconfig utun7 mtu 1420" "$CALLS" || t_fail "没有调用 ifconfig utun7 mtu 1420"

iface_addr_add utun7 10.99.0.1 24 || t_fail "iface_addr_add 失败"
grep -qxF "ifconfig utun7 inet 10.99.0.1 10.99.0.1 netmask 255.255.255.255" "$CALLS" ||
    t_fail "utun 应该按点对点写法配地址"
t_ok "iface_set_mtu / iface_addr_add"

iface_bring_up utun7 || t_fail "iface_bring_up 失败"
grep -qxF "ifconfig utun7 up" "$CALLS" || t_fail "没有调用 ifconfig utun7 up"

# utun 归 gotatun 所有：stop 时不删接口，也不该碰 ip。
iface_delete utun7 || t_fail "iface_delete 在 macOS 上应该是空操作"
if grep -q '^ip ' "$CALLS"; then t_fail "macOS 分支不该调用 ip"; fi
t_ok "iface_delete 是空操作"

# ---- 路由 / 转发 ---------------------------------------------------------

route_add_net 10.99.0.0/24 || t_fail "route_add_net 失败"
grep -qF "route -n add -net 10.99.0.0/24 -interface" "$CALLS" ||
    t_fail "没有按网段加 route"

forward_on || t_fail "forward_on 失败"
grep -qF "sysctl -w net.inet.ip.forwarding=1" "$CALLS" || t_fail "没有打开 ip forwarding"
t_ok "route_add_net / forward_on"

# ---- LAN 口解析 ----------------------------------------------------------

WG_LAN_IF=auto
resolve_lan_if || t_fail "resolve_lan_if 失败"
[ "$WG_LAN_IF" = en0 ] || t_fail "WG_LAN_IF=$WG_LAN_IF，应该取默认路由接口 en0"
t_ok "resolve_lan_if -> en0"

# ---- gotatun 的 utun 命名 ------------------------------------------------

start_gotatun || t_fail "start_gotatun 失败"
[ "$WG_IF" = utun7 ] || t_fail "WG_IF=$WG_IF，应该回填成 utun7"
[ "$WG_SOCK" = "$TMP/run/utun7.sock" ] || t_fail "WG_SOCK=$WG_SOCK，没跟着接口名走"
[ -S "$WG_SOCK" ] || t_fail "UAPI socket 不在 $WG_SOCK"
grep -qF -- "--tun-name-file $PLUGIN/data/utun.name utun" "$CALLS" ||
    t_fail "macOS 上应该传 utun + --tun-name-file"
t_ok "start_gotatun -> utun7（UAPI 跟着名字走）"

stop_gotatun || t_fail "stop_gotatun 失败"
[ -f "$TMP/plugin/data/gotatun.pid" ] && t_fail "stop 之后 pidfile 还在"
t_ok "stop_gotatun 清掉 pidfile / tun.name"

# ---- 不该出现的命令 ------------------------------------------------------

if grep -q '^iptables ' "$CALLS"; then t_fail "macOS 分支调了 iptables"; fi
t_ok "没有 iptables"

# ---- 生命周期：up / status / down ---------------------------------------
#
# 直接跑真正的 wireguard.sh，用假命令看它在 macOS 上走的路径：不建接口、
# mtu/地址走 ifconfig、网段走 route、不碰 iptables、status 认得 utun。

: > "$CALLS"
sh "$PLUGIN/payload/bin/wireguard.sh" up > "$TMP/up.log" 2>&1 ||
    t_fail "wireguard.sh up 失败：$(cat "$TMP/up.log")"
grep -qF "ifconfig utun7 mtu 1420" "$CALLS" || t_fail "up 没设 mtu"
grep -qF "ifconfig utun7 inet 10.99.0.1 10.99.0.1 netmask 255.255.255.255" "$CALLS" ||
    t_fail "up 没配隧道地址"
grep -qF "route -n add -net 10.99.0.0/24 -interface utun7" "$CALLS" ||
    t_fail "up 没加隧道网段路由"
grep -qF "sysctl -w net.inet.ip.forwarding=1" "$CALLS" || t_fail "up 没打开转发"
if grep -q '^iptables ' "$CALLS"; then t_fail "up 在 macOS 上调了 iptables"; fi
if grep -q '^ip ' "$CALLS"; then t_fail "up 在 macOS 上调了 ip"; fi
t_ok "wireguard.sh up（ifconfig / route / 无 iptables）"

out=$(sh "$PLUGIN/payload/bin/wireguard.sh" status 2>/dev/null) || t_fail "status 失败"
printf '%s' "$out" | grep -q '"running":true' || t_fail "status 没认出 utun7 在跑：$out"
printf '%s' "$out" | grep -q '"impl":"userspace"' || t_fail "status 的后端不对：$out"
t_ok "wireguard.sh status -> running=true, userspace"

sh "$PLUGIN/payload/bin/wireguard.sh" down > "$TMP/down.log" 2>&1 ||
    t_fail "wireguard.sh down 失败：$(cat "$TMP/down.log")"
grep -qF "route -n delete -net 10.99.0.0/24 -interface utun7" "$CALLS" ||
    t_fail "down 没删隧道网段路由"
if grep -q '^ip link del' "$CALLS"; then t_fail "down 在 macOS 上删了接口（utun 归 gotatun）"; fi
t_ok "wireguard.sh down"

echo "darwin-platform: 全部通过"
