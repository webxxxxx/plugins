#!/bin/sh
# #38: Linux 启动前的权限预检与错误记录。
# 直接 source 生产库脚本，钉住三件事：
#   - fail 把最后一次错误写进 data/last_error；
#   - 能力类错误（没有 CAP_NET_ADMIN）能被 capability_error 认出来，看守据此退避；
#   - net_admin_ok 与当前 uid 一致（root 为真，普通用户且无 cap 为假）。
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")/../package/payload/bin" && pwd)
ROOT=${TMPDIR:-/tmp}/wg-preflight-$$
mkdir -p "$ROOT"
trap 'rm -rf "$ROOT"' EXIT
SVCD_PLUGIN_DIR=$ROOT
export SVCD_PLUGIN_DIR
. "$HERE/../lib/wireguard-lib.sh"

die() {
    echo "FAIL: $*" >&2
    exit 1
}

fail "没有 CAP_NET_ADMIN：svcd 以普通用户运行时 TUN 建不起来" >/dev/null 2>&1 || true
[ -s "$DATA/last_error" ] || die "fail must record the last error"
capability_error || die "a CAP_NET_ADMIN failure must trigger the long backoff"
[ "$(last_error)" = "没有 CAP_NET_ADMIN：svcd 以普通用户运行时 TUN 建不起来" ] ||
    die "last_error must be the exact failure text"

fail "别的错误" >/dev/null 2>&1 || true
if capability_error; then
    die "an unrelated error must not trigger the capability backoff"
fi

if [ "$(id -u)" = 0 ]; then
    net_admin_ok || die "root must pass the CAP_NET_ADMIN preflight"
else
    if net_admin_ok; then
        die "a plain user without CAP_NET_ADMIN must fail the preflight"
    fi
fi

echo "ok: privilege preflight records and classifies the failure"
