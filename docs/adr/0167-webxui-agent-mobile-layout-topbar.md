# ADR-0167：WebXUI 手机主从视图与 Agent 移动端顶栏侧栏入口

- 状态：Accepted（2026-12-31）
- 相关：ADR-0148（工作台启动不再自动跳编辑器）、ADR-0165（WebXUI 项目工作台与模板）
- 关联代码：`plugins/webxui/package/payload/web/{index.html,projects/app.css,projects/app.js,projects/tree-fold.js}`、`plugins/agent/package/payload/web/{agent.css,agent.js,agent-icons.js}`、对应 UI 测试与 README

## 背景与用户要求

- 用户反馈 WebXUI 移动端布局错误：当前项目列表与主窗口上下叠放，要求先只显示项目列表，点击项目/页面后再显示主窗口；桌面端仍保持左侧项目树、右侧主窗口的左右布局。
- 用户反馈 Agent 移动端侧栏折叠按钮是单独悬浮的图标，不好看；要求图标融入顶栏，并指出侧栏展开后的 `×` 图标不合适，应换成面板展开/收起类图标。用户随后明确：Agent 的展开图标应与当前 DSH 侧栏展开图标一致（不是 WebXUI 的箭头图标）。

## 当前事实（2026-12-31）

- WebXUI 工作台在 `projects/app.js` 中以 `.app.is-tree-collapsed` 记录是否收起项目树；`projects/tree-fold.js` 负责切换该 class、同步 `#tree-collapse`/`#tree-expand` 的 `aria-expanded`。`#tree-collapse` 在侧栏顶栏，`#tree-expand` 在主窗口顶栏；桌面端 `.tree-toggle{display:none}`。
- 手机断点（`max-width:760px`）下，`projects/app.css` 把 `.workspace` 改成 `flex-direction:column`，侧栏 `max-height:44dvh` 在上、主窗口在下，二者同时可见；`is-tree-collapsed` 时隐藏侧栏并在主窗口顶栏显示展开图标。
- `selectSimpleGroup`、`selectComplex`、`selectPage` 选中后已在手机端调用 `treeFold.set(true)`；`selectProject`、`selectTable`、`newTable` 未调用，因此项目/数据表入口仍停留在上下布局。`boot()` 只有在恢复出页面选择时才收起项目树，普通打开时不会进入“先列表”状态。
- Agent 前端由 `index.html` 的 `[data-agent-id="sidebar"]`（顶部 `.agent-brand-row` 含品牌图标、品牌文字和主题按钮）与 `[data-agent-id="main"]`（`[data-agent-id="header"]` 含标题列和动作区）组成。
- Agent `ensureMobileUi()` 动态创建 `.agent-mobile-sidebar-toggle` 并 `append` 到 `document.body`；`applyMobileLayout()` 在侧栏开合时把该按钮图标在 `sidebar`（面板图标）和 `close`（`×`）之间切换。移动端 CSS 将其设为 `position:fixed; top:calc(8px + safe-area); left:10px; z-index:105`；为避让悬浮按钮，主窗口顶栏 `padding-left:50px`，侧栏 `padding-top:calc(46px + safe-area)`。侧栏展开时 `main` 被 `display:none !important` 隐藏。
- Agent 的图标来自 `ICON_PATHS`；`iconSvg(name,size)` 输出 24×24 stroke SVG。现有顶栏动作按钮是透明背景、无边框、约 30px 的图标按钮；侧栏品牌行同时有主题切换图标。
- 当前运行的 DSH 0.4.0-rc.1 在 `@deepseek-ai/dsh-client-ui-sidebar` 的 `SidebarRoot.tsx` / `HeaderLeadingControls.tsx` 中使用 `IconPanelLeftOutlineRegular` 作为侧栏展开/收起图标；其 `@deepseek-ai/dsh-client-ui-primitives` 的 `panel-left-outline` 定义是 16×16 圆角面板 + 竖分隔线（无箭头），展开和收起状态复用同一图标。

## 决策

