# 交付工作台 UI（嵌入 WebXUI 项目页）

## Status

Accepted（2026-12-26，主线票 09）。

## Context

工作台 UI 要融入现有 `webxui` 插件的项目/页面工作区（不新开仓库/顶层页面），保留
simple 项目现有的建页面/表/绑能力/发布路径，同时给 complex 项目提供阶段、门、票据、
决策待办与进度视图。工作台页面只渲染服务端事实（`wb_*` 能力返回）并调用能力，不维护
第二份流程状态机。

## Decision

1. **静态页与入口**：`package/payload/web/workbench.html` + `workbench.css` +
   `workbench.js` + `workbench-model.mjs`（纯逻辑）；现有项目页 `index.html` 侧栏新增
   「交付工作台」入口链接。页面通过同插件 `plugin-ui.mjs` 的 `ui.invoke` 调用
   `wb_*` 能力，不新增插件、不需要跨插件 token。
2. **纯逻辑模块**（`workbench-model.mjs`，Node 可单测）：项目创建参数校验（绝对工作区、
   kind 归一、标题缺省）、手动待办表单解析（`id|label` 行、自由文本与「至少一个选项或
   允许自由文本」）、决策回答校验（选项 id/label、`allow_free_text`、状态非 pending
   拒绝）、阶段/门/票据投影（阶段中文名、G1–G4、票据 ready/阻塞展示）、错误文本归一化。
3. **工作台页面**（`workbench.js`，服务端事实优先）：
   - 侧栏：项目列表 + 新建项目表单（workspace/title/kind）；刷新；
   - 选中项目：复杂项目读取 `wb_progress_get`/`wb_decisions_list`/`wb_tickets_list`/
     `wb_artifact_get(requirement)` 并渲染阶段条、G1–G4 门、当前阶段与修订、决策列表、
     票据列表与需求编辑器；保存需求走 `wb_artifact_put`（生成修订）；
   - 决策待办：pending 显示选项 radio + 可选自由文本 +「提交决定」→
     `wb_decisions_resolve`；resolved/cancelled 历史只读（不再提供「重开」入口，避免下游 agent/flow 已推进后重新作答）；
     显示 AI 建议；空态/数量；
   - 简单项目：显示「升级为复杂项目」按钮（确认后 `wb_project_upgrade`），不显示需求/
     流水线编辑，说明 simple 不进流水线；「打开 WebXUI 编辑器」回到现有项目页；
   - 全部错误经页面 `role=alert` 区域显示（包含 `stale_revision`/阻塞等业务提示）；
     操作防重入；原生表单控件 + label + 可见焦点，对话框/确认用浏览器原生 confirm；
   - 监听 `notifications/message` 的 `workbench/event`（节流 300ms）仅触发刷新，不把事件
     当事实源；SSE 不可用不阻塞手动刷新；
   - `location.hash`（`#project=<id>`）保存选中项目，刷新/直达保持。
4. **测试**：
   - `scripts/workbench-ui-test.mjs`（Node 内置 assert）测试纯逻辑 4 组：项目创建校验、
     待办表单解析/空选项、回答校验（选项/自由文本/非 pending）、进度/门/票据投影与错误；
   - `scripts/workbench-smoke.mjs`（沿用现有 publish-smoke 的 headless Edge + `PLUGIN_URL`
     宿主模式）：项目页入口 → 工作台创建复杂项目 → 阶段/门 → 保存需求回显修订 → 添加/
     回答/重开待办 → 创建简单项目并升级为复杂项目；需要本机真实宿主安装 webxui。

## 兼容性

- 现有项目页只新增一个入口链接；其 `projects/app.js` 行为未改（simple 路径保持）。
- 页面文件是插件静态 payload 新增文件；不改变 manifest 能力（调用票 07/08 已有 `wb_*`）。
- 浏览器侧只依赖 `plugin-ui.mjs` 既有 `invoke/subscribe` API。

## 验证

- `node scripts/workbench-ui-test.mjs`：4 组通过。
- `node --check`：`workbench-model.mjs`、`workbench.js`（按 ESM 检查）、`workbench-smoke.mjs`
  语法通过。
- `workbench-smoke.mjs` 已交付，但本环境没有已安装的真实宿主 `PLUGIN_URL`，**未执行**
  浏览器冒烟；需在带 webxui 的 svcd 上按脚本头注释运行并确认 11 项断言全过。

## 已知限制

- 浏览器冒烟尚未在真实宿主执行（见上）；Edge 脚本依赖本机 Edge 路径（可用
  `BROWSER_PATH` 覆盖）。
- 票据编辑/状态推进、阶段门确认（G4 发布确认）、发布入口、编辑器 iframe 内嵌分别属于
  票 10/11/12/13；本页目前只读展示票据/门并提供需求与 Decision 操作。
- UI 事件刷新是整页数据重取（非增量）；待办/票据很多时未做虚拟列表。
- 视觉/交互沿用原有 WebXUI 风格，变体 A 的完整原型细节（时间线、阶段详情等）未全部实现。

## 后续更新：统一忙碌态与删除确认（ADR-0129）

- 本 ADR 第 3 条早期写的“操作防重入；对话框/确认用浏览器原生 confirm”已被后续实现替换：现在确认统一走页面内 `#wb-confirm-dialog`。
- 原先 `run()` 只有串行队列、没有前台互斥/等待条，按钮在响应前仍可重复点击；ADR-0129 新增统一操作 runner、页面/弹框等待条、忙碌时操作按钮禁用与点击拦截，并要求工作台删除入口先经过二次确认。具体代码事实、边界与验证见 `docs/adr/0129-workbench-busy-and-delete-confirmation.md`。

## 后续修订（ADR-0180）

兼容性一节早期写“其 `projects/app.js` 行为未改”。ADR-0180 新增复杂项目 `self_hosted_ui`（自带 UI）后，项目树对该模式隐藏 Svelte“页面”分组与叶子，避免显示空的页面入口；普通复杂项目与简单项目路径不变。具体语义见 `docs/adr/0180-webxui-self-hosted-ui.md`。
