#!/bin/sh
# Build the OCR plugin: fetch the pinned Indra model set and ONNX Runtime,
# compile the Rust service, and place both next to the executable.
#
# The model files and the runtime are not stored in git. They are downloaded
# into out/ once and copied into package/ for the packer, so the .spk is
# self-contained and works offline after install.
set -eu
NAME=$1
VERSION=$2
PLATFORM=$3
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH"

die() { echo "ocr: $*" >&2; exit 1; }

MODEL_TAG=v1.1.0
MODEL_BASE="https://huggingface.co/datalab-to/indra-ocr/resolve/$MODEL_TAG"
CACHE="$HERE/out/models-cache"
DEST="$HERE/package/payload/models/indra-ocr"
mkdir -p "$CACHE" "$DEST" "$HERE/package/payload/bin" "$HERE/package/payload/licenses"

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" </dev/null | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" </dev/null | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$1" </dev/null | awk '{print $NF}'
    else
        die "找不到 sha256sum / shasum / openssl，无法校验下载"
    fi
}

# name sha256
FILES="
det.onnx f2bd4cba23e9c328cf7ec824634e423e191a2c6aacbbf35c62bd79dd70f62f59
rec.onnx 475972a2710be4a3cbfeb2bc7f3624ffd563de07de42476fc7a290d4e1ece484
order.onnx a42db2e8b536ad3d84045a4b7f9b0a72667cf8be4aa02d63f7b38004719fb180
orient.onnx 20eaf670f55a7cf9facfe1bdd6c7b8e40be75bbf4d48a3df43f66aa3bbd874fd
script.onnx b6ce4e926e19c243faaf37bd46880398bf2cb4ae56a29e1177a3b017c1280e36
rec_cjk.onnx 4a035516a17e62cdf33a4fe2d88077654cb8841cff024685cdef4e351694ef50
rec_rtl.onnx 468796bd684486a8388c30c8b4ed2a26e3eeb1f8ff02831c24c2e12c79a2a834
rec_world.onnx c8d1e59f21b04966f179d2d2d8e22b230d22110b3f89855bbbf2624a58c40043
lm.npz 6c0fb618a363a0acdd05d4f5b0edd9e8146d2d990541b87f6130bbfe17cea58d
lm_cjk.npz 6d64f13f4f90f4e529bd63340c6df76238d007feaef2abb903d8cd28d92bc2f3
lm_world.npz 34df5e74a2fcbb9cf5e7f360a559375ffa2e04d2d2943a42308c177bcb444d5d
mathcls.onnx 818b1556e9ef337958db6be0c9791299d3f74a4575586b0cd469aaae9534ff96
math_enc.onnx d4e4a6c40dad1ee988d32c6403b1590ca42864d4483bbe1e671c5dbb999a5a97
math_dec_init.onnx 919417fde9962c3318aeb478c1fe3955dd2bb8cd34476c68debed2ba39e5dcd6
math_dec_step.onnx 5ff6e6cbaf0dea70314f66222a1469736a8c5e7994fab06a5b4e53c90469239f
math_meta.json 85d9715fb8a77791b55ef89f57fb41e72eb3170ec58a7c3bee3b394268bf2b10
meta.json 4ce4c94b46f5d644033c02e718322014ff4081270f385038c571912b56696339
LICENSE 50c88a018a7ee322e89f6b09401b237beb0cd331685879405b3db48993950a5f
"

while read -r file want; do
    [ -n "$file" ] || continue
    cached="$CACHE/$file"
    if [ -f "$cached" ] && [ "$(sha256_of "$cached")" = "$want" ]; then
        :
    else
        echo "ocr: 下载 $file（$MODEL_TAG）…" >&2
        rm -f "$cached.part"
        curl -fL --retry 6 --retry-all-errors --retry-delay 3 -C - \
            -o "$cached.part" "$MODEL_BASE/$file?download=true" || true
        if [ ! -f "$cached.part" ] || [ "$(sha256_of "$cached.part")" != "$want" ]; then
            rm -f "$cached.part"
            curl -fL --retry 6 --retry-all-errors --retry-delay 3 \
                -o "$cached.part" "$MODEL_BASE/$file?download=true"
        fi
        [ "$(sha256_of "$cached.part")" = "$want" ] ||
            die "$file 的 SHA-256 不匹配；删除 $cached.part 后重试"
        mv "$cached.part" "$cached"
    fi
    if [ "$file" = LICENSE ]; then
        cp "$cached" "$HERE/package/payload/licenses/INDRA-MODEL-LICENSE"
    else
        cp "$cached" "$DEST/$file"
    fi
done <<EOF
$FILES
EOF

echo "ocr: models -> $DEST" >&2

# The `ort` crate is built with `load-dynamic`; each target ships the matching
# ONNX Runtime shared library. Keep this table in sync with ort 2.0.0-rc.15
# (ONNX Runtime 1.31.0).
ORT_VERSION=1.31.0
ORT_BASE="https://github.com/microsoft/onnxruntime/releases/download/v$ORT_VERSION"
ORT_CACHE="$HERE/out/ort-cache"
mkdir -p "$ORT_CACHE" "$HERE/package/payload/bin"

