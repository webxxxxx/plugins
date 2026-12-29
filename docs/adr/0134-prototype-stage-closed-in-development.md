# ADR-0134：开发阶段原型页按 G2 已确认展示

## 背景与事实

- 用户报告“已经在开发阶段了，原型还显示在待确认”。工作台原型 tab 的页面行来自 `wb_prototype_pages_list`。
- 真实项目 `D:\test`：`.workbench/prototype-confirmation.json` 存在且 schema 为 1，含 `pageSourceHash`、`pages` 与截图；进度投影 `gates.G2=true`；需求列表只有 `req-0001`，状态为 `completed`，flow run 已成功结束。
- 开发票据已经改动并合入 `webxui/pages/home.svelte`。`source_baseline::status_of` 会比较当前源码/组件/配置 hash 与 G2 确认快照 hash；不一致时返回 `confirmed=false`、页面 `status=draft`。这个返回值用于编辑器/源码基线的“当前源码是否等于确认时源码”，不是“项目是否已经通过 G2”的阶段事实。
- `workbench-prototype.mjs::renderPrototypePages` 直接用 `page.confirmed` 决定徽标“已确认/待确认”，并且只在 `!page.confirmed` 时显示每页“提交原型”和“确认页面”按钮。
- `workbench.js::renderPrototypePageList` 的 meta 也按 `page.confirmed` 统计“待确认”页数。
- 进度投影已有 `gates.G2`；需求状态包含 `prototype`、`g2` 等原型阶段状态。只要 G2 已通过且没有任何需求仍停在原型/G2，原型审核阶段就应视为关闭；开发阶段的源码变化只改变源码快照差异，不应让流程外观回退为“待确认”。

## 决策

1. **新增阶段关闭纯函数**
   - `workbench-model.mjs` 新增 `prototypeReviewClosed(requirements, g2Confirmed)`：仅当 `g2Confirmed === true` 且需求列表里没有任何 `status` 为 `prototype` 或 `g2` 的需求时返回 `true`。
   - 该函数只判断阶段外观，不改变后端 `wb_prototype_pages_list` 的 `status/confirmed/draft` 语义。
2. **原型页渲染接受阶段关闭状态**
   - `renderPrototypePages(pages, handlers, { stageClosed = false } = {})`。
   - `stageClosed=true` 时：所有页面徽标统一显示“已确认”（done），不显示每页“提交原型/确认页面”按钮；徽标 tooltip 说明开发阶段源码变化不会回退为待确认。浏览、打开编辑器、编辑、删除动作保持不变。
   - 未关闭阶段保持原逻辑：按 `page.confirmed` 显示已确认/待确认与提交/确认按钮。
3. **工作台接线与 meta**
   - `workbench.js::renderPrototypePageList` 计算 `stageClosed = prototypeReviewClosed(state.requirements, state.progress?.gates?.G2 === true)`，传入渲染函数。
   - `stageClosed=true` 时 meta 显示“共 N 页 · 已确认 N · G2 已通过”，不再显示“待确认”；否则保留原统计。
   - 原型阶段重新打开（存在需求处于 `prototype` 或 `g2`）时，页面仍按当前源码确认状态显示待确认并恢复逐页提交/确认动作。

## 取舍与边界

- 保留 `source_baseline` 的源码 hash 比较：编辑器仍需要知道当前源码是否偏离 G2 确认快照，不能用阶段关闭掩盖源码 draft 事实。
- 阶段关闭时只隐藏提交/确认动作，不锁定编辑和删除，避免开发阶段查看原型时失去现有编辑能力；是否锁定文件操作留待独立需求。
- 无需求数据或 G2 尚未通过时不关闭阶段，避免因为列表加载失败误显示为已确认。

## 验证方式

- 前端纯逻辑测试：`prototypeReviewClosed` 覆盖 G2=false、G2=true 无需求、存在 development/completed 需求、存在 prototype/g2 需求、非数组输入。
- 前端源码/接线测试：渲染函数接受 `stageClosed`、stageClosed 使用已确认徽标并隐藏提交/确认按钮；工作台按 `gates.G2` 与需求状态计算并传入，meta 在关闭时显示“G2 已通过”。
- 运行 `workbench-ui-test.mjs`、全量 WebXUI Rust 回归和 `git diff --check`；构建安装；用真实前端资产与桩宿主在 Edge/CDP 做页面冒烟，确认开发阶段显示已确认且无待确认动作，原型阶段仍显示待确认。

## 验证结果

- 前端 `workbench-ui-test.mjs` **44 passed**；新增 `prototypeReviewClosed` 的 G2=false/无需求/development/completed/prototype/g2/非数组分支测试，以及 `renderPrototypePages` stageClosed 渲染与工作台接线的源码断言；`node --check` 与 `git diff --check` 通过。
- WebXUI 全量 Rust **201 passed**；构建并替换安装 WebXUI 0.3.211（PID 31948，running）。
- Edge/CDP 使用真实已安装前端与真实宿主 `D:\test` 页面冒烟：`wb-prototype-pages-meta` 为“共 1 页 · 已确认 1 · G2 已通过”；`home` 页面徽标为“已确认”，tooltip 含开发阶段不回退说明；行内只有“在 WebXUI 编辑器中打开/编辑页面/删除页面”按钮，“提交原型/确认页面”不显示；页面无错误条。后端源码 draft 语义未改。
