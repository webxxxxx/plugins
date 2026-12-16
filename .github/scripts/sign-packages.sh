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
# 环境：PLUGIN_SIGNING_KEY（PEM 私钥正文）、TRUST_PUB（发布出去的公钥，缺省
# `docs/signing.pub`）。签名钥只出现在这一步。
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

# keyId 是 `bundle` 从**私钥文件名的 stem** 推出来的（`signing.pem` → `signing`），
# 设备再用它拼 `trust.d/<keyId>.pub` 找信任锚。所以这把钥必须叫 `signing.pem`：
# 用 `mktemp` 平铺出来会得到 `/tmp/tmp.XXXXXX`，keyId 就成了 `tmp`，签出的包
# 全部设备拒收（`unknown keyId tmp`，webbind 1.0.3 / plugin-store 0.1.42-0.1.43
# 就是这么废的）。文件名的约定太脆，下面再把 keyId 显式传给 `bundle` 并事后核对。
# 哪些包是系统组件：发布 CI 的一个变量（`CORE_LIST=mcp,store`）说了算，命中的包在
# bundle 时写 `"kind": "core"`，其余保持缺省（= 插件）。宿主按 manifest 的这个字段
# 路由（plugin-manager 的 ADR-0050 修订），所以它必须和 docs/core.json 的 kind 行
# 一致——目录生成读的是同一个变量。
core_list=$(printf '%s' "${CORE_LIST:-}" | tr ',' ' ')
is_core() {
    local want
    for want in $core_list; do
        if [ "$want" = "$1" ]; then return 0; fi
    done
    return 1
}

trust_pub=${TRUST_PUB:-docs/signing.pub}
if [ ! -f "$trust_pub" ]; then
    echo "::error::trust anchor $trust_pub is missing; the device looks up trust.d/<keyId>.pub"
    exit 1
fi
keyid=$(basename -- "$trust_pub" .pub)
if ! printf '%s' "$keyid" | grep -Eq '^[a-z0-9][a-z0-9_-]{0,63}$'; then
    echo "::error::cannot use $trust_pub as a trust anchor (bad keyId '$keyid')"
    exit 1
fi

# `umask 077` 收紧了这张签名钥周围的一切；`tar -p` 让归档里的模式说了算，
# 否则 644 的脚本会被掩成 600，装上去直接 EACCES（wireguard 1.2.2 就这样）。
umask 077
keydir=$(mktemp -d)
key="$keydir/signing.pem"
pub="$keydir/signing.pub"
trap 'rm -rf "$keydir"' EXIT
printf '%s' "$PLUGIN_SIGNING_KEY" >"$key"
openssl pkey -in "$key" -pubout -out "$pub"
# 密钥对和发出去的公钥必须是同一把：对不上时票面看着一切正常，设备侧全是
# "signature mismatch"。比的是 DER 正文，跟 PEM 的换行/行尾无关。
if [ "$(tr -d ' \t\r\n' <"$pub")" != "$(tr -d ' \t\r\n' <"$trust_pub")" ]; then
    echo "::error::PLUGIN_SIGNING_KEY does not match $trust_pub; devices would refuse every package"
    exit 1
fi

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
    # A composite app package has no outer exec: its components carry their own.
    composite=$(jq -r 'if (.components | type) == "array" and (.components | length) > 0 then "yes" else "no" end' "$manifest")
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
    if [ "$composite" = "yes" ]; then
        exec_path=""
    elif [ ! -f "$tmp/package/$exec_path" ]; then
        if [ -f "$tmp/package/$exec_path.exe" ]; then
            exec_path="$exec_path.exe"
        else
            echo "::error::exec.path not found in $archive: $exec_path"
            exit 1
        fi
    fi
    # plugin-tools writes the full/slim choice next to the platform marker;
    # older artifacts have no marker and stay on the host default (slim).
    bundle_args=()
    if [ -f "$tmp/bundle" ] && [ "$(head -n 1 "$tmp/bundle" | tr -d ' \t\r')" = "fat" ]; then
        bundle_args=(--fat)
    fi
    suffix=""
    if [ -n "$device" ]; then suffix="-$device"; fi
    out="$dist/${id}-${version}-${platform}${suffix}.spk"
    kind_args=()
    if is_core "$id"; then kind_args=(--kind core); fi
    exec_args=()
    if [ -n "$exec_path" ]; then exec_args=(--exec "$exec_path"); fi
    "$plugin" bundle "$tmp/package" --platform "$platform" --id "$id" "${exec_args[@]}" \
        --key "$key" --key-id "$keyid" "${kind_args[@]}" "${bundle_args[@]}" -o "$out"
    "$plugin" verify "$out" --pubkey "$pub"
    # The field is what the host routes on: a package in CORE_LIST that did not
    # get the declaration would install as a plugin, and an ordinary plugin in
    # data/cores would be refused. Fail here, where the cause is obvious.
    # The bundler always writes manifest.json at the archive root; a package
    # without it is not installable, so say that instead of letting tar's own
    # error end the job. Listing first keeps the two failures apart: tar's
    # "Not found in archive" also appears for a truncated / non-tar file, which
    # is a broken package, not a bundler that skipped the manifest.
    if ! tar -tf "$out" >"$tmp/entries" 2>"$tmp/tar.err"; then
        echo "::error::cannot read $out: $(tr '\n' ' ' <"$tmp/tar.err")"
        exit 1
    fi
    if ! sed 's|^\./||' "$tmp/entries" | grep -qx 'manifest.json'; then
        echo "::error::$out has no manifest.json at the archive root"
        echo "::error::the host reads the package manifest; rebuild it with the current bundler"
        exit 1
    fi
    if ! signed_manifest=$(tar -xOf "$out" manifest.json 2>"$tmp/tar.err"); then
        echo "::error::cannot read $out: $(tr '\n' ' ' <"$tmp/tar.err")"
        exit 1
    fi
    signed_kind=$(printf '%s' "$signed_manifest" | jq -r '.kind // empty')
    if is_core "$id"; then
        if [ "$signed_kind" != "core" ]; then
            echo "::error::$out is listed in CORE_LIST but its manifest kind is '$signed_kind'"
            echo "::error::the host routes on this field; rebuild the host CLI with --kind support"
            exit 1
        fi
    elif [ "$signed_kind" = "core" ]; then
        echo "::error::$out declares kind: core but is not in CORE_LIST"
        exit 1
    fi
    # 包里的 keyId 才是设备拿去查信任锚的那个字符串；密钥对不对由上面那条 verify 管，
    # 这里管"设备会不会认得它"。
    signed_keyid=$(tar -xOf "$out" signature.json | jq -r '.keyId // empty')
    if [ "$signed_keyid" != "$keyid" ]; then
        echo "::error::$out is signed with keyId '$signed_keyid' but the trust anchor is '$keyid' ($trust_pub)"
        echo "::error::devices look up trust.d/<keyId>.pub, so this package would be refused"
        exit 1
    fi
    rm -rf "$tmp"
    signed=$((signed + 1))
done 3< <(find "$pkgs" -type f -name pkg.tgz -print0 | sort -z)

if [ "$signed" -lt 1 ]; then
    echo "::error::no packages were signed; nothing matched under $pkgs:"
    find "$pkgs" -maxdepth 3 -print 2>/dev/null || true
    exit 1
fi
ls -lh "$dist"