case "$PLATFORM" in
    x86_64-pc-windows-msvc)
        ORT_ASSET="onnxruntime-win-x64-$ORT_VERSION.zip"
        ORT_SHA=3958d8a44984160692c1b4ffd0de3cb48f8c39f9d34bb31e433db06e30b82195
        ORT_ROOT="onnxruntime-win-x64-$ORT_VERSION"
        ORT_LIB=onnxruntime.dll
        ;;
    x86_64-unknown-linux-gnu)
        ORT_ASSET="onnxruntime-linux-x64-$ORT_VERSION.tgz"
        ORT_SHA=cc5c72baf5ae5c8238a6841f0897227be2d02826b9cf98eaf02fdefaeeb03a57
        ORT_ROOT="onnxruntime-linux-x64-$ORT_VERSION"
        ORT_LIB=libonnxruntime.so
        ;;
    aarch64-unknown-linux-gnu)
        ORT_ASSET="onnxruntime-linux-aarch64-$ORT_VERSION.tgz"
        ORT_SHA=c5b8b3cca31f3d643a3b313b8f42e2d0f16a4fcefd02cda343d97bd5306afaab
        ORT_ROOT="onnxruntime-linux-aarch64-$ORT_VERSION"
        ORT_LIB=libonnxruntime.so
        ;;
    aarch64-apple-darwin)
        ORT_ASSET="onnxruntime-osx-arm64-$ORT_VERSION.tgz"
        ORT_SHA=1031b36dd3bdaa8d976a6130d9cf2a05e9be320b93ae804f8427b91dc3432afc
        ORT_ROOT="onnxruntime-osx-arm64-$ORT_VERSION"
        ORT_LIB=libonnxruntime.dylib
        ;;
    *)
        die "OCR 不支持 $PLATFORM：ONNX Runtime 没有该目标的预编译 CPU 运行库（musl / armv7 / Intel macOS 暂不可用）"
        ;;
esac

ORT_ZIP="$ORT_CACHE/$ORT_ASSET"
ORT_TMP="$ORT_CACHE/$PLATFORM"
if [ ! -f "$ORT_ZIP" ] || [ "$(sha256_of "$ORT_ZIP")" != "$ORT_SHA" ]; then
    echo "ocr: 下载 ONNX Runtime $ORT_VERSION ($PLATFORM)…" >&2
    rm -f "$ORT_ZIP.part"
    curl -fL --retry 6 --retry-all-errors --retry-delay 3 \
        -o "$ORT_ZIP.part" "$ORT_BASE/$ORT_ASSET"
    [ "$(sha256_of "$ORT_ZIP.part")" = "$ORT_SHA" ] ||
        die "$ORT_ASSET 的 SHA-256 不匹配；删除 $ORT_ZIP.part 后重试"
    mv "$ORT_ZIP.part" "$ORT_ZIP"
fi

rm -rf "$ORT_TMP"
mkdir -p "$ORT_TMP"
# Windows 的 ORT 归档是 zip：Git Bash 的 GNU tar 既不认 zip，还会把 `D:/...`
# 当成远程主机（`tar: Cannot connect to D: resolve failed`）；PowerShell 反过来
# 不认 MSYS 的 `/d/...`。所以先 cd 进缓存目录，归档和落点都用相对名字。
case "$ORT_ASSET" in
*.zip)
    if command -v unzip >/dev/null 2>&1; then
        ( cd "$ORT_CACHE" && unzip -oq "$ORT_ASSET" -d "$PLATFORM" )
    elif command -v powershell.exe >/dev/null 2>&1; then
        ( cd "$ORT_CACHE" && powershell.exe -NoProfile -NonInteractive \
            -Command "Expand-Archive -LiteralPath '$ORT_ASSET' -DestinationPath '$PLATFORM' -Force" )
    else
        ( cd "$ORT_CACHE" && tar -xf "$ORT_ASSET" -C "$PLATFORM" ) ||
            die "解不开 $ORT_ASSET；装 unzip 或改用 PowerShell"
    fi
    ;;
*)
    ( cd "$ORT_CACHE" && tar -xf "$ORT_ASSET" -C "$PLATFORM" )
    ;;
esac
cp "$ORT_TMP/$ORT_ROOT/lib/$ORT_LIB" "$HERE/package/payload/bin/$ORT_LIB"

# One payload directory is shared by every platform; remove the runtime the
# previous build left behind so the .spk only carries this target's library.
for stale in onnxruntime.dll libonnxruntime.so libonnxruntime.dylib; do
    [ "$stale" = "$ORT_LIB" ] || rm -f "$HERE/package/payload/bin/$stale"
done

# aarch64 GNU builds run on an x86_64 runner: use the distro cross toolchain
# for the C dependencies (onig) and the linker.
if [ "$PLATFORM" = aarch64-unknown-linux-gnu ] && [ "$(uname -m)" != aarch64 ]; then
    command -v aarch64-linux-gnu-gcc >/dev/null 2>&1 ||
        die "交叉编译 aarch64-unknown-linux-gnu 需要 aarch64-linux-gnu-gcc（Debian/Ubuntu: gcc-aarch64-linux-gnu）"
    export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
    export CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++
    export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
    export RANLIB_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ranlib
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
fi

cd "$HERE"
cargo build --release --target "$PLATFORM"
mkdir -p "$HERE/out"
case "$PLATFORM" in
    *windows*) cp "$HERE/target/$PLATFORM/release/$NAME.exe" "$HERE/out/$NAME.exe" ;;
    *)         cp "$HERE/target/$PLATFORM/release/$NAME" "$HERE/out/$NAME" ;;
esac

echo "ocr: wrapper built for $PLATFORM" >&2
