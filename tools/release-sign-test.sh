#!/usr/bin/env bash
# 发布签名 job 的「找包」契约。
#
# artifact 树的形状不稳定：带 `pattern` 时每个 artifact 落到自己的目录，但 pattern
# 只命中一个 artifact 时 download-artifact@v5 直接摊到根目录。webbind v1.0.2 就是
# 只发一个包，旧的通配符 `pkgs/*/pkg.tgz` 一个都没匹配上，报 `no packages were
# signed`，整条发布链断在签名上。这条测试用假的 plugin CLI 钉住：两种布局都被找到、
# 平台号从归档里的 `platform` 文件读、缺 platform 与空树都要大声失败。
#
# 另一半是 keyId：`bundle` 从私钥文件名的 stem 推 keyId，设备再拿它拼
# `trust.d/<keyId>.pub`。钥文件一旦不叫 `signing.pem`，签出来的包全设备拒收
# （webbind 1.0.3 / plugin-store 0.1.42-0.1.43 的 `unknown keyId tmp`）。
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

# ---- 假的 plugin CLI：签出什么不重要，被签的是哪些包、keyId 是什么、验过没有才重要 ----
mkdir -p "$WORK/bin"
cat >"$WORK/bin/plugin" <<'SH'
#!/bin/sh
set -eu
cmd=$1
shift
out=""
last=""
key=""
keyid=""
kind=""
while [ $# -gt 0 ]; do
    case "$1" in
    -o)
        out=$2
        shift 2
        continue
        ;;
    --key)
        key=$2
        shift 2
        continue
        ;;
    --key-id)
        keyid=$2
        shift 2
        continue
        ;;
    --kind)
        kind=$2
        shift 2
        continue
        ;;
    --kind=*)
        kind=${1#--kind=}
        shift
        continue
        ;;
    esac
    last=$1
    shift
done
case "$cmd" in
bundle)
    [ -n "$out" ] || { echo "bundle without -o" >&2; exit 2; }
    # 产出一个像模像样的 spk（ustar + signature.json）：脚本要靠包里的 keyId
    # 核对设备会去哪个信任锚找钥。
    _dir=$(mktemp -d)
    _id=$keyid
    if [ "${FAKE_BAD_KEYID:-}" = "1" ]; then _id="tmp"; fi
    printf '{"alg":"ed25519","keyId":"%s","sig":""}\n' "$_id" >"$_dir/signature.json"
    # The real bundler always writes manifest.json at the archive root; `kind` is
    # only in it when --kind was passed. FAKE_IGNORE_KIND models a bundle that
    # never learned --kind, FAKE_NO_MANIFEST a broken archive.
    if [ -n "$kind" ] && [ "${FAKE_IGNORE_KIND:-}" != "1" ]; then
        printf '{"kind":"%s"}\n' "$kind" >"$_dir/manifest.json"
    else
        printf '{}\n' >"$_dir/manifest.json"
    fi
    if [ "${FAKE_CORRUPT:-}" = "1" ]; then
        # A truncated / non-tar .spk: the reader must say "cannot read", not
        # "no manifest.json".
        printf 'not a tar archive\n' >"$out"
    elif [ "${FAKE_NO_MANIFEST:-}" = "1" ]; then
        tar -C "$_dir" -cf "$out" signature.json
    else
        tar -C "$_dir" -cf "$out" manifest.json signature.json
    fi
    rm -rf "$_dir"
    printf 'bundle %s keyid=%s key=%s kind=%s\n' "$out" "$keyid" "$(basename "$key")" "${kind:-none}" >>"${FAKE_PLUGIN_LOG:?}"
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

# openssl 只用来从私钥导公钥。真没有就换一个只做复制的桩：这条测试盯的是找包与
# keyId，不是密钥推导，但也不能因此在本机跑不起来。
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

# 信任锚：设备按 `trust.d/<keyId>.pub` 找钥，发布出去的是 `docs/signing.pub`，
# 所以 keyId 必须是 `signing`。这里用私钥导一份同样内容的锚，名字照抄 `signing`。
mkdir -p "$WORK/trust"
if command -v openssl >/dev/null 2>&1; then
    openssl pkey -in "$WORK/key.pem" -pubout -out "$WORK/trust/signing.pub" 2>/dev/null
else
    # 和桩 openssl 干的事一样：私钥原样当公钥，脚本那侧也会这么导。
    printf '%s' "$KEY" >"$WORK/trust/signing.pub"
fi
TRUST_PUB="$WORK/trust/signing.pub"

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
    FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="$KEY" TRUST_PUB="$TRUST_PUB" \
        CORE_LIST="${CORE_LIST:-}" PATH="$PATH_WITH_STUBS" \
        bash "$SCRIPT" "$1" "$2" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1 ||
        fail "sign-packages.sh 退出非零：$(cat "$WORK/sign.log")"
}

run_sign_expecting_failure() {
    : >"$LOG"
    if FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="$KEY" TRUST_PUB="${3:-$TRUST_PUB}" \
        PATH="$PATH_WITH_STUBS" \
        bash "$SCRIPT" "$1" "$2" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1; then
        fail "sign-packages.sh 本该失败却成功了（$*）"
    fi
}

