# ADR-0171：WebXUI 工作台“待办”抽屉全屏展开

- 状态：Accepted（2026-12-31）
- 相关：ADR-0015（工作台 UI）、ADR-0169（WebXUI 移动端工作台列表与页签）
- 关联代码：`plugins/webxui/package/payload/web/{workbench.html,workbench.css,workbench.js}`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景与用户要求

用户要求：“webxui待办要全屏展开”。确认目标是复杂项目工作台右上角“待办”按钮打开后的决策待办抽屉，不是 `test` 项目的 WebXUI 待办应用。

## 当前事实（2026-12-31 真实页面核对）

- `workbench.html` 在页面底部放置 `<aside class="wb-todo-drawer" id="wb-todo-drawer" hidden aria-label="决策待办">`，内部依次为固定头部（标题、数量、关闭按钮）、待处理/历史分段筛选、`#wb-decisions` 列表和空态文案。
- `workbench.css` 顶部旧块（约 56 行）把 `.wb-todo-drawer` 设为 `position: fixed; top: 0; right: 0; bottom: 0; width: min(440px, 100vw); border-left: 1px; box-shadow: -12px 0 32px ...; z-index: 100`；后面待办 Sheet 块（约 990 行）再次设置 `width: min(440px, 100vw); padding: 0; overflow-y: auto`。因此它在宽屏上是右侧抽屉，在 ≤440px 视口上才是全宽。
- 真实宿主 `webxui` 0.3.211 页面（Edge CDP，项目 `proj-36c45b3695d9`）：
  - 1280×900 点击“待办”后，抽屉矩形为 `x=825, y=0, width=440, height=900`，计算样式为 `position: fixed`、`right: 0`、`borderLeftWidth: 1px`、`boxShadow: ...`，页面 `bodyScrollWidth=1265`。
  - 390×844 下抽屉矩形为 `x=0, y=0, width=390, height=844`，即移动端已是全视口。
- 打开/关闭由 `workbench.js` 通过 `hidden` 与 `aria-expanded` 切换；关闭按钮与 Escape 均可关闭；历史列表分页监听抽屉自身的 `scroll` 事件（`todoDrawer.scrollTop + clientHeight >= scrollHeight - 96`），不依赖抽屉宽度。`updateTodoBadge`、`renderDecisionList` 与筛选逻辑都不读取抽屉尺寸。
- 基线页面“待办”按钮为 `待办 0`，抽屉数量显示 `待处理 0 · 历史 8`，历史 tab 已有可展示的已解决待办。

## 决策

1. 待办抽屉打开时覆盖整个工作台视口：`position: fixed; inset: 0; width: auto; max-width: none`，去掉左侧边框与阴影。宽屏（含 1280px）不再保留 440px 侧边限制；移动端保持全视口。
2. 保持现有 DOM 结构与全部行为：头部 sticky、标题/数量/关闭、待处理/历史筛选、空态、待办卡片、提交/跳过/重开、pending 角标、Escape 关闭以及历史滚动分页均不变；不新增全屏入口或第二套待办视图。
3. 不改变 `workbench.html` 里抽屉相对页面的位置与 `z-index`；全屏后仍由 `hidden` 控制显示，不引入遮罩层或对 body 的滚动锁定。
4. 更新 `workbench.css` 的 HTML 查询版本到 `0.3.211.5`，并补 `workbench-ui-test.mjs` 源断言锁定全屏 CSS 与保留的抽屉结构。

## 取舍与边界

- 全屏后待办列表在桌面端会使用完整视口宽度，而不再是与主内容并排的 440px 侧栏；这是用户明确要求的“全屏展开”。不额外限制内容最大宽度，避免出现在 1280px 屏幕上仍只占窄列的情况。
- 移动端基线已是全宽全高，本次主要改变宽屏/平板上的侧边抽屉形态，并统一去掉侧边边框和阴影。
- 不改决策数据、后端能力、待办筛选语义与历史分页接口；不改 `test` 项目的待办应用。

## 验证方式

