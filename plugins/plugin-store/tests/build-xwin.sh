#!/bin/sh
# plugin-store 的 msvc 交叉构建路由：
# - 非 Windows 宿主必须走 `cargo xwin build`，否则 ring 的 cc-rs 会拿宿主 GCC 去编
#   msvc，报 "GNU compiler is not supported" / 找不到 lib.exe；
# - Windows 宿主必须继续走本机 `cargo build`，不能误装/误用 cargo-xwin。
#
# 这个测试用假 cargo/rustup/uname 跑真实的 build.sh，不需要 Rust 工具链，也不会
# 下载 MSVC SDK。它在 Ubuntu 和 Windows 的 Git Bash 上都能跑。
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../../.." && pwd)
BUILD="$REPO/plugins/plugin-store/build.sh"
TMP=$(mktemp -d)
BIN="$TMP/bin"
mkdir -p "$BIN"
trap 'rm -rf "$TMP"; rm -f "$REPO/plugins/plugin-store/out/plugin-store.exe"' EXIT

cat > "$BIN/cargo" <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >> "$CARGO_LOG"
if [ "$1" = "xwin" ] && [ "$2" = "--version" ]; then
  exit 0
fi
target=
previous=
for arg in "$@"; do
  case "$arg" in
    --target=*) target=${arg#--target=} ;;
  esac
  if [ "$previous" = "--target" ]; then
    target=$arg
  fi
  previous=$arg
done
[ -n "$target" ] || exit 1
mkdir -p "$CARGO_TARGET_DIR/$target/release"
: > "$CARGO_TARGET_DIR/$target/release/plugin-store.exe"
EOF
cat > "$BIN/rustup" <<'EOF'
#!/bin/sh
if [ "$1" = "target" ] && [ "$2" = "list" ]; then
  echo x86_64-pc-windows-msvc
fi
EOF
cat > "$BIN/uname" <<'EOF'
#!/bin/sh
echo "${FAKE_UNAME:-Linux}"
EOF
chmod +x "$BIN/cargo" "$BIN/rustup" "$BIN/uname"

run() {
  host=$1
  expected=$2
  log="$TMP/cargo-$host.log"
  : > "$log"
  if ! FAKE_UNAME=$host CARGO_LOG=$log CARGO_TARGET_DIR="$TMP/target-$host" \
    PATH="$BIN:$PATH" sh "$BUILD" plugin-store 0.1.47 x86_64-pc-windows-msvc >"$TMP/build-$host.out" 2>&1; then
    echo "FAIL $host: build.sh failed:" >&2
    cat "$TMP/build-$host.out" >&2
    cat "$log" >&2
    exit 1
  fi
  if ! grep -q "$expected" "$log"; then
    echo "FAIL $host: expected '$expected' in cargo log:" >&2
    cat "$log" >&2
    exit 1
  fi
  echo "ok   $host -> $expected"
}

run "Linux" "xwin build --release --target x86_64-pc-windows-msvc"
run "MINGW64_NT-10.0" "build --release --target x86_64-pc-windows-msvc"
if grep -q "xwin" "$TMP/cargo-MINGW64_NT-10.0.log"; then
  echo "FAIL Windows host must not use cargo-xwin" >&2
  exit 1
fi
echo "build-xwin: ok"
