# ADR-0195：待办/历史标签态与提交提示生命周期

- 状态：Accepted（2027-01-02）。票 #290。
- 关联事实：`plugins/webxui/package/payload/web/workbench.html`、`workbench.js`、`workbench-requests-view.mjs`、`workbench-requests-controller.mjs`、`workbench.css`；Flow Request 待办见 ADR-0189/0191。

## 背景与事实

- 待办抽屉顶部有「待处理 / 历史」两个 `role=tab` 按钮（`data-request-filter`），样式为 `.wb-segment-btn`，`.active` 有主色下边框。`workbench.js` 点击时只写 `state.requestFilter` 并调用 `flowRequests.setMode()`，从未同步按钮的 `.active` 类与 `aria-selected`；`renderFlowRequests()` 只重绘列表，所以无论切到哪个 tab，下划线始终停留在「待处理」。内容其实会随 controller mode 切换，但视觉上像没有切换。
- 另外 `workbench.js` 的全局捕获点击监听会在 `operationRunner.busy` 时吞掉除确认弹框外的所有按钮点击；tab 点击原来用前台 `run()` 触发 `refreshAll`，用户在加载期间点另一个 tab 会被拦截（忙碌 toast“操作进行中，请稍候”），看起来像 tab 点不动。
- `workbench-requests-controller.mjs::submitGroup` 成功时写 `state.notice = "已提交请求组 group-…，等待 workflow 继续。"`，且只在 `openGroup()`（进入新请求组）时清空。提交成功后 `selectedKey` 为空，列表自动刷新/轮询也不会清提示，于是长 group id 的成功横幅一直停留在抽屉顶部；同一次提交还额外触发一个 toast。

## 决策

1. `renderFlowRequests()` 每次渲染都按当前 `state.mode` 同步所有 `[data-request-filter]` 按钮：切换 `.active`、写 `aria-selected`；选中态与实际列表模式始终一致（初始「待处理」、进入抽屉、点击切换都走同一路径）。
   tab 点击的刷新改用 `run(..., { background: true })`，不再占用全局前台忙碌态，加载中可继续切换 tab；列表刷新仍由 operationRunner 串行排队。
2. 成功提示改为简短固定文案「已提交，等待 workflow 继续。」（不显示内部 group id），并自动消失（约 4 秒；与当前提示内容绑定，后续提示替换时不会误清）。切换待办/历史（实际 mode 变化）与打开请求组时立即清空提示；失败提示（如迟到答案）保留现有语义并继续在页面上可见，直到被后续操作替代或清空。
3. toast（`onToast`）保持不变；成功提示的自动消失只影响抽屉内横幅，不改变 flow 提交、幂等或刷新逻辑。

## 取舍

- 不在 flow 协议或 Request 投影里增加 UI 字段；这是纯前端状态与视图同步修复。
- 沿用现有 `.wb-segment-btn.active` 样式，不新造一套 tab 视觉；修复的是按钮状态从未切换的问题。
- 成功提示自动消失，错误提示不自动消失：错误需要操作员看到并处理；成功只是确认。

## 验证方式

- WebXUI UI 控制器测试：成功提示文案不含内部 group id、切模式清空提示、打开请求组清空提示。
- `scripts/flow-requests-smoke.mjs` 真实浏览器：点击「历史」后该按钮有 `.active`、`aria-selected=true`，待处理按钮不再是 active，再立即切回待处理能恢复 5 张卡片（验证加载中未被忙碌态拦截）；提交后提示显示简短成功文案且自动隐藏；迟到答案错误提示仍显示。
- `node --check`、WebXUI UI 三套测试；两轴 review、合并 main、部署 WebXUI 后在真实宿主待办抽屉复核。

## 实现事实（#290）

- `workbench-requests-view.mjs::renderFlowRequests` 同步 `[data-request-filter]` 的 `.active`/`aria-selected`；`workbench-requests-controller.mjs` 新增 `clearNotice`/`showNotice`（成功文案固定为「已提交，等待 workflow 继续。」、4 秒自动消失且仅清除同文案、`setMode`/`openGroup` 清空）；`workbench.js` tab 刷新改为背景任务。
- 测试：`workbench-requests-ui-test.mjs` **21 passed**（成功文案/无 group id/setMode 清空/openGroup 清空）；`workbench-ui-test.mjs` **52 passed**；`node --check` 通过；`flow-requests-smoke.mjs` 真实浏览器 + 假宿主 **27/27 passed**（新增 tab 选中态与历史→待办立即切换、成功提示简短且自动消失；迟到答案错误提示仍可见）。
- 真实宿主（2027-01-02，部署 WebXUI 0.3.211，安装的 `workbench.js`/`workbench-requests-view.mjs`/`workbench-requests-controller.mjs` 与 main 哈希一致）：headless Edge 打开真实 `workbench.html?todo=1` **4/4 passed**——初始「待处理」选中且成功提示不残留，切「历史」后 `.active`/`aria-selected` 同步且计数进入「已加载」，立即切回「待处理」仍生效（未被全局忙碌态拦截）。
