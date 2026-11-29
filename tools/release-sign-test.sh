#!/usr/bin/env bash
# 发布签名 job 的「找包」契约。
#
# artifact 树的形状不稳定：带 `pattern` 时每个 artifact 落到自己的目录，但 pattern
# 只命中一个 artifact 时 download-artifact@v5 直接摊到根目录。webbind v1.0.2 就是
# 只发一个包，旧的通配符 `pkgs/*/pkg.tgz` 一个都没匹配上，报 `no packages were
# signed`，整条发布链断在签名上。这条测试用假的 plugin CLI 钉住：两种布局都被找到、
# 平台号从归档里的 `platform` 文件读、缺 platform 与空树都要大声失败。
#
# 用法：bash tools/release-sign-test.sh [仓库根]
set -euo pipefail

REPO=$(CDPATH= cd -- "${1:-$(dirname -- "$0")/..}" && pwd)
SCRIPT="$REPO/.github/scripts/sign-packages.sh"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/release-sign-test.XXXXXX")
LOG="$WORK/plugin.log"
trap 'rm -rf "$WORK"' EXIT INT TERM

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

# ---- 假的 plugin CLI：签出什么不重要，被签的是哪些包、验过没有才重要 ----
mkdir -p "$WORK/bin"
cat >"$WORK/bin/plugin" <<'SH'
#!/bin/sh
set -eu
cmd=$1
shift
out=""
last=""
while [ $# -gt 0 ]; do
    case "$1" in
    -o)
        out=$2
        shift 2
        continue
        ;;
    esac
    last=$1
    shift
done
case "$cmd" in
bundle)
    [ -n "$out" ] || { echo "bundle without -o" >&2; exit 2; }
    printf 'spk\n' >"$out"
    printf 'bundle %s\n' "$out" >>"${FAKE_PLUGIN_LOG:?}"
    ;;
verify)
    [ -f "$last" ] || { echo "verify: no such file: $last" >&2; exit 2; }
    printf 'verify %s\n' "$last" >>"${FAKE_PLUGIN_LOG:?}"
    ;;
*)
    echo "unexpected plugin command: $cmd" >&2
    exit 2
    ;;
esac
SH
chmod +x "$WORK/bin/plugin"

# openssl 只用来从私钥导公钥。真没有就换一个只做复制的桩：这条测试盯的是找包，
# 不是密钥推导，但也不能因此在本机跑不起来。
PATH_WITH_STUBS="$WORK/bin:$PATH"
if command -v openssl >/dev/null 2>&1; then
    openssl genrsa -out "$WORK/key.pem" 2048 2>/dev/null
    KEY=$(cat "$WORK/key.pem")
else
    mkdir -p "$WORK/stubs"
    cat >"$WORK/stubs/openssl" <<'SH'
#!/bin/sh
set -eu
in=""
out=""
while [ $# -gt 0 ]; do
    case "$1" in
    -in) in=$2 ;;
    -out) out=$2 ;;
    esac
    shift
done
[ -s "$in" ] || { echo "stub openssl: empty key" >&2; exit 2; }
cp "$in" "$out"
SH
    chmod +x "$WORK/stubs/openssl"
    PATH_WITH_STUBS="$WORK/bin:$WORK/stubs:$PATH"
    KEY="stub-key"
fi

# $1 归档路径，$2 id，$3 版本，$4 exec 相对路径，$5 platform（空=不写这个文件），
# $6 设备（空=通用包）
make_pkg() {
    _out=$1 _id=$2 _version=$3 _exec=$4 _platform=$5 _device=$6
    _stage=$(mktemp -d "$WORK/stage.XXXXXX")
    mkdir -p "$_stage/package/$(dirname -- "$_exec")"
    : >"$_stage/package/$_exec"
    {
        printf '{\n'
        printf '  "schema": 1,\n'
        printf '  "id": "%s",\n' "$_id"
        printf '  "name": "%s",\n' "$_id"
        printf '  "version": "%s",\n' "$_version"
        printf '  "exec": {"path": "%s", "ready": "exec"}' "$_exec"
        if [ -n "$_device" ]; then
            printf ',\n  "compat": {"devices": ["%s"]}' "$_device"
        fi
        printf '\n}\n'
    } >"$_stage/package/manifest.json"
    mkdir -p "$(dirname -- "$_out")"
    if [ -n "$_platform" ]; then
        printf '%s\n' "$_platform" >"$_stage/platform"
        tar -C "$_stage" -czf "$_out" package platform
    else
        tar -C "$_stage" -czf "$_out" package
    fi
    rm -rf "$_stage"
}