1. **WebXUI 移动端改为单屏主从切换，桌面布局不变**
   - 默认（未选中）只显示侧栏，主窗口隐藏；选中项目、复杂项目/阶段、简单分组、页面、数据表或新建数据表后，在手机端只显示主窗口（复用 `.is-tree-collapsed` 作为“进入主窗口”状态）。主窗口顶栏左侧的按钮改为“返回项目列表”，图标改为面板 + 左向箭头；侧栏顶栏原有收起按钮在新流程下冗余，移除。
   - 桌面端不放宽任何 CSS：仍同时显示侧栏与主窗口；手机端一次只显示一栏，避免窄屏上下分栏互相挤压。
   - 普通启动在手机端总是先显示项目列表（保留上次选择只用于主窗口内容），显式带 `?file=` 的深链直接进入主窗口；删除侧栏折叠按钮后，`tree-fold.js` 只负责“返回列表”以及把焦点交给项目树首行/新建按钮。
   - 空状态文案改为不依赖“左侧”的表述。
2. **Agent 移动端侧栏按钮融入所在顶栏，图标使用 DSH 同款 panel-left-outline**
   - 单一按钮实例在两种状态间移动父节点：聊天区可见时置于 `[data-agent-id="header"]` 左侧；工作区可见时置于 `[data-agent-id="brand_row"]` 左侧。移动前后保持同一按钮、同一监听器，移动时如按钮持有焦点则恢复焦点。
   - 图标使用与 DSH 侧栏展开按钮一致的 `panel-left-outline`（Agent 的 `sidebar` 图标按 24×24 视图等比套用 DSH 的圆角面板 + 竖分隔线几何）；展开/收起两态共用该图标，移除 `×` 与箭头写法。按钮沿用顶栏图标按钮的透明底、无边框、悬停/聚焦高亮样式，不再设置 `position:fixed`、`z-index` 或阴影。
   - 为遵守 `agent.js` 存量超预算文件只减不增的约束，把 `ICON_PATHS` 与 `iconSvg()` 抽到 `agent-icons.js`；`agent.js` 行数从 9874 降到 9811，DSH 面板图标定义随图标模块进入构建产物。
   - 移除主窗口顶栏的 50px 左侧避让内边距、侧栏的 46px 顶部避让内边距；侧栏品牌行在手机端采用与主窗口顶栏一致的内边距和高度节奏，并在暗色主题下保留亮色图标与悬停对比。
   - 真实宿主验收发现移动端主窗口顶栏作为 flex 子项会被长消息压缩到约 26px，导致新的顶栏按钮溢出；给 `[data-agent-id="header"]` 补 `flex: 0 0 auto`，使顶栏稳定保持约 49px 且按钮完整落在其中。
   - `body.agent-mobile-sidebar-open` 继续负责两栏显隐；切换/新建会话自动收起侧栏后，按钮自动回到聊天顶栏。
3. **不改变数据与接口**：不新增插件能力或参数，不改 localStorage 选择结构、服务端状态、构建/发布流程与版本号；桌面端行为和既有对话/项目功能不做无关改动。

## 取舍与边界

- 移动端单屏主从意味着列表和主窗口不能同时查看，返回列表需要额外点击一次顶栏返回按钮；这是窄屏下获得可用触控宽度和清晰层级的代价。桌面端保留同时可见的两栏。
- Agent 移动端把按钮放入两个顶栏容器，需要移动同一个 DOM 节点而不是创建第二个按钮；这避免了重复 id、监听器和测试/辅助技术看到两个同功能控件，但 `applyMobileLayout()` 必须同时负责归位。
- 侧栏展开与收起时按钮都显示 DSH 同款 `panel-left-outline`；不是原来的 `×`，也不使用 hamburger 或第二套镜像箭头，以便和 DSH 的面板图标语言一致。
- 不提升插件版本；只更新构建产物与文档。真实宿主截图使用安装后的包验证，临时文件按任务目录清理。

## 验证方式

