---
id: 13-13-headless-dom
title: "13: 页面 headless 浏览器 DOM 回归 + 人工验收清单"
status: closed
labels: [ready-for-agent]
blocked_by: [10, 11, 12]
part_of: pdf-edit-web-ui/spec
---

# 13: 页面 headless 浏览器 DOM 回归 + 人工验收清单

**What to build:** 收口的测试与验收：Rust 侧七条契约变更（`render`、`output: "blob"`、`$blob` 入参、页尺寸、`choice.options`、结构化 `errors[]`、**页旋转角 `pages[].rotate`**）都在 `cargo test` 里被覆盖并跑绿；页面加**一条** headless 浏览器 DOM 回归（照 `plugins/deck/tests/ui-dom.test.mjs` 的范式：node 起本地 http、桩 `plugin-ui.mjs` 返回固定 `inspect` / `render`、打开真实页面，断言叠框位置、选中与草稿增删、预检标红、保存 / 另存传给 `edit` 的参数）；再写一份**人工验收清单**（真实上传 → 叠框点选 → 改草稿 → 保存下载 → 另存写 `write_root`）并走一遍。

**Blocked by:** 11（保存与另存）、12（失败标红）、10（表单与图片草稿）

**验收**
- [ ] `cargo test` 覆盖七条契约变更，全绿
- [ ] headless 浏览器 DOM 回归能在 CI 跑（找不到浏览器时跳过并说明），失败能红
- [ ] 人工验收清单在票里留档，`write_root` 配了与没配两种情况都走过

见 `.scratch/pdf-edit-web-ui/spec.md`（Testing Decisions）。

> 注（票 08 落地时同步）：契约从六条变七条 —— 票 08 给 `inspect` 每页加了 `rotate`（0/90/180/270，
> 沿 `/Parent` 继承，读不到页结构时为 `null`）。票 07 与票 08 的叠框 / 点选 / 旋转页降级只在不入库的
> headless 烟测里验过（`%TEMP%\pdf-ui-smoke\`），入库的 DOM 回归仍归本票。

## Comments

### comment 1

用户要求收口：票面人工验收清单未落、无头浏览器 DOM 回归在 SYSTEM 账号下跑不了（仅 jsdom 探针与 hook 集成测试验过）；代码已在 feat/pdf-edit-spec-v1（a5426cd / fa0a377）

### comment 2

收口说明（硬关）：票面的人工验收清单没有写进票面、三个 checkbox 未逐条勾；真浏览器 DOM 回归（tests/ui-dom.test.mjs）在本机 SYSTEM 账号下没法跑（Edge 起不来），只用 jsdom 探针与 Rust 的 hook 集成测试验证过同名分支。代码在 feat/pdf-edit-spec-v1，已推送远程。

