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

## Comments

### comment 1
<!-- deck:at_ms=1798733747390 -->

workbench failure: 验收 1–10 的证据全部跑出并已提交，唯一未达成的是“发布走 webxui.publish_workspace”：该平台能力在本机对本项目必失败，且不能在项目侧修复。

## 根因
webxui.publish_workspace / webxui.publish 的后台任务在工作区发布检查阶段立即失败（~300ms）：
"工作区发布检查未通过：\n项目没有可导出的页面：请先新建页面"
错误来自发布检查把本项目当“0 页项目”读 webxui/current.json，5 次调用都没进入标准 spk 发布分支。本项目是 self_hosted_ui（自带 UI），本来就没有 WebXUI 管理的页面；没有用一个占位页面去糊弄检查（那与自带 UI 约束直接冲突）。

## 证据（5 次尝试，逐字同一错误）
1) workspace=本 worktree → bg-1798733551988-3 failed
2) webxui.publish(别名) workspace=本 worktree → bg-1798733604560-4 failed
3) workspace=项目主工作区 D:\learn\harmess_workspace\plugins\plugins\GridCraft → bg-1798733671047-5 failed
4) workspace=主工作区 + project_id=proj-07f1dfd86473 → bg-1798733674518-6 failed
5) webxui.publish 别名 + 主工作区 + project_id → bg-1798733687337-7 failed
旁证：svcd_services 显示 WebXUI 0.3.211；wb_project_get = kind:complex / self_hosted_ui:true / workspace=主工作区；wb_releases_list = releases:[] total:0；主工作区（master，含 1–9 号票）与 worktree 的 build.sh、package/manifest.json、scripts/prepare_payload.py、src/* 内容完全一致（仅 CRLF 差异）；按用户选择已把 worktree 的 .cache/prebuild/v0.20.0（5 个对象，sha256 与 prebuild.json 一致）复制进主工作区（主工作区 git 仍干净）后重试仍是同一错误；主工作区从零下载不可行（curl 实测 release-assets.githubusercontent.com 连不上，github.com 返回 200，环境无 GRIDCRAFT_PREBUILD_BASE）。

## 已完成并提交（分支 ticket/gridcraft-req-0001-serial-session，提交 77b5c80、1dcc71e）
- docs/acceptance-0.1.0.md：验收 1–9 逐条证据 + 复现命令 + 实测数字，含 5 次发布尝试表格。
- scripts/tests/test_docs_contract.py：新增 AcceptanceRecordTest（4 条，锁验收记录不要求 Svelte 页面/快照类产物），测试断言由 58 更新为 62。
- 完整验证（最后一轮）：cargo test 115 passed；cargo build 无 warning；python -m unittest discover -s scripts/tests -p "test_*.py" 62 passed；端到端 .cache/accept_e2e.py 35/35；template.build + template.verify ok:true（warnings:[]、files 17、capabilities 29、sha256 dc8d4adc563b1084a7e350cc76f05ce447412cf70722db4e4da21cf43b7743e2）。

## 可直接发布的产物
D:\learn\harmess_workspace\plugins\plugins\GridCraft\.worktrees\gridcraft-req-0001-serial-session\dist\gridcraft-0.1.0-x86_64-pc-windows-msvc.spk（67,351,552 字节，sha256 dc8d4adc…43b7743e2），内容即验收 8 的清单：manifest.json、NOTICE-gridcraft.md、payload/icons/gridcraft.png、payload/bin/gridcraft-cli.exe、payload/bin/gridcraft.exe、payload/web/index.html + 整棵 WebASM 资源（13 个成员），无 src/target/out/.cache/webxui/node_modules/.gitkeep，无任何 Svelte 页面产物。

## 待用户/平台决定
(a) 平台侧修复 WebXUI 自带 UI 项目的发布检查（0 页项目应走标准 spk 分支），之后重跑 publish_workspace 即可；(b) 或由平台侧接受 dist/ 中这份已校验的 spk 作为 0.1.0 产物。按“平台工具报错不在平台内部继续排查”的约束，未再深入内部。
