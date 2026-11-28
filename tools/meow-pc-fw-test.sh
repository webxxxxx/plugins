#!/bin/sh
# meow-pc-fw.sh 的命令构造测试：不碰真实 iptables，只断言它把该放行的地址
# 放在 REDIRECT 之前、up/down 可重复执行。
set -eu

REPO=$(CDPATH= cd -- "${1:-$(dirname -- "$0")/..}" && pwd)
SCRIPT="$REPO/plugins/meow/platforms/meow-pc-fw.sh"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/meow-pc-fw-test.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

fail() {
    echo "FAIL: $*" >&2
    trap - EXIT
    rm -rf "$WORK"
    exit 1
}

BIN="$WORK/bin"
mkdir -p "$BIN"
cat > "$BIN/iptables" <<'FAKE'
#!/bin/sh
echo "$*" >> "$IPT_LOG"
case " $* " in
    *' -D '*|*' --delete '*) exit 1 ;;
esac
exit 0
FAKE
chmod +x "$BIN/iptables"
export IPT_LOG="$WORK/iptables.log"
export PATH="$BIN:$PATH"

run() {
    sh "$SCRIPT" "$@" 2>"$WORK/stderr"
}

: > "$IPT_LOG"
run up --port 7893 --mark 9527 --bypass 203.0.113.7 --bypass 198.51.100.9 ||
    fail "up 失败：$(cat "$WORK/stderr")"

grep -q -- '-N MEOW_PC' "$IPT_LOG" || fail 'up 没有建链'
grep -q -- '-A MEOW_PC -m mark --mark 9527 -j RETURN' "$IPT_LOG" ||
    fail 'up 没有放行 routing-mark'
grep -q -- '-A MEOW_PC -d 127.0.0.0/8 -j RETURN' "$IPT_LOG" ||
    fail 'up 没有放行回环'
grep -q -- '-A MEOW_PC -d 203.0.113.7 -j RETURN' "$IPT_LOG" ||
    fail 'up 没有放行上游代理 203.0.113.7'
grep -q -- '-A MEOW_PC -d 198.51.100.9 -j RETURN' "$IPT_LOG" ||
    fail 'up 没有放行上游代理 198.51.100.9'
grep -q -- '-A MEOW_PC -p tcp -j REDIRECT --to-ports 7893' "$IPT_LOG" ||
    fail 'up 没有写 REDIRECT'
grep -q -- '-I OUTPUT 1 -j MEOW_PC' "$IPT_LOG" ||
    fail 'up 没有把链挂到 OUTPUT'

# 放行规则必须排在 REDIRECT 之前；否则 marked / 上游连接会被重新抓回 tproxy。
awk '
    /-A MEOW_PC -p tcp -j REDIRECT/ { redir = NR }
    /-A MEOW_PC -m mark --mark 9527 -j RETURN/ { mark = NR }
    /-A MEOW_PC -d 203.0.113.7 -j RETURN/ { bypass = NR }
    END {
        if (!redir || !mark || !bypass) exit 1
        if (!(mark < redir && bypass < redir)) exit 1
    }
' "$IPT_LOG" || fail '放行规则不在 REDIRECT 之前'

run check || fail 'check 应该成功'
run status >"$WORK/status" || fail 'status 应该成功'
grep -q 'MEOW_PC is hooked into OUTPUT' "$WORK/status" ||
    fail 'status 没报 hooked'

: > "$IPT_LOG"
run down || fail 'down 失败'
grep -q -- '-F MEOW_PC' "$IPT_LOG" || fail 'down 没有清链'
grep -q -- '-X MEOW_PC' "$IPT_LOG" || fail 'down 没有删链'
run down || fail 'down 第二次应该也成功'

if run up --port 0 >/dev/null 2>&1; then
    fail '非法端口应该被拒'
fi
if run up --mark nope >/dev/null 2>&1; then
    fail '非法 mark 应该被拒'
fi

# iptables 不存在时 down 应该静默成功（卸载/换机器时的清理路径）。
EMPTY="$WORK/empty"
mkdir -p "$EMPTY"
if ! PATH="$EMPTY:/usr/bin:/bin" sh "$SCRIPT" down >/dev/null 2>&1; then
    fail '没有 iptables 时 down 不应失败'
fi

echo "meow-pc-fw: ok"
