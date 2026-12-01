#!/bin/sh
# #39: 切回 pc / off 时，dns.listen 只把地址收回 127.0.0.1，端口必须原样保留。
# 直接从 platforms/meow.sh 里抽生产函数体来跑，避免测试和实现各写一份。
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SCRIPT="$HERE/../platforms/meow.sh"
TMP=${TMPDIR:-/tmp}/meow-dns-$$.yaml
CONFIG=$TMP
PIDFILE="$HERE/no-such-meow.pid"
trap 'rm -f "$TMP"' EXIT

extract() {
    awk -v fn="$1" '
        $0 ~ ("^" fn "\\(\\) \\{") { copying = 1 }
        copying { print }
        copying && /^}$/ { exit }
    ' "$SCRIPT"
}

eval "$(extract dns_listen)"
eval "$(extract set_block_key)"
eval "$(extract dns_port_free)"
remove_tproxy_listener() { :; }
eval "$(extract clear_router_leftovers)"

# 默认没有占用；需要模拟占用时由用例覆盖这个函数。
ss() { :; }

check() {
    printf '%s\n' "$1" > "$TMP"
    clear_router_leftovers
    got=$(dns_listen)
    if [ "$got" != "$2" ]; then
        echo "FAIL: $3: got '$got', want '$2'" >&2
        exit 1
    fi
}

check 'dns:
  listen: 0.0.0.0:5354
' '127.0.0.1 5354' "an explicit port is preserved when switching off router shape"

check 'dns:
  listen: "[::]:1053"
' '127.0.0.1 1053' "the IPv6 wildcard is clamped but keeps its port"

check 'dns:
  listen: 127.0.0.1:5353
' '127.0.0.1 5353' "a loopback listener is left alone"

check 'dns:
  enable: true
' '' "no listener means nothing is rewritten"

# 老版本留下的 127.0.0.1:5353 在桌面上一开就撞 avahi；被占用时迁到模板端口 1053。
ss() { echo 'UNCONN 0 0 0.0.0.0:5353 0.0.0.0:*'; }
check 'dns:
  listen: 0.0.0.0:5353
' '127.0.0.1 1053' "a busy 5353 is migrated to the template port"

# 其它端口被占用时不能静默改写，要报错让用户换端口。
ss() { echo 'UNCONN 0 0 0.0.0.0:5354 0.0.0.0:*'; }
printf 'dns:\n  listen: 0.0.0.0:5354\n' > "$TMP"
if clear_router_leftovers 2>/dev/null; then
    echo "FAIL: a busy custom port must fail instead of being accepted" >&2
    exit 1
fi
[ "$(dns_listen)" = "127.0.0.1 5354" ] || {
    echo "FAIL: a busy custom port must keep its port" >&2
    exit 1
}
ss() { :; }

echo "ok: dns.listen keeps its port when leaving router shape"
