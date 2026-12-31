# ADR-0169：WebXUI 移动端交付工作台列表卡片化、评论展开与四阶段页签等宽

- 状态：Accepted（2026-12-31）
- 相关：WebXUI ADR-0032（编辑器调色板 SPK 页签后置）、插件 ADR-0167（WebXUI 手机端主从视图）
- 关联代码：`plugins/webxui/package/payload/web/{workbench.html,workbench.css,workbench-requirements.mjs,workbench-workitems.mjs,workbench-prototype.mjs,workbench.js}`、`plugins/webxui/package/payload/web/editor/**`（由源仓构建同步）、测试与 README

## 背景与用户要求

- 用户在手机端使用 WebXUI 复杂项目（交付工作台）时，需求、原型页面、开发票据、发布记录四个列表都出现横向滚动条，要求优化移动端显示。
- ticket 详情的评论区域当前有内部滚动条，用户要求不要滚动条、完整显示全部评论。
- 编辑器调色板的「SPK 组件」页签：用户先问是否可以去掉，随后确认**保留并放到最后**（见 WebXUI 仓 ADR-0032，不删除功能）。
- 用户同时要求“tab 四个平分空间”。由于 SPK 页签保留后编辑器调色板是五个页签，这里的四个 tab 指复杂项目交付工作台的四个阶段页签：需求、原型设计、开发、发布。

## 当前事实（2026-12-31）

- 交付工作台 `workbench.html` 的四个阶段列表都在 `.wb-tab-panel` 内；`workbench.css` 基础 `.wb-table { min-width: 520px }`、`.wb-tab-panel .wb-table { min-width: 620px }`，且 `.wb-table-wrap` / `.wb-tab-panel .wb-table-wrap` 都是 `overflow-x: auto`。390px 手机宽度可用内容区约 358px，因此四个列表都会出现横向滚动条。
- 列表行由 JS DOM 构建：`workbench-requirements.mjs`（标题/说明/状态/操作）、`workbench-workitems.mjs`（编号/标题/类型/状态/操作）、`workbench-prototype.mjs`（标题/页面名/状态/操作）、`workbench.js` 发布记录（版本/发布时间/状态/操作）；当前单元格没有移动端标签。
- `.wb-tabs` 是 flex 行，`.wb-tab` 无 flex 伸缩，`.wb-tab-spacer { flex:1 }` 把四个阶段页签按内容宽度挤在左侧，待办按钮靠右；移动端没有四等分规则。
- `.wb-comments` 当前是 `display:grid; max-height:320px; overflow:auto`，超过 320px 的评论在详情卡内滚动。
- 编辑器调色板源码在 WebXUI 仓 `spikes/editor-prototype/src/Palette.svelte`，当前五个页签顺序为组件列表、SPK 组件、插件、工作流、数据表；插件 payload `editor/**` 是该源码的构建产物，需要构建同步。真实宿主 `webxui.ui_packs` 返回 `packs: []`。
- 项目工作台移动端（`projects/app.css`，ADR-0167）已有自己的 ≤760px 主从布局；本 ADR 只改复杂项目交付工作台，不改该布局。

## 决策

1. **移动端列表改成卡片，不再横向滚动**：在现有复杂工作台 ≤720px 媒体查询中，隐藏 `thead`/`colgroup`，将四个 `.wb-tab-panel .wb-table` 的 `tbody` 改为纵向卡片网格；每行是独立卡片，单元格按块展示并按 `data-label` 显示字段标签；标题和操作区不显示标签，操作按钮右对齐。`wb-table-wrap` 移动端改为 `overflow: visible`、表格 `min-width: 0`，消除四个列表的横向滚动条；桌面端表格布局不变。各列表渲染器为需要标签的单元格补 `data-label`（如编号/类型/状态/说明/页面名/发布时间）。
2. **评论完整展开**：`.wb-comments` 移除 `max-height` 与 `overflow: auto`，评论列表按内容自然撑开，由详情页统一纵向滚动；保留评论之间的分隔与 Markdown 渲染。待办抽屉、弹框、需求阻塞列表等独立滚动区域不在本次修改范围。
3. **四个阶段页签在移动端等宽**：≤720px 时将 `.wb-tabs` 改为四等分网格加右侧待办按钮（`grid-template-columns: repeat(4, minmax(0,1fr)) auto`，隐藏 `.wb-tab-spacer`），四个 `.wb-tab` 去掉按内容宽度差异，文本居中；桌面端保留原有 flex + spacer 布局。这样四个阶段页签平分可用空间，待办按钮仍有独立触控区。
4. **编辑器调色板 SPK 页签只后置不删除**：同步 WebXUI 仓 ADR-0032 的构建产物（`Palette.svelte` 的 `TABS` 把 SPK 组件放最后）。保留 `UiPackPalette.svelte`、`ui-pack-controller.svelte.ts`、`src/editor/ui-packs.ts`、宿主 `uiPacks`/`uiPackInstall` 与插件 `ui_packs`/`ui_pack_install` 能力；不修改 AOT/catalog 行为。
5. **资源缓存与文档**：`workbench.html` 更新 workbench.css 的版本查询参数；WebXUI README 补充移动端列表卡片、评论完整显示、四阶段页签等宽与 SPK 页签顺序；验证分支和 main 构建安装。

