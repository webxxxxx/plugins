---
id: 01-prebuild-ui
title: prebuild 资产管线与自带 UI 构建脚本
status: claimed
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
