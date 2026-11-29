#!/usr/bin/env bash
# 把构建矩阵上传的分阶段包签成 .spk，并逐个 verify。
#
# 用法：sign-packages.sh <artifact-root> <dist-dir> [plugin 可执行文件]
#
# <artifact-root> 是 `actions/download-artifact` 放下 `pkg-*` 的地方，它的形状
# **不稳定**：带 `pattern` 且 `merge-multiple: false` 时每个 artifact 落到自己的
# 目录，但 pattern 只命中**一个** artifact 时 action 会直接摊到根目录
# （download-artifact@v5：`artifacts.length === 1 ? resolvedPath : ...`）。
# webbind v1.0.2 就死在这里——只发一个包，`pkgs/*/pkg.tgz` 一个都没匹配上，
# 报 `no packages were signed`。所以平台号跟着包走（归档里 `package/` 旁边一个
# `platform` 文件），发现方式是 `find`，不是写死两层的通配符。
#
# 环境：PLUGIN_SIGNING_KEY（PEM 私钥正文）。签名钥只出现在这一步。
set -euo pipefail

pkgs=${1:-}
dist=${2:-}
plugin=${3:-bin/plugin}
if [ -z "$pkgs" ] || [ -z "$dist" ]; then
    echo "usage: sign-packages.sh <artifact-root> <dist-dir> [plugin-bin]" >&2
    exit 2
fi

if [ -z "${PLUGIN_SIGNING_KEY:-}" ]; then
    echo "::error::PLUGIN_SIGNING_KEY is required for a release build"
    exit 1
fi
if [ ! -f "$plugin" ]; then
    echo "::error::plugin CLI not found: $plugin"
    exit 1
fi
chmod +x "$plugin"

# `umask 077` 收紧了这张签名钥周围的一切；`tar -p` 让归档里的模式说了算，
# 否则 644 的脚本会被掩成 600，装上去直接 EACCES（wireguard 1.2.2 就这样）。
umask 077
key=$(mktemp)
pub="$key.pub"
trap 'rm -f "$key" "$pub"' EXIT
printf '%s' "$PLUGIN_SIGNING_KEY" >"$key"
openssl pkey -in "$key" -pubout -out "$pub"

mkdir -p "$dist"
signed=0
# 列表走 fd 3：循环里跑的都是外部命令，谁读一下 stdin 就会把后面的包吃掉。
while IFS= read -r -d '' -u 3 archive; do
    tmp=$(mktemp -d)
    tar -xzpf "$archive" -C "$tmp"
    manifest="$tmp/package/manifest.json"
    if [ ! -f "$manifest" ]; then
        echo "::error::$archive has no package/manifest.json"
        exit 1
    fi
    # `id` is the identity and names the artifact; `name` is the display name
    # (any UTF-8) and must never reach a file name.
    id=$(jq -r '.id // empty' "$manifest")
    version=$(jq -r '.version // empty' "$manifest")
    exec_path=$(jq -r '.exec.path // empty' "$manifest")
    # A device-restricted package appends its first `compat.devices` id to the
    # file name; the signed manifest stays authoritative for the whole list.
    device=$(jq -r '.compat.devices[0] // empty' "$manifest")
    platform=""
    if [ -f "$tmp/platform" ]; then
        platform=$(head -n 1 "$tmp/platform" | tr -d ' \t\r')
    fi
    if [ -z "$id" ] || [ -z "$version" ] || [ -z "$platform" ]; then
        echo "::error::bad package artifact $archive (id=$id version=$version platform=$platform)"
        echo "::error::the archive must ship package/ next to a one-line platform file"
        exit 1
    fi
    if [ ! -f "$tmp/package/$exec_path" ]; then
        if [ -f "$tmp/package/$exec_path.exe" ]; then
            exec_path="$exec_path.exe"
        else
            echo "::error::exec.path not found in $archive: $exec_path"
            exit 1
        fi
    fi
    suffix=""
    if [ -n "$device" ]; then suffix="-$device"; fi
    out="$dist/${id}-${version}-${platform}${suffix}.spk"
    "$plugin" bundle "$tmp/package" --platform "$platform" --id "$id" --exec "$exec_path" --key "$key" -o "$out"
    "$plugin" verify "$out" --pubkey "$pub"
    rm -rf "$tmp"
    signed=$((signed + 1))
done 3< <(find "$pkgs" -type f -name pkg.tgz -print0 | sort -z)

if [ "$signed" -lt 1 ]; then
    echo "::error::no packages were signed; nothing matched under $pkgs:"
    find "$pkgs" -maxdepth 3 -print 2>/dev/null || true
    exit 1
fi
ls -lh "$dist"
