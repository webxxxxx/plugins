# ADR-0129：工作台异步操作统一忙碌态、防重入与删除确认

## 背景与事实

- 工作台页面在 `plugins/webxui/package/payload/web/workbench.js` 用 `run(action)` 包裹异步操作。当前 `run()` 只把任务接到 `runChain` 上串行排队，请求期间没有全局忙碌状态，也没有等待条；`call()` 失败时由 `run()` 的 `catch` 写入 `#wb-error`。
- 各操作按钮没有统一禁用：待办 `decisionHandlers.onSkip`/`onResolve`、需求详情的 `runRequirementAction`、原型页面的 `onConfirm`、删除需求/页面等都在 `run()` 中调用能力，但按钮在响应返回前仍可点击。只有 `submitPrototype()`、`publishPendingRelease()`、手动发布 `#wb-release-run` 在各自的处理函数内局部禁用按钮，且这些局部禁用不覆盖其它入口。
- `workbench.html` 没有进度条或 `aria-busy` 标记；`workbench.css` 只有 `.wb-btn:disabled` 的样式，没有“整个工作台正在处理”的禁用/等待样式。
- 删除入口现状：
  - 删除需求 `deleteRequirement()` 已有一次确认；未完成实施票触发“未完成实施票”错误时，还会再弹一次“关闭关联实施票并删除需求”确认。
  - 取消流程 `runRequirementAction("cancel")` 已有确认；升级项目已有确认。
  - 删除原型页 `deletePrototypePage()` 只在 `page.confirmed === true` 时调用 `confirmAction()`；未确认页面直接调用 `wb_prototype_page_delete`。
  - 需求附件在编辑表单里点击“移除”只把附件加入 `state.requirementRemovedAttachments`，保存时再逐个调用 `wb_requirements_attachment_remove`，移除按钮本身没有确认；待上传文件列表的移除也只从本地数组删除。
  - 工作台没有其它直接暴露的删除能力入口；项目页的项目登记删除已有自己的确认流程，不在本次工作台范围内。
- 测试现状：`plugins/webxui/scripts/workbench-ui-test.mjs` 只覆盖纯逻辑；没有操作互斥、忙碌显示或删除确认的回归断言。真实宿主浏览器冒烟受本机 Edge/宿主登录环境限制，不能把未执行的浏览器结果写成已验证。

## 决策

1. **前台操作互斥与后台队列分离**
   - 新增纯逻辑模块 `plugins/webxui/package/payload/web/workbench-operation.mjs`，导出 `createOperationRunner()`。
   - 前台操作（默认 `run(action)`）从被接受起即占用唯一前台槽位，直到动作 `await` 完成；期间再次调用前台 `run` 不执行，避免连点造成重复请求。重复入口可给出“操作进行中，请稍候”的轻提示。
   - 自动刷新类工作（SSE 触发的 `scheduleWorkbenchRefresh`、窗口焦点触发的 `refreshOnReturn`、`hashchange`）使用 `run(action, { background: true })`，仍挂在原队列上串行执行，不占用前台槽位、不显示忙碌条。这样自动刷新既不会和前台操作并发改 DOM，也不会丢失。
   - 前台失败通过 `showError` 保留原有错误展示；互斥在 `finally` 路径释放，任何异常都不能把页面永久锁住。
2. **统一等待与防重入表现**
   - `workbench.html` 增加不确定进度条（`.wb-progress[data-wb-progress]`，`role="progressbar"`、可访问标签），页面顶部一个，表单/发布对话框内各一个，保证弹框内保存时也能看到等待条。
   - 前台操作开始时给 `.wb-app` 设置 `aria-busy="true"`、给根元素加 `wb-busy`，显示所有等待条；结束时恢复并隐藏。等待条是 indeterminate，不伪造百分比。
   - 所有工作台按钮和 `.wb-btn` 链接在忙碌期间呈现为不可用（`aria-disabled="true"` + 禁用样式）；页面级捕获监听拦住这些控件的点击/回车激活，`run` 的互斥锁再作为程序化重复调用的最后保护。
   - 全局禁用不直接改写 `.disabled` 属性：工作台渲染会按当前数据条件设置原生禁用（例如简单项目的按钮、已确认页面的状态），如果全局繁忙状态覆盖并恢复原生 `disabled`，会与条件渲染互相覆盖。因此全局忙碌使用 `aria-disabled` + 可见禁用样式 + 点击拦截 + 操作锁；各按钮自己的原生禁用逻辑保持不变。确认弹框 `#wb-confirm-dialog` 的取消/确认/关闭按钮不受全局禁用，否则二次确认无法完成。
