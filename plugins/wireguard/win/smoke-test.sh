#!/usr/bin/env bash
# 手工验收：把构建产物装成插件根里的 payload/bin/wg-tool.exe（发布包的名字），跑一遍
# 生命周期和五个钩子。需要管理员权限的部分（netsh 设地址、防火墙、WinTun 适配器）不在
# 这里跑，那些只能在一台真正以管理员身份装了包的机器上验。
#
#   cargo build --release --target x86_64-pc-windows-msvc \
#       --manifest-path plugins/wireguard/win/Cargo.toml
#   bash plugins/wireguard/win/smoke-test.sh
set -u
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
EXE="$HERE/target/x86_64-pc-windows-msvc/release/wireguard.exe"
if [ ! -f "$EXE" ]; then
    echo "先构建：$EXE 不存在" >&2
    exit 1
fi
ROOT="${TEMP:-/tmp}/wg-smoke-$$"
ROOT=$(cygpath -m "$ROOT" 2>/dev/null || printf '%s' "$ROOT")
mkdir -p "$ROOT/payload/bin"
cp "$EXE" "$ROOT/payload/bin/wg-tool.exe"
RUN="$ROOT/payload/bin/wg-tool.exe"
export SVCD_PLUGIN_DIR="$ROOT"
trap 'rm -rf "$ROOT"' EXIT

echo "== prepare"
"$RUN" prepare
echo "-- settings:"
cat "$ROOT/data/settings"
echo "-- server.key: $(wc -c < "$ROOT/data/wg/server.key") 字节；server.pub: $(cat "$ROOT/data/wg/server.pub")"

echo
echo "== status（还没有隧道）"
"$RUN" status

echo
echo "== hook state"
printf '%s' '{}' | "$RUN" hook state

echo
echo "== hook save_settings（只填 endpoint -> restart=false）"
printf '%s' '{"lan_interface":"auto","port":51820,"network":"10.99.0.0/24","address":"10.99.0.1","mtu":1420,"table":200,"endpoint":"vpn.example.com","dns":"1.1.1.1","allowed_ips":"0.0.0.0/0,::/0","keepalive":25}' |
    "$RUN" hook save_settings

echo
echo "== hook save_settings（改端口 -> restart=true）"
printf '%s' '{"lan_interface":"auto","port":51900,"network":"10.99.0.0/24","address":"10.99.0.1","mtu":1420,"table":200,"endpoint":"vpn.example.com","dns":"","allowed_ips":"0.0.0.0/0,::/0","keepalive":25}' |
    "$RUN" hook save_settings

echo
echo "== hook save_settings（坏 MTU，应当 stdout 报错并退出 1）"
printf '%s' '{"lan_interface":"auto","port":51900,"network":"10.99.0.0/24","address":"10.99.0.1","mtu":2000,"table":200,"endpoint":"vpn.example.com","dns":"","allowed_ips":"0.0.0.0/0,::/0","keepalive":25}' |
    "$RUN" hook save_settings
echo "[exit $?]"

echo
echo "== hook add_peer"
printf '%s' '{"peer_name":"手机"}' | "$RUN" hook add_peer

echo
echo "== hook peer_config id=1"
printf '%s' '{"peer_id":1}' | "$RUN" hook peer_config

echo
echo "== hook remove_peer id=1"
printf '%s' '{"peer_id":1}' | "$RUN" hook remove_peer
echo "-- peers.tsv 现在："
cat "$ROOT/data/peers.tsv"

echo
echo "== hook 未知能力（应当退出 1）"
printf '%s' '{}' | "$RUN" hook nope
echo "[exit $?]"

echo
echo "== 未知子命令（应当退出 2）"
"$RUN" wat 2>&1
echo "[exit $?]"

echo
echo "== 没有 SVCD_PLUGIN_DIR 时从 exe 反推插件根"
env -u SVCD_PLUGIN_DIR "$RUN" status

echo
echo "== stop"
"$RUN" stop