# 断言产物齐、bundle 与 verify 成对，而且 keyId 是设备信任的那个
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
    # keyId 从私钥文件名推时是 `tmp`，设备按 trust.d/tmp.pub 找不到钥就整包拒收。
    [ "$(grep -c 'keyid=signing key=signing.pem ' "$LOG" || true)" = "$#" ] ||
        fail "keyId / 私钥名不对（设备只认 trust.d/signing.pub）：$(cat "$LOG")"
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

# ---- 7. 公钥和私钥不是同一对：票面一切正常，设备侧全是 signature mismatch ----
mismatch="$WORK/mismatch"
mkdir -p "$mismatch/trust"
printf -- '-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----\n' >"$mismatch/trust/signing.pub"
run_sign_expecting_failure "$flat" "$WORK/mismatch-dist" "$mismatch/trust/signing.pub"
grep -q 'does not match' "$WORK/sign.log" ||
    fail "钥对不上时没报 does not match：$(cat "$WORK/sign.log")"

# ---- 8. 包里的 keyId 和信任锚不一致：设备查不到 trust.d/<keyId>.pub，必须当场拒 ----
bad="$WORK/badkeyid"
make_pkg "$bad/pkg.tgz" webbind 1.0.2 payload/bin/webbind.sh aarch64-unknown-linux-musl sr6110
: >"$LOG"
if FAKE_BAD_KEYID=1 FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="$KEY" TRUST_PUB="$TRUST_PUB" \
    PATH="$PATH_WITH_STUBS" bash "$SCRIPT" "$bad" "$bad/dist" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1; then
    fail "包里 keyId 变成 tmp 也放过去了"
fi
grep -q "trust anchor is 'signing'" "$WORK/sign.log" ||
    fail "keyId 不一致时没说清楚：$(cat "$WORK/sign.log")"

# ---- 9. 找不到信任锚（没 checkout 到 docs/signing.pub）：不许自己猜 keyId ----
run_sign_expecting_failure "$flat" "$WORK/noanchor-dist" "$WORK/noanchor/signing.pub"
grep -q 'trust anchor' "$WORK/sign.log" ||
    fail "缺信任锚时没报 trust anchor：$(cat "$WORK/sign.log")"

# ---- 10. CORE_LIST 命中：包里必须带 kind: core，宿主按它路由 ----
core="$WORK/corelist"
make_pkg "$core/pkg-mcp-x86_64-unknown-linux-musl/pkg.tgz" \
    mcp 0.1.3 payload/bin/mcp x86_64-unknown-linux-musl ""
CORE_LIST="mcp,store" run_sign "$core" "$core/dist"
expect_signed "$core/dist" mcp-0.1.3-x86_64-unknown-linux-musl.spk
grep -q 'kind=core$' "$LOG" || fail "CORE_LIST 命中却没给 bundle 加 --kind core：$(cat "$LOG")"

# ---- 11. 清单里的 kind 和 CORE_LIST 对不上：不许签出去 ----
if FAKE_IGNORE_KIND=1 CORE_LIST="mcp" FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="$KEY" \
    TRUST_PUB="$TRUST_PUB" PATH="$PATH_WITH_STUBS" \
    bash "$SCRIPT" "$core" "$core/dist2" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1; then
    fail "CORE_LIST 的包没写 kind 也签出去了"
fi
grep -q 'is listed in CORE_LIST' "$WORK/sign.log" ||
    fail "kind 与 CORE_LIST 不一致时没报清楚：$(cat "$WORK/sign.log")"

# ---- 12. 包根没有 manifest.json：宿主读它，签出去也装不上 ----
# 真实 bundler 总会写这一条（bundle 的测试断言它排第一）；这里注入一个坏包，
# 钉住 sign 的报错，而不是让 tar 的 "Not found in archive" 顶包。
nomanifest="$WORK/nomanifest"
make_pkg "$nomanifest/pkg-mcp-x86_64-unknown-linux-musl/pkg.tgz" \
    mcp 0.1.3 payload/bin/mcp x86_64-unknown-linux-musl ""
if FAKE_NO_MANIFEST=1 FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="$KEY" \
    TRUST_PUB="$TRUST_PUB" PATH="$PATH_WITH_STUBS" \
    bash "$SCRIPT" "$nomanifest" "$nomanifest/dist" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1; then
    fail "包里没有 manifest.json 也签出去了"
fi
grep -q 'has no manifest.json at the archive root' "$WORK/sign.log" ||
    fail "缺 manifest.json 时没报清楚：$(cat "$WORK/sign.log")"

# ---- 13. 包本身读不了（截断 / 不是 tar）：报「读不了」，不是「缺 manifest」----
corrupt="$WORK/corrupt"
make_pkg "$corrupt/pkg-mcp-x86_64-unknown-linux-musl/pkg.tgz" \
    mcp 0.1.3 payload/bin/mcp x86_64-unknown-linux-musl ""
if FAKE_CORRUPT=1 FAKE_PLUGIN_LOG="$LOG" PLUGIN_SIGNING_KEY="$KEY" \
    TRUST_PUB="$TRUST_PUB" PATH="$PATH_WITH_STUBS" \
    bash "$SCRIPT" "$corrupt" "$corrupt/dist" "$WORK/bin/plugin" >"$WORK/sign.log" 2>&1; then
    fail "读不了的包也签出去了"
fi
grep -q 'cannot read' "$WORK/sign.log" ||
    fail "坏包没报成读不了：$(cat "$WORK/sign.log")"

echo "release-sign-test: OK"
