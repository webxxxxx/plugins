---
id: 10-issue
title: 端到端验收与发布
status: claimed
labels: [ready-for-agent]
blocked_by: [2, 5, 6, 7, 8, 9]
part_of: gridcraft-req-0001/spec
---

# 端到端验收与发布

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

把 spec 的 11 条验收全部跑出可核对的证据并完成发布：`cargo test` / `cargo build` 通过（开发验证）、python 侧单测与 `qiniu_prebuild.py --dry-run` / `--out-dir` 可跑、`plugin-tools build` + `check` 出一个平台 `.spk`，核对 `.spk` 里 `payload/web/index.html` 与整棵 WebASM 资源、`payload/bin/gridcraft-cli(.exe)`、`payload/bin/gridcraft(.exe)`、`package/manifest.json`（`ui.entry` / `modes` / 29 capabilities）与 `NOTICE-gridcraft.md` 齐全，且无 `src/`、`target/`、`out/`、`.cache/`、`webxui/`、`node_modules/`、`.gitkeep`；最后用 `webxui.publish_workspace` 发布。

## Acceptance criteria

- [ ] spec 验收 1–4（能力完整性、行为正确、错误语义、screenshot/大结果）逐条有可复现证据
- [ ] spec 验收 5–6（自带 UI 入口 `ui.entry = payload/web/index.html` 无 404、SKIP_PREBUILD 提示页、build.sh 回归不删 `payload/web`）逐条有证据
- [ ] spec 验收 7–8（cargo 侧与 python 侧、镜像 dry-run）全部跑通
- [ ] spec 验收 9–10（真装箱清单、未确认摘要不写入）核对完成
- [ ] 发布走 `webxui.publish_workspace`，产物不带任何 Svelte 页面产物
- [ ] 验收记录不要求也不依赖 Svelte 页面、默认首页、PageCodec、原型/G2 快照或页面编辑器可编辑性

## Blocked by

- #2 自带 UI 入口声明与真装箱验收
- #5 batch 语义与异常处理清单收口
- #6 screenshot 与大结果的 blob 交回
- #7 state 最近工作簿与数据表边界
- #8 七牛 prebuild 上传与镜像发布流程
- #9 文档、许可与归属
