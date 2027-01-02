# 0219 WebXUI 需求「重新启动全链路流程」按钮处理器对齐

- 日期：2027-01-03
- 状态：Accepted
- 关联 issue：#316
- 关联代码：`plugins/webxui/package/payload/web/workbench-requirements.mjs`、`workbench.js`、`workbench-model.mjs`

## 背景与事实

PdfCraft 需求详情页显示红色失败状态和「重新启动全链路流程」按钮，用户点击后无任何反应。按钮本身是可见且可用的：

- `workbench-model.mjs` 的 `requirementRetryControl` 在 `status === "stopped_failed"`、`flow_active` 为 false、未完成且未被阻塞时返回 `visible: true`、`disabled: false`、label「重新启动全链路流程」。截图中的需求正处该状态。
- `workbench-requirements.mjs` 的列表启动按钮 `onClick: () => handlers.onImplement(requirement)`（约 122 行）和详情重试按钮 `retry.onclick = () => handlers.onImplement?.(requirement)`（约 228 行）都调用 `handlers.onImplement`。
- `workbench.js` 的 `renderRequirementUi` 列表处理器和 `requirementDetailHandlers` 详情处理器实际传递的字段名都是 `onStart`（约 426、666 行），没有 `onImplement`。详情页使用可选链，缺少回调时静默 no-op，因此点击无提示；列表页非可选调用会抛错。`wb_delivery_start` 从未被调用。

## 决策

1. 统一需求启动/重试回调名为已有的 `onStart`：`workbench-requirements.mjs` 两处从 `handlers.onImplement` 改为 `handlers.onStart` / `handlers.onStart?.(requirement)`，与 `workbench.js` 两处 `onStart` 传递一致。
2. 不改按钮可见性/禁用模型和 `wb_delivery_start` 后端逻辑；需求失败态仍允许从需求重新启动全链路流程。
3. 回归测试：在 `workbench-ui-test.mjs` 断言 `workbench-requirements.mjs` 不再引用 `onImplement` 且列表/详情按钮都调用 `onStart`；同时断言 `workbench.js` 两处需求处理器提供 `onStart`。
4. WebXUI 版本 bump、构建 SPK、安装；用真实 PdfCraft 失败需求点击「重新启动全链路流程」，确认 `wb_delivery_start` 被调用、新 run 出现或返回明确错误。

## 取舍

- 选择把渲染侧改为 `onStart` 而不是反向改 workbench.js：启动流程的语义就是 start，且 `onStart` 已有列表/详情两处提供；改动最小。
- 保留可选链调用作为详情页容错，但通过测试与真实点击确保正确调用，不再出现静默缺失。

## 验证方式

- `node scripts/workbench-ui-test.mjs`（含新增断言）通过。
- 真实宿主：WebXUI 失败需求详情点击按钮，网络/页面出现 `wb_delivery_start` 调用并启动新 run；若后端拒绝则显示明确错误，不再是静默无反应。

## 实现事实与验证（2027-01-03）

- `workbench-requirements.mjs` 两处需求启动/重试回调改为 `handlers.onStart(requirement)` 与 `handlers.onStart?.(requirement)`；`workbench.js` 的列表与详情处理器仍提供 `onStart`，不再存在 `handlers.onImplement` 引用。
- `scripts/workbench-ui-test.mjs` 新增「requirement list and detail start/restart buttons use the provided onStart handler」静态回归：断言需求渲染侧没有 `handlers.onImplement`、列表与详情按钮都调用 `onStart`、`workbench.js` 至少两处提供 `onStart(requirement)`。
- 版本：WebXUI **0.3.224**；changelog 0.3.224。`node scripts/workbench-ui-test.mjs` **53 tests passed**，`node --check` 通过。
- 关联回归：`workbench-requests-ui-test.mjs` 29 passed、`workbench-editor-test.mjs` 4 passed。
- 部署：WebXUI 0.3.224 SPK 12,008,448 B（sha256 `cbe04edab53adea9eb5553ca6eaf29c7db9034690cc58a5193add2b8536329b6`），安装为 PID **12284** running；安装的 `webxui.exe`、`workbench-requirements.mjs`、`workbench.js` 与分支源码哈希一致，安装文件中的 `handlers.onImplement` 已消失、`handlers.onStart` 存在。安装前 host 全部 run 为终态、Agent 托管运行中 Attempt 为 0，未中断其他流程。
- 本轮没有替用户点击真实 PdfCraft 的「重新启动全链路流程」：该点击会立即创建新一轮全链路 run。用户刷新页面后点击即可验证；如需由 agent 执行重启，另行确认。