- 自动化：`workbench-ui-test.mjs` 检查 HTML CSS 版本、`.wb-todo-drawer` 的全屏规则（`position: fixed; inset: 0; width: auto; max-width: none`、无左边框/阴影）与待办 DOM/JS 既有控制保持不变；`node --check`、`git diff --check`。
- 真实宿主（分支安装）：Edge CDP 在 1280×900 与 390×844 打开工作台并点击“待办”，断言抽屉矩形与视口一致（x=0/y=0/width=viewport/height=viewport）、计算样式无宽度上限/边框/阴影、`position=fixed`、`inset` 全 0、页面无横向溢出、头部 sticky、数量与空态/历史列表可见；点击历史 tab 能加载历史项，关闭按钮与 Escape 能关闭；无运行时错误。
- 构建并替换安装 WebXUI 插件，核对安装资源；合并后 main 重新构建安装并记录版本/哈希/进程号；更新 ADR、runbook 并关闭 issue。

## 实施与验证结果（2026-12-31，#256）

- 实现：`workbench.css` 基础 `.wb-todo-drawer` 改为 `position: fixed; inset: 0; width: auto; background: var(--wx-color-bg); z-index: 100`，待办 Sheet 块改为 `width: auto; max-width: none`，移除 `min(440px, 100vw)` 宽度上限、左边框和阴影；`workbench.html` 仅把 CSS 查询版本更新到 `0.3.211.5`，未改 DOM 与 `workbench.js`。保留 sticky 头部、待处理/历史、空态、角标、关闭、Escape、历史滚动分页。
- 自动验证：`workbench-ui-test.mjs` **59 passed**（新增 todo drawer 全屏 CSS 与保留控件断言）；相关 JS `node --check`、`git diff --check` 通过；WebXUI Rust 全量 **255 passed**，两个并行时序用例（`dev_run_wakes_on_ticket_completion_before_fallback_interval`、`dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat`）在全量下失败、单独重跑各 **1 passed**，与既有基线一致。
- 真实宿主（分支安装）：WebXUI 0.3.211 PID **14832**；Edge CDP 在 1280×900 与 390×844 共 **11 项全部通过**、无运行时错误。1280×900 下页面内容视口为 **1265×900**（15px 滚动条），抽屉矩形 `x=0/y=0/1265×900`，`position=fixed`、四边 0、`width=1265px`、`maxWidth=none`、`borderLeftWidth=0px`、`boxShadow=none`；390×844 下矩形 `0,0,390,844`。两尺寸均头部 sticky、无横向溢出、数量 `待处理 0 · 历史 8`、空态正确；历史 tab 加载 **8 条顶层历史决策**（含嵌套问题共 24 个 li）且可见；关闭按钮与 Escape 均关闭并恢复 `aria-expanded=false`。截图确认桌面历史列表铺满全宽、移动端保持全宽。
- 分支包：WebXUI SPK **13,078,528 B**（sha256 `2c20e48f…da334d18`），安装二进制 `28eecd6f…55d1b09c` 与分支 `target/x86_64-pc-windows-msvc/release/webxui.exe` 一致；安装 `workbench.css` 与分支文件 SHA-256 一致。
- 边界：全屏指工作台内容视口（不含浏览器/系统滚动条占位）；桌面端内容不再加最大宽度，列表与决策卡片铺满全宽，这是用户明确要求的取舍；移动端基线已是全视口，本次统一去掉侧边边框/阴影。未改 `test` 项目待办应用、后端数据与接口。
- 合并后 main（`4d64e9d`）：重建并安装 WebXUI 0.3.211 SPK **13,060,096 B**（sha256 `a4ca657c…7039e0a3`），安装二进制 `c7dfea66…023d21c4` 与 main `target/x86_64-pc-windows-msvc/release/webxui.exe` 一致，WebXUI PID **19028**；安装后的 `workbench.css`（SHA-256 `538f1026…f5fa68a4`）与 `workbench.html` 与分支真实浏览器验证版本完全一致，安装资源含 `inset: 0`、`max-width: none` 与 `workbench.css?v=0.3.211.5`。
