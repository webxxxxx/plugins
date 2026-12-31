---
id: 01-prebuild-ui
title: prebuild 资产管线与自带 UI 构建脚本
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: gridcraft-req-0001/spec
---

# prebuild 资产管线与自带 UI 构建脚本

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

仓库自己就能拉取、校验并落位上游大白料：`prebuild.json` 钉住 v0.20.0 的四平台 CLI 资产与 web zip（name/sha256/size，摘要实施期逐个下载核对后写入；核对不过不写入、不构建），`scripts/prepare_payload.py` 先清空 `package/payload/web` 与 `package/payload/bin` 里的 CLI 资产，再取资产、校 sha256/size、把需要的成员摊平到 `package/payload/web` 根与 `package/payload/bin/gridcraft-cli(.exe)`（七牛镜像优先，URL `<$GRIDCRAFT_PREBUILD_BASE>/prebuild/gridcraft/v0.20.0/<asset>`，缓存 `.cache/prebuild/v0.20.0/`，镜像缺失时显式回退 GitHub release 并打日志）。`build.sh` 在 cargo 之前调用它，并在没有 `webxui/pages/*.svelte` 时只跳过 Vite、**不再 `rm -rf package/payload/web`**（现有脚本会把自带 UI 删掉，这是本次必改点）；`build.json` 不动。`GRIDCRAFT_SKIP_PREBUILD=1` 时只编 Rust 桥，但仍写出一份最小静态 `package/payload/web/index.html` 提示页（纯手写 HTML，不引入 Svelte/CSS 框架与新依赖），保证 `ui.entry` 不 404。`.gitignore` 补 `package/payload/web/` 与 `.cache/`，上游产物与下载缓存不进版本库。

## Acceptance criteria

- [ ] 无 `webxui/pages/*.svelte` 前提下跑 `build.sh`，`package/payload/web/index.html` 与摊平后的资源仍在（未被执行 `rm -rf`），顺序为 prepare_payload → 跳过 Vite → cargo build
- [ ] `package/payload/bin/gridcraft-cli`（Windows `.exe`）落位，且不与插件后端二进制 `payload/bin/gridcraft(.exe)` 冲突（清空只涉 CLI 资产）
- [ ] web zip 成员按 zip 内目录枚举摊平（不靠猜文件名），摊平时核对 `index.html` 资源引用是否为相对路径，绝对路径则修正并记入验收
- [ ] `GRIDCRAFT_SKIP_PREBUILD=1` 构建产出的入口页可打开并给出明确 prebuild 缺失提示
- [ ] 任一资产 sha256/size 不符则不写 `prebuild.json`、不构建、不出包
- [ ] `prepare_payload.py` 单测覆盖成员提取、摊平、sha256/size 校验、缓存命中（照 photocraft 测试方式）
- [ ] `.gitignore` 已含 `package/payload/web/` 与 `.cache/`

## Blocked by

None（可立即开工）

## Comments

### comment 1
<!-- deck:at_ms=1798731573745 -->

verified

### comment 2
<!-- deck:at_ms=1798731573745 -->

workbench verification: build_ok=true, tests_ok=true; 构建：`sh build.sh gridcraft 0.1.0 x86_64-pc-windows-msvc` 全流程通过，日志顺序为 prepare_payload → 跳过 Vite（不再 rm -rf payload/web） → cargo build（6.7s，产出 out/gridcraft.exe）。构建后 package/payload/web/index.html 与 wasm/js/snippets 均在，package/payload/bin/gridcraft-cli.exe 落位且实测 `gridcraft-cli.exe --version` = gridcraft-cli 0.20.0；payload/bin 清空只针对 CLI 资产，插件后端 gridcraft(.exe) 不受影响（单测覆盖）。web zip 摊平：按 zip 内目录枚举 13 个成员，剥掉唯一的 gridcraft-web-0.20.0/ 顶层目录落到 payload/web 根；index.html 的 4 处资源引用逐个核对（./gridcraft-*.ico、./gridcraft-web-*.js、./snippets/eframe-*/inline0.js、./gridcraft-web-*_bg.wasm）均为相对路径，无需修正（改写逻辑仍实现并单测覆盖绝对路径与协议相对路径两种情形）。GRIDCRAFT_SKIP_PREBUILD=1 走 build.sh 通过：payload/web 只剩手写最小 index.html（含 GRIDCRAFT_SKIP_PREBUILD 提示、无 script/无 wasm），payload/bin 无 CLI。校验：任一资产 size/sha256 不符即非零退出且不动 payload（单测）；--pin 模式对真实 4 个资产（web zip、windows-x64-portable.zip、linux-x86_64.tar.gz、macos-universal cli zip）逐个下载核对，sha256 全部与上游 SHA256SUMS.txt 一致、其自身摘要 0178336501… 与 release 页显示一致，摘要不符则拒绝写 prebuild.json（单测覆盖）。事实修正：上游只有 macOS 才有独立 CLI zip，Windows/Linux 的 CLI 在 portable zip / tar.gz 内，故 prebuild.json 用 3 个 CLI 资产覆盖 4 个目标平台（两个 darwin 平台共用 macos-universal），各存档内 gridcraft-cli(.exe) 均已按实际枚举确认唯一命中。测试：python -m unittest discover -s scripts/tests 17 passed（成员提取、摊平、sha256/size 校验、缓存命中、镜像缺失回退日志、index 相对化、SKIP_PREBUILD、--pin、未知平台）；cargo test --release 通过（当前 0 个 Rust 用例，本票未改 Rust 代码）。.gitignore 已加 package/payload/web/ 与 .cache/（另加 __pycache__/）。