3. **删除操作全部先确认**
   - 原型页面删除改为**无论是否已确认都先弹确认**；已确认页面继续传 `confirm: true`，提示语强调可能有关联票据/开发；未确认页面传 `confirm: false`，提示不可恢复。
   - 需求编辑表单中移除已保存附件时先确认，确认后才加入待删除列表；提示明确“保存需求后删除”，取消移除不影响原附件。待上传文件从本地列表移除也先确认，避免误丢已选文件。
   - 保留删除需求的一次确认及未完成实施票的第二次确认、取消流程确认、升级确认。删除确认统一走现有 `confirmAction()`，不改为浏览器原生 `confirm`。
   - 后端能力签名、删除语义、附件保存时逐个删除的实现均不变；本次只改工作台前端交互。
4. **测试与验证**
   - 为 `createOperationRunner()` 增加纯逻辑回归：前台重复调用被拒绝、前台忙碌状态在完成/失败后释放、后台任务仍串行且不占用前台槽位。
   - 为 `workbench.html`/`workbench.css`/`workbench.js` 增加静态回归断言：存在进度条和忙碌样式、`run` 使用操作 runner、自动刷新走后台队列、确认弹框排除、原型页和附件删除入口调用 `confirmAction()`。
   - 运行 `node scripts/workbench-ui-test.mjs`、`node --check`、`git diff --check`；WebXUI Rust 全量测试用于确认静态 payload 变更未破坏既有能力；构建并替换安装 WebXUI 后核对安装资产与页面可加载。

## 取舍与边界

- 不把“等待/禁用”做成后端能力或持久化状态：它是页面内一次前台操作的生命周期，页面关闭/刷新后自然消失。
- 自动刷新不显示进度条、不禁用按钮，避免后台同步打扰用户输入；它仍与前台操作串行，不能并发写渲染。
- 全局按钮禁用不覆盖确认弹框；用户必须能取消或确认。确认等待期间前台槽位仍占用，其它操作不能插入。
- 本次不新增“所有删除都必须服务端二次校验”的权限模型，也不改变后端删除规则；只保证工作台里所有可见删除/移除入口都先经过二次确认。
- 历史遗留的 `workbench-smoke.mjs` 与当前工作台 DOM 不完全同步，不作为本次新增回归的唯一依据；没有真实浏览器结果时只报告静态/单元测试和安装资产核对结果。

## 验证结果

- 纯逻辑回归：`createOperationRunner()` 的新增 4 个用例通过——前台重复调用被拒绝且不执行、动作异常后释放忙碌并回传错误、后台刷新排在前台之后且不占前台槽位、前台等待后台时立即报告忙碌并最终串行执行。
- 前端回归：`node plugins/webxui/scripts/workbench-ui-test.mjs` **39 passed**；新增静态断言覆盖页面/弹框 `data-wb-progress`、忙碌 CSS、确认弹框排除、操作 runner 接线，以及原型页/附件删除必须先调用 `confirmAction()`。`node --check`（`workbench.js`、`workbench-operation.mjs`、`workbench-ui-test.mjs`）通过。
- WebXUI Rust 全量：`cargo test --offline -- --test-threads=1` **195 passed**；`node tools/size-lint.mjs` 仍只有既有 5 条 Agent 预算违规，没有新增。
- 真实页面资产 + 内存桩宿主的 Edge/CDP 冒烟（2026-12-30）：初始无等待条；待办“跳过”和“确认页面 首页”在延迟响应期间显示等待条、设置 `aria-busy`、按钮 `aria-disabled=true` 且 pointer-events 为 none，连点不增加请求；未确认原型页删除先弹“删除页面”确认，取消不调用删除，确认后请求期间继续保持忙碌且只删除一次；移除附件先弹“移除附件”确认，取消保留、确认仅从待删除列表移除，点击保存后请求期间需求编辑弹框内进度条可见且最终只调用一次 `wb_requirements_attachment_remove`；浏览器无运行时错误。该冒烟验证的是真实 `workbench.html/js/css/module`，宿主桥由桩实现。
- 部署：重新构建并替换安装 WebXUI **0.3.211**（PID 23556，running）；安装目录中的 `workbench.js`、`workbench-operation.mjs`、`workbench.html`、`workbench.css` 与源码 SHA-256 一致，HTML 已引用新的缓存版本 `v=0.3.211.1`。
- 未覆盖边界：真实带密码 svcd 宿主登录页面的手工点击未在本轮自动化；工作台纯逻辑/静态回归、Edge 实页冒烟和安装资产核对均已完成。既有 `workbench-smoke.mjs` 仍与当前工作台 DOM 不同步，未纳入本次回归。
