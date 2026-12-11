#!/bin/sh
# 本地端到端冒烟：编译插件、用已缓存的 Obscura 起一个本地站点并跑 crawl_files。
# 测试脚本会启动 Python HTTP 服务器，插件本身不依赖解释器。
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$HERE"

if [ ! -f out/obscura-cache/obscura ]; then
    echo "缺少 out/obscura-cache/obscura；先跑 sh build.sh obscura 0.1.0 x86_64-unknown-linux-gnu" >&2
    exit 2
fi
# 总是重编，避免用旧的 target/release 二进制跑出与源码不一致的结果。
cargo build --release
exec python3 scripts/smoke.py