- WebXUI 自动化：新增/更新纯逻辑或源断言覆盖手机端 `.stage` 默认隐藏、`.is-tree-collapsed` 显示主窗口并隐藏侧栏、桌面不触发该规则；覆盖 `selectProject`/`selectTable`/`newTable`/`selectSimpleGroup`/`selectComplex`/`selectPage` 进入主窗口以及普通启动先列表。真实 headless Edge 在 390px 与 1280px 宽度下检查初始列表、点击项目/页面进入主窗口、返回列表，以及桌面左右布局同时可见并截图。
- Agent 自动化：`plugins/agent/tests/ui-dom.test.mjs` 手机用例检查按钮在 `header`/`brand_row` 内、不是 fixed、图标路径等于 DSH `panel-left-outline`（同时不是 `close`）、顶栏 `flex-shrink:0` 且无 50px 左内边距、暗色/设置等既有行为不回归；桌面不显示移动按钮。真实 headless Edge 在 390px 下检查聊天顶栏按钮、打开侧栏后的品牌行按钮及截图。
- 回归：运行相关 JS/UI 测试与构建产物检查；在真实宿主安装分支包后按上述宽度验收，再合并 main、重建安装并复验。
- 文档：更新 WebXUI/Agent README 的移动端说明、本 ADR 与本任务 runbook 小节；验证结果回写。

## 实施与验证结果（2026-12-31，#252）

- WebXUI：`index.html` 移除侧栏 `#tree-collapse`，主窗口顶栏按钮改为“返回项目列表”并用面板 + 左向箭头；手机端默认只显示全宽项目列表，选中后经 `.is-tree-collapsed` 只显示主窗口；`selectProject`/`selectTable`/`newTable` 等选择入口补齐进入主窗口，普通启动先列表，`?file=` 深链直接进主窗口。`workbench-ui-test.mjs` **57 passed**；`node --check` 通过。
- Agent：单一 `.agent-mobile-sidebar-toggle` 在 header/brand row 间移动；图标改为 DSH 0.4.0-rc.1 `IconPanelLeftOutlineRegular` 对应的 `panel-left-outline` 几何（24×24 等比）；图标代码抽到 `agent-icons.js`。`ui-dom.test.mjs` 本次新增的手机用例与桌面隐藏按钮用例在跳过 main 既有失败后均通过；`node --check` 通过。全量 UI DOM 仍受既有 `running state sync` 和 `md expected true` 基线失败影响（ADR-0034）。`node tools/size-lint.mjs --report`：`agent.js` **9811**（原 9874）、`agent-icons.js` **74**，未新增违规文件。
- 分支真实宿主：WebXUI 0.3.211 PID **17808**、Agent 0.41.153 PID **6560**。Edge CDP 在 390×844 与 1280×900 验证 10 项全部通过、无运行时错误：WebXUI 初始列表（sidebar=390、stage hidden），点击项目 → 主窗口（stage=390、back 可见），返回列表并聚焦首行；桌面 sidebar 320 + stage 960 左右并排。Agent 手机上主视图按钮在 49px 顶栏内（12,9 32×32，非 fixed，padding-left 12px），展开后按钮移入品牌行、图标路径精确等于 DSH panel-left 路径且两态一致，暗色透明底无边框，桌面隐藏移动按钮；相关 JS 均通过 `node --check`（WebXUI app.js/tree-fold.js、Agent agent.js/agent-icons.js）。
- 分支构建：WebXUI SPK **13,074,432 B**（sha256 `480f9136…ad08e794`），Agent SPK **12,327,424 B**（sha256 `73603c14…ef7471a5`）；安装二进制 `457eae06…29fef30a` / `663f85c4…ad9bf70a`。临时验证目录与测试项目未写入宿主数据。
- 合并后 main（`27ddf46`）：重建安装 WebXUI SPK **13,056,000 B**（sha256 `a7f0486c…59934368`）、Agent SPK **12,317,696 B**（sha256 `b0a6d998…8ed692ff`）；安装二进制 `c7dfea66…023d21c4` / `a9477abf…77976555` 分别与 main `out/webxui.exe`、`target/x86_64-pc-windows-msvc/release/agent.exe` 一致，WebXUI PID **18992**、Agent PID **3352**；安装后的 `agent-icons.js` 含 DSH panel-left 路径，WebXUI 安装资源含 `返回项目列表` 与 `.app.is-tree-collapsed .stage`。