## 取舍与边界

- 卡片布局会让移动端列表变高，但完整保留每行的所有操作，并消除横向滚动与看不到的列；桌面表格不受影响。
- 评论取消内部滚动后详情页会更长，这是用户要求的完整展示；仍由外层页面滚动。
- 四个阶段页签的等宽只在 ≤720px 生效；桌面端仍按视觉留白和待办按钮布局，避免大屏页签被拉伸得过宽。
- 保留编辑器 SPK 页签的全部功能与后端能力，只调整顺序；真实宿主当前没有已安装 UI Pack，因此本次以源码/构建产物与浏览器页签顺序验证。

## 验证方式

- 源断言/纯逻辑：`workbench-ui-test.mjs` 检查移动端卡片规则、`.wb-comments` 不再有 `max-height/overflow`、`data-label` 标记、四阶段等宽网格；编辑器相关 Vitest 检查调色板页签顺序（SPK 最后）和 UI Pack 页签行为保留。
- 真实浏览器（Edge CDP）：390px 宽度下四个工作台列表的 `.wb-table-wrap` 无横向溢出（`scrollWidth <= clientWidth`）、卡片可见；ticket 详情评论容器 `scrollHeight <= clientHeight` 且无内部滚动、长评论全部可见；四个阶段页签宽度相等且总额接近可用宽度；编辑器调色板 5 个页签，最后一项为 SPK 组件。1280px 桌面工作台表格布局不变。
- 构建/安装：WebXUI 仓 `pnpm run build:editor` 后由插件仓 `scripts/sync-editor.mjs --webxui <worktree>` 同步 payload；WebXUI 插件构建安装并核对安装产物。跑相关测试、typecheck、`git diff --check`，验证后回写 runbook。

## 实施与验证结果（2026-12-31，#254）

- 工作台：`.wb-comments` 移除 `max-height`/`overflow`；≤720px 的 `.wb-tabs` 改为 `repeat(4,minmax(0,1fr)) auto` 网格并隐藏 spacer，四个阶段页签等宽；四个列表的 `thead`/`colgroup` 隐藏、表格与行块化、`wb-table-wrap` 改 `overflow:visible`、表格 `min-width:0`，单元格按 `data-label` 展示；`workbench.css` 查询版本更新为 `0.3.211.4`。桌面断点外保持原表格和 flex 页签。
- 编辑器：WebXUI 源码仓提交 `efbc918`（ADR-0032）只把 SPK 页签从第二项移到第五项，UI Pack 控制器、组件、类型、宿主 API 与 `ui_packs`/`ui_pack_install` 全部保留；插件侧通过 `sync-editor.mjs` 同步构建产物，旧的 `svelte-HNYupvOb.js` 替换为新产物 `svelte-v2Z6nXnW.js`，顺序为 `component,plugin,flow,table,spk`。
- 自动化：WebXUI 源码相关 Vitest **6 passed**，全量 `pnpm test` **200 files / 1480 passed**，`pnpm run typecheck` 通过，`pnpm run build:editor` 成功；插件 `workbench-ui-test.mjs` **58 passed**，相关 JS `node --check` 通过，`git diff --check` 通过；插件 Rust 全量 **255 passed**，两个时序用例在并行全量下超时、单独重跑均 **1 passed**（与 ADR-0034 / runbook 既有基线一致）。
- 真实宿主分支（WebXUI 0.3.211，PID **4624**）：Edge CDP 9 项检查全部通过、无运行时错误。390×844 下四阶段页签宽度均为 **76.3px**（maxDelta 0、无横向溢出），需求/原型/开发/发布列表 `wrapOverflow=visible`、表格 `min-width=0`、`wrapScrollWidth=wrapWidth=366`、各有标签且无横向滚动；ticket 详情 4 条评论 `maxHeight=none / overflow=visible / clientHeight=scrollHeight=4290`，无内部滚动；1280×900 桌面表格恢复 `display=table`、`min-width=620px`、`thead` 可见、`wb-tabs` 仍为 flex。编辑器调色板 5 个页签顺序为“组件列表、插件、工作流、数据表、SPK 组件”，SPK 页签仍存在。
- 分支构建：WebXUI SPK **13,078,528 B**（sha256 `9dd1e6a6…b593c17f`），安装二进制 `3aecbcf3…4cd9d854` 与 `out/webxui.exe` 一致；临时验证目录已清理。
- 合并后 main（`3bd86aa`）：重建并安装 WebXUI 0.3.211 SPK **13,060,096 B**（sha256 `83c3ddc9…a07ac6b6`）；安装二进制 `c7dfea66…023d21c4` 与 main `out/webxui.exe` 一致（前端 payload 改动不改变二进制哈希），WebXUI PID **18856**；安装资源确认 `.wb-comments` 无高度/overflow 限制、移动端四等分页签 CSS 与编辑器 `component,plugin,flow,table,spk` 顺序均已生效。WebXUI 源仓 `efbc918` 已推送。