run_sign() {
    : >"$LOG"
    FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="$KEY" PATH="$PATH_WITH_STUBS" \
        bash "$SCRIPT" "$1" "$2" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1 ||
        fail "sign-packages.sh 退出非零：$(cat "$WORK/sign.log")"
}

run_sign_expecting_failure() {
    : >"$LOG"
    if FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="$KEY" PATH="$PATH_WITH_STUBS" \
        bash "$SCRIPT" "$1" "$2" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1; then
        fail "sign-packages.sh 本该失败却成功了（$*）"
    fi
}

# 断言产物齐、bundle 与 verify 成对
expect_signed() {
    _dist=$1
    shift
    for _name in "$@"; do
        [ -f "$_dist/$_name" ] || {
            fail "缺 $_dist/$_name（实际：$(ls "$_dist" 2>/dev/null | tr '\n' ' ')）"
        }
    done
    [ "$(grep -c '^bundle ' "$LOG" || true)" = "$#" ] ||
        fail "bundle 次数不对：$(cat "$LOG")"
    [ "$(grep -c '^verify ' "$LOG" || true)" = "$#" ] ||
        fail "verify 次数不对：$(cat "$LOG")"
}

# ---- 1. 单个 artifact 被摊到根目录：webbind v1.0.2 的形状 ----
flat="$WORK/flat"
make_pkg "$flat/pkg.tgz" webbind 1.0.2 payload/bin/webbind.sh aarch64-unknown-linux-musl sr6110
run_sign "$flat" "$flat/dist"
expect_signed "$flat/dist" webbind-1.0.2-aarch64-unknown-linux-musl-sr6110.spk

# ---- 2. 每个 artifact 一个目录（多平台），通用包不带设备后缀 ----
nested="$WORK/nested"
make_pkg "$nested/pkg-plugin-store-x86_64-unknown-linux-musl/pkg.tgz" \
    plugin-store 0.1.41 plugin-store x86_64-unknown-linux-musl ""
make_pkg "$nested/pkg-plugin-store-aarch64-unknown-linux-musl/pkg.tgz" \
    plugin-store 0.1.41 plugin-store aarch64-unknown-linux-musl ""
run_sign "$nested" "$nested/dist"
expect_signed "$nested/dist" \
    plugin-store-0.1.41-x86_64-unknown-linux-musl.spk \
    plugin-store-0.1.41-aarch64-unknown-linux-musl.spk

# ---- 3. 两种布局混在一起（一次只发了一个设备变体 + 一个通用包）----
mixed="$WORK/mixed"
make_pkg "$mixed/pkg.tgz" webbind 1.0.2 payload/bin/webbind.sh aarch64-unknown-linux-musl sr6110
make_pkg "$mixed/pkg-plugin-store-x86_64-unknown-linux-musl/pkg.tgz" \
    plugin-store 0.1.41 plugin-store x86_64-unknown-linux-musl ""
run_sign "$mixed" "$mixed/dist"
expect_signed "$mixed/dist" \
    webbind-1.0.2-aarch64-unknown-linux-musl-sr6110.spk \
    plugin-store-0.1.41-x86_64-unknown-linux-musl.spk

# ---- 4. 归档没带 platform：不许猜，直接失败并说清楚 ----
noplatform="$WORK/noplatform"
make_pkg "$noplatform/pkg.tgz" webbind 1.0.2 payload/bin/webbind.sh "" sr6110
run_sign_expecting_failure "$noplatform" "$noplatform/dist"
grep -q 'platform' "$WORK/sign.log" || fail "缺 platform 时没报出 platform：$(cat "$WORK/sign.log")"
[ ! -f "$noplatform/dist/webbind-1.0.2-aarch64-unknown-linux-musl-sr6110.spk" ] ||
    fail "缺 platform 也签出了包"

# ---- 5. 空树：仍然是那句 no packages were signed，但带上树的内容 ----
empty="$WORK/empty"
mkdir -p "$empty"
run_sign_expecting_failure "$empty" "$empty/dist"
grep -q 'no packages were signed' "$WORK/sign.log" ||
    fail "空树没报 no packages were signed：$(cat "$WORK/sign.log")"

# ---- 6. 缺签名钥：先于任何打包失败 ----
: >"$LOG"
if FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="" PATH="$PATH_WITH_STUBS" \
    bash "$SCRIPT" "$flat" "$flat/dist2" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1; then
    fail "没有签名钥也签了包"
fi
grep -q 'PLUGIN_SIGNING_KEY' "$WORK/sign.log" || fail "缺钥时没提示 PLUGIN_SIGNING_KEY"

echo "release-sign-test: OK"
