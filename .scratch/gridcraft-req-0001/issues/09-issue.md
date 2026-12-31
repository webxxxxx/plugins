---
id: 09-issue
title: 文档、许可与归属
status: claimed
labels: [ready-for-agent]
blocked_by: [4, 8]
part_of: gridcraft-req-0001/spec
---

# 文档、许可与归属

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

交付物自带说明与归属：重写 README（能力表 **29 项**（3 模板 + 23 薄封装 + tools/call/batch）、配置键与文件边界、自带 UI/WebASM 入口与 payload/web 根约定、构建与七牛镜像流程、许可与体积说明）、`changelog.json` 加 0.1.0 条目、仓库内 `GLOSSARY.md` 与一条 ADR（为何 WebASM 占 payload/web 根、自带 UI 模式下为何跳过 Vite 构建但不删 payload/web）；随包 `package/NOTICE-gridcraft.md`（MIT OR Apache-2.0 归属与商标说明），并从上游取 app 图标放 `payload/icons`（取不到则省略 icons）。

## Acceptance criteria

- [ ] README 能力表逐项列齐 29 项（含 effect），与 manifest 一致
- [ ] README 写清配置键、文件边界、自带 UI 入口、构建与七牛镜像、许可与体积
- [ ] `changelog.json` 有 0.1.0 条目（spk 化 + MCP 桥 + WebASM 入口 + prebuild 镜像）
- [ ] `GLOSSARY.md` 与 ADR 已存在，ADR 覆盖 payload/web 根与跳过 Vite 不删 payload/web 两条决定
- [ ] `package/NOTICE-gridcraft.md` 随包；图标能取到则放 `payload/icons`，取不到则 manifest 不写 icons
- [ ] 文档中不出现「需补 Svelte 页面/原型/G2 快照」之类的不符合项

## Blocked by

- #4 23 个同名薄封装与 manifest 能力清单同步
- #8 七牛 prebuild 上传与镜像发布流程
