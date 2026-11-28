#!/bin/sh
# meow-pc-fw.sh — 本机形态（proxy-mode: pc）的 iptables nat OUTPUT 规则：up | down | check | status
#
# 给没有 nft 的内核用：meow 只监听 127.0.0.1:<tproxy-port>（listeners 里的
# tproxy-pc、firewall: false），本脚本把本机 TCP 重定向进去。规则和 meow 内置的
# nft output 链一一对应：
#   1. routing-mark 放行 meow 自己的 DIRECT 出向，避免回环；
#   2. 127.0.0.0/8 放行；
#   3. 上游代理 IP 放行（由 meow.sh 从订阅里解析后通过 --bypass 传进来）；
#   4. 其余 TCP 全部 REDIRECT 到 tproxy 端口。
#
# 用法：meow-pc-fw.sh up|down|check|status
#          [--port 7893] [--mark 9527] [--bypass IP]...
set -u

CHAIN=MEOW_PC
PORT=7893
MARK=9527
BYPASS=''

log() { echo "[meow-pc-fw] $*" >&2; }
die() { echo "meow-pc-fw: $*" >&2; exit 1; }

is_port() {
    case "${1:-}" in
        ''|*[!0-9]*) return 1 ;;
    esac
    [ "$1" -ge 1 ] && [ "$1" -le 65535 ]
}

# iptables 的 -w 不是所有版本都有（BusyBox / 老 iptables 会直接报 unknown option）。
# 先探测，能用就带上，避免和系统里别的防火墙工具抢 xtables 锁。
init_ipt() {
    command -v iptables >/dev/null 2>&1 || return 1
    if iptables -w 5 -t nat -L OUTPUT -n >/dev/null 2>&1; then
        IPT='iptables -w 5 -t nat'
    elif iptables -t nat -L OUTPUT -n >/dev/null 2>&1; then
        IPT='iptables -t nat'
    else
        return 1
    fi
    return 0
}

die_ipt() {
    die "iptables nat 不可用（需要 root，且内核启用了 iptable_nat）"
}

# 摘掉 OUTPUT 里所有跳到本链的规则。按 -D 回放，重复执行也安全。
# 上限只是防御某些 BusyBox iptables 在规则不存在时也返回 0：正常只有一条跳转。
detach() {
    _n=0
    while [ "$_n" -lt 32 ] && $IPT -D OUTPUT -j "$CHAIN" 2>/dev/null; do
        _n=$((_n + 1))
    done
}

up() {
    init_ipt || die_ipt
    is_port "$PORT" || die "bad --port '$PORT'"
    case "${MARK:-}" in
        ''|*[!0-9]*) die "bad --mark '$MARK'" ;;
    esac

    # 先建链再填：任何一步失败都不会留下半套已挂到 OUTPUT 的规则。
    $IPT -N "$CHAIN" 2>/dev/null || true
    $IPT -F "$CHAIN" || die "cannot flush chain $CHAIN"

    $IPT -A "$CHAIN" -m mark --mark "$MARK" -j RETURN ||
        die "mark bypass rule failed"

    # 本机回环不能被劫持：DNS / 面板 / mixed-port 都走这里。
    $IPT -A "$CHAIN" -d 127.0.0.0/8 -j RETURN ||
        die "loopback bypass rule failed"

    # 上游代理服务器必须放行，否则 meow 自己连代理也会被重新抓回 tproxy。
    # IP 已经由 meow.sh 解析、去重；这里只做语法兜底，坏地址直接跳过并告警。
    for _ip in $BYPASS; do
        [ -n "$_ip" ] || continue
        if $IPT -A "$CHAIN" -d "$_ip" -j RETURN 2>/dev/null; then
            :
        else
            log "warn: skip invalid bypass IP '$_ip'"
        fi
    done

    $IPT -A "$CHAIN" -p tcp -j REDIRECT --to-ports "$PORT" ||
        die "tcp redirect rule failed"

    detach
    $IPT -I OUTPUT 1 -j "$CHAIN" || die "cannot hook $CHAIN into OUTPUT"
    _bypass=${BYPASS# }
    log "up port=:$PORT mark=$MARK bypass=${_bypass:-none}"
    return 0
}

down() {
    init_ipt || return 0
    detach
    $IPT -F "$CHAIN" 2>/dev/null || true
    $IPT -X "$CHAIN" 2>/dev/null || true
    log "down (rules removed, traffic goes direct)"
    return 0
}

check() {
    init_ipt || return 1
    $IPT -C OUTPUT -j "$CHAIN" >/dev/null 2>&1 && return 0
    # 老 iptables 没有 -C 时按 -S 认。
    $IPT -S OUTPUT 2>/dev/null | grep -q -- "-j $CHAIN" && return 0
    return 1
}

status() {
    if ! init_ipt; then
        echo "iptables   : unavailable"
        return 1
    fi
    _bypass=${BYPASS# }
    echo "chain      : $CHAIN  tproxy=:$PORT  mark=$MARK  bypass=${_bypass:-none}"
    if check; then
        echo "hooks      : $CHAIN is hooked into OUTPUT"
    else
        echo "hooks      : MISSING (local traffic is not intercepted)"
    fi
    echo '--- OUTPUT ---'
    $IPT -L OUTPUT -n -v --line-numbers 2>/dev/null | sed -n '1,10p'
    echo "--- $CHAIN ---"
    $IPT -L "$CHAIN" -n -v 2>/dev/null | sed -n '1,24p'
}

case "${1:-}" in
    up|down|check|status) _cmd=$1; shift ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) echo "usage: $0 up|down|check|status [--port N] [--mark N] [--bypass IP]..." >&2; exit 2 ;;
esac

while [ $# -gt 0 ]; do
    case "$1" in
        --port|--mark|--bypass)
            [ $# -ge 2 ] || die "missing value for $1"
            case "$1" in
                --port)   PORT=$2 ;;
                --mark)   MARK=$2 ;;
                --bypass) BYPASS="$BYPASS $2" ;;
            esac
            shift 2 ;;
        *) die "unknown option: $1" ;;
    esac
done

case "$_cmd" in
    up)     up ;;
    down)   down ;;
    check)  check ;;
    status) status ;;
esac
