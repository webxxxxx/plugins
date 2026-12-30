# ADR-0075：WebXUI 全面迁移到 Vite + Svelte 5 + Tailwind，移除 A2UI/AOT

> 后续修订：ADR-0077 已移除标准工程模板的 Tailwind 依赖与配置；各阶段 prompt 的 Tailwind 强制要求已由 ADR-0123 清理。本文其余架构决策仍有效。

- 状态：Accepted（2026-12-28）
- 取代：ADR-0066 的发布构建链部分、ADR-0068 的 frontend 根/Node/AOT/functionCall/UiStore 决策；与 ADR-0070/0071/0072/0073/0074 的 Express/refine/槽位实现一并退役
- 关联：`plugins/webxui/src/standard_project.rs`、`plugins/webxui/src/main.rs`、`plugins/webxui/src/edit.rs`、`plugins/webxui/src/workbench/editor.rs`、`plugins/webxui/src/workbench/flows.rs`、`plugins/webxui/src/components.rs`、`plugins/webxui/src/ui_packs.rs`、`plugins/webxui/package/prompts/*`、`skills/webxui/SKILL.md`、WebXUI 源码 `src/`、`spikes/editor-prototype/`、`docs/frontend-standards.md`、WebXUI 源码 ADR-0015

## 背景

多次原型生成与 refine 失败显示：A2UI/Express 对 AI 的记忆负担高，布局能力受限于自研布局组件与 style token，`functionCall` 也是难懂的自有 action DSL；同时当前 QuickJS/AOT 全量重编译与编辑器/页面 JSON 的往返，让“AI 生成原型 → 编辑器调整 → AI 再改”变得脆弱。用户已确认放弃 A2UI/AOT 历史兼容，整个 WebXUI（简单 + 复杂项目）统一迁移到 Vite + Svelte 5 + TypeScript + Tailwind。

## 事实

- 复杂项目当前由 `standard_project::ensure_scaffold` 生成：`webxui/current.json` 页面源、`webxui/components/*.svelte` 项目组件、`build.sh` 只做 Rust 构建；标准本地发布在 `publish_app` 中调用 `export_site`（QuickJS AOT）写入 `package/payload/web`，`build.sh` 不碰 payload/web（ADR-0066/0068）。
- 标准工程与发布链当前不依赖 Node；Node 只允许开发/测试。现有 ADR-0068 明确“标准工程不放 Vite/package.json”。
- 编辑器是 `spikes/editor-prototype` 的 A2UI 编辑器；页面是 `current.json` snapshot，页面工具 `page_context/page_outline/page_apply/draft_*` 读写 snapshot；原型/G2 工件是页面哈希与 JSON。
- 前端 action 只有 `event` 和 `functionCall`（`setData`/`callComponent`/`openOverlay`/`closeOverlay`/`plugin.action`/`runActions`、宿主 `capability.invoke`/`flow.*`、组件命令），没有标准 Svelte 事件/模块 SDK；临时 UI 状态由 UiStore 通过 `callComponent` 读写。
- 内置组件本身是 Svelte 5（`src/components/*.svelte`），但通过 A2UI adapter/catalog 使用；项目组件的 `component.json` 采用 A2UI `catalog.props` 形状。
- 简单项目当前走插件 files 存储（`project_create`/`page_*`），无 workspace/标准 spk；复杂项目有 `.workbench`/需求/票据/git 与 worktree 流程。数据表、后端、发布、组件导入/UI Pack 入口是现有能力。
- 旧 A2UI 页面/项目不迁移；`D:\test` 的 todo 与 `req-0009` 文件保留但不再由新系统保证可用，todo 后续单独决定。
- [frontend-standards.md](../../docs/frontend-standards.md) 对 WebXUI 源码仓库前端（平台代码）规定：文件预算、只使用 runes、共享路由、状态单一所有者、a11y、性能预算、UI 测试；其适用范围是平台源码/编辑器，不是生成出来的用户项目页面。

## 决策

### 1. 范围与总体架构

1. 整个 WebXUI（simple + complex）统一为 **Vite + Svelte 5 + TypeScript + Tailwind**；移除 A2UI snapshot、Express/ops 作者 DSL、`functionCall`、UiStore、AOT/QuickJS 前端编译链。
2. 页面权威源为 `webxui/pages/*.svelte` 与 `webxui/components/*.svelte`；不再持久化 `current.json` 或第二份页面 JSON。`PageDoc` 仅为编辑器内存投影/只读缓存，从 `.svelte` 解析得到，不落盘为事实源。
3. 简单与复杂项目共用标准 spk 工程（`package/`、`src/main.rs` Rust 后端 + `state`、`webxui/` Vite 前端、`build.json`/`build.sh`），都要求 workspace 路径，共用 `publish_workspace` 与发布构建；简单项目只跳过 workbench/需求/票据/git 流程（见矩阵）。
4. Node 用于所有 WebXUI 的构建与预览/校验；运行时不需要 Node。标准项目 `build.sh` 先执行 Vite 生产构建并写入 `package/payload/web`，再构建 Rust 后端。复合/远程标准包同样使用项目内 Vite 产物，不再走 A2UI/AOT 导出；依赖旧 AOT 导出的路径随 AOT 删除，若后续需要新的导出能力另行开票。
5. 编辑器/预览校验由 Node 辅助进程（Vite + Svelte 编译器）执行；Node 不可用时明确报错并阻止预览/校验，不退回 A2UI/QuickJS。编辑器仍允许纯代码编辑，但未通过校验的保存不得进入预览/发布基线。

### 2. 工程目录与页面

1. `webxui/` 是自包含 Vite 工程根：`package.json`、`vite.config.ts`、`tsconfig.json`、`index.html`、`pages/*.svelte`、`components/*.svelte`、`lib/`、`tests/`；根 `src/` 只放 Rust 后端。不创建 `front/`。
2. 多页使用轻量客户端路由模块（无 SvelteKit、无 SSR）；路由表/路径是导航状态唯一来源，允许页面名/路径或 hash，但由共享路由模块生成，不在组件里硬编码；具体细节遵循 `frontend-standards.md` 的共享路由原则。
3. 标准项目脚手架生成 Vite/Tailwind/Svelte 目录与示例页面；项目组件放 `webxui/components/<Name>.svelte`，配套 `component.json`。

### 3. 编辑器

1. 新/改造 Svelte 原生编辑器由 simple/complex 共用；保留旧编辑器外壳中可复用的选择、拖拽、属性面板、层级树、撤销/重做、预览、AI provider/截图等模块，替换文档/运行时/A2UI 协议；不保留 A2UI runtime/editor fallback。
2. 页面允许任意 Svelte + Tailwind，也允许直接代码编辑；可视化编辑只对带 `data-wx-id` 锚点的节点生效，支持：选中/边框、拖拽移动/重排、复制/删除、属性面板、文本/class、布局面板、层级树、撤销/重做、diff、实时预览、选区 AI 修改。
3. 布局面板初始识别 Tailwind 布局类：`display`、`flex-direction`、`flex-wrap`、`justify-content`、`align-items`、`align-self`、`gap`、`padding`（及四边）、`width/height/min/max`、`flex/grow/shrink/basis`、`grid-cols/grid-rows/grid-flow`、`col-span/row-span`、`order`、`hidden`，以及 `sm/md/lg/xl` 下的这些类的响应式变体；外层另有 `className` 保留未知视觉 class。识别不到或不在白名单的布局 class 原样保留，编辑器不尝试改写；任意布局/定位/动画可放在 `{#each}`/`{#if}`/script 或原子组件中（代码模式）。
4. `{#each}`/`{#if}`/script/表达式不参与拖拽，按代码模式处理；不做任意节点的自由绝对定位/resize（可视化约束，不是 Svelte 源码限制）；需要定位/复杂布局时写入原子组件或代码模式。
5. 可视化编辑通过 Svelte AST/源码局部替换实现，只修改选中节点及其子树，保留 `<script>`、注释、无关代码和表达式；保存前运行 Svelte 编译 + 锚点/结构校验。代码编辑与 AI 编辑直接修改 `.svelte`，编辑器重新解析后继续可编辑。
6. `data-wx-id` 规则：
   - 命名由编辑器分配；页面内唯一；新增节点默认自动补全，AI/代码可不写 `data-wx-id`（由导入/保存校验器补全或分配）。
   - **只有编辑器的 Rename 命令可以改变已有 `data-wx-id`**，并原子更新编辑器内部引用；所有代码/AI 路径修改、删除、重复已有 id 都是校验错误。
   - id 只用于编辑器锚点、选中、拖拽、测试/DOM 定位，不作为运行时方法调用注册表；方法调用使用标准 Svelte `bind:this`/组件导出方法/宿主 SDK。
7. 编辑器首版必须保留核心闭环，并保留现有编辑器功能不缩水（含表数据/后端/发布入口）；已有功能允许分阶段迁移，但不得以“后续补”为由删功能；表数据/后端/发布继续保留现有工作台能力与入口，新前端通过现有/新宿主 SDK 接入。

### 4. AI 与宿主能力

1. AI 直接使用文件/代码工具读写 `.svelte` 页面与组件；不再以 PageDoc/ops/Express 作为 AI 输出；AI 修改后必须跑 Svelte 编译、锚点与结构校验。AI 写入约束：只新增/编辑页面或组件源码，不修改/删除已有 `data-wx-id`，不写入依赖旧 A2UI/弹窗 action 的代码；新节点由编辑器/校验器分配 id。
2. 宿主能力统一通过模块化 JS SDK（Vite alias/注入，例如 `@webxui/runtime` 或项目内生成模块）暴露：`invoke(capability, args)`、`flow.*` 等；由标准 Svelte 事件/组件调用。不提供全局 `window.wx`/`window.wxPage` 状态桥；后端 `state` 能力保留（load/save/delete/get/set/patch，原子写）。
3. 临时 UI 状态用 Svelte runes/状态 + sessionStorage（不使用 `writable` store；遵守 `frontend-standards.md` 的 Svelte 5 规则）；业务数据走后端 `state` 或业务后端能力。
4. 退役 `functionCall`/`runActions`/`setData`/`callComponent`/A2UI dataModel/UiStore 作者语法；`plugin.action` 等仍需的宿主能力通过 SDK 显式调用；编辑器可为常用动作生成标准 helper 调用/代码，不生成 functionCall IR。

### 5. 组件与 UI Pack

1. 内置、项目、导入与 UI Pack 组件统一为标准 Svelte 5 组件 + `component.json` 元数据；移除 A2UI adapter/`implementation.web`/`catalog` 旧形状。
2. 内置组件目录只收通用 UI 组件（布局、内容、表单、数据展示、反馈、浮层）；会话（`conversation`）分类等业务性组件不进入标准内置目录。会话组件（ApprovalList、CodeBlock、Composer、FilePreview、Markdown、Message、QuestionInteraction、Reasoning、ToolCall、Transcript）与平台集成类组件（ExtensionHost、PanelDock、PanelHost、FlowResult、CrudBlock、PluginView、Canvas、DragSource、Approve、UiStore）由项目组件或 UI Pack 提供，不随标准内置组件迁移。其余内置组件名称/能力保留并迁移，最终 catalog 完整；迁移可分批但发布前不得静默丢弃组件，缺失组件要有明确错误。
3. `component.json` schema v1（由组件作者/生成器维护，编辑器/属性面板/AI 指南读取；运行时不需要它）：
   - `format: "webxui.component/1"`、`name`、`title`、`description`、`entry`（相对 `.svelte` 文件）；
   - `props`: `{ [name]: { type, required?, default?, description? } }`；
   - `slots`: `{ [name]: { required?, description? } }`（对应 Svelte snippet/children）；
   - `events`: `{ [name]: { description?, args? } }`；
   - 归属：内置组件在 WebXUI 源码仓维护；项目组件由项目维护；UI Pack 组件由 pack 维护。构建/校验必须验证 `name` 唯一、`entry` 存在、组件文件可编译；不存在/非法的 manifest 阻塞导入/构建并给出明确错误。允许后续从 TS 类型生成 manifest，但落盘契约仍是 `component.json`。
4. UI Pack 功能保留，仅支持新的 Svelte 组件包格式（`component.json` + `.svelte` + assets）；旧 A2UI UI Pack 历史不兼容、不迁移；旧 `ui_pack_compile`/QuickJS pack 编译下线，改由 Svelte/Vite 编译；导入/UI Pack 入口保留现有能力，但“不回归”只指入口/工作流，不保证旧 pack 内容兼容。新包 manifest 为 `manifest.json`（`format: "webxui.ui-pack/1"`、`id`、`version`、可选 `title`/`description`、`components` 为组件目录相对路径数组）；每个组件目录含 schema v1 `component.json`、entry `.svelte` 与可选 assets，目录名与 manifest `name` 一致且包内 name 唯一。已安装包通过 `ui_packs` 索引（旧格式进 `rejected` 并提示重建），通过 `ui_pack_install` 把选定组件目录安装到目标项目 `webxui/components/<Name>/`，由项目 Vite 构建；插件不再暴露 QuickJS `ui_pack_compile`。

### 6. 原型/G2/工作台

1. 保留需求 → G1 → 原型 → G2 → 规格 → 开发 → 发布流程与工作台 UI；该流程仅适用于 complex 项目（见矩阵）。
2. 原型阶段 AI 直接在主工作区 `webxui/` 写/改 Svelte 页面与组件；编辑器打开同一份文件；不生成独立 A2UI 原型 JSON 工件。
3. G2 确认时提交工作区快照（git commit），写 `.workbench/prototype-confirmation.json`：至少包含 `schema:1`、`pageSourceHash`、`commit`、每页截图记录（page、route、viewport、screenshot 相对路径）、确认时间；截图存 `.workbench/prototype-screenshots/`。确认文件键名固定为 `schema`、`projectId`、`pageSourceHash`、`commit`、`confirmedAt`（RFC3339 UTC）、`confirmedAtMs`、`pages`（name/title/route）、`screenshots`（`{page, route, viewport: {name?, width, height}, screenshot}`，`screenshot` 为相对工作区的 `.workbench/prototype-screenshots/...png`）；页面路由采用 hash 路由 `#/<page>`，默认桌面视口 1280×900，截图文件 `<page>-1280x900.png`。`pageSourceHash` 是依赖闭包的确定性 SHA-256：对 `webxui/` 下所有影响页面的源码/清单/配置（至少 `pages/**`、`components/**`、`lib/**`、`package.json`、`vite.config.ts`、`component.json`）按相对路径排序后串接计算，排除 `node_modules/`、`dist/`、`.vite/`、构建缓存与 `tests/`；共享组件/配置变化必须改变 hash。截图由工作台预览服务用项目当前 Vite 预览页面，在固定页面路由与视口（默认桌面 1280×900；移动等 profile 按配置）截取，记录在确认文件；截图是人工/视觉基线，不参与 draft 判定。
4. 开发 worktree 从 G2 提交开；开发后页面源 hash 若与确认快照不一致显示 draft，不覆盖确认快照、不强制重走 G2；回贴变更说明。
5. A2UI 页面工具（`page_*`）、snapshot 工件、A2UI 原型流程退役；AI 使用文件/代码工具，工作台保留/新增预览截图、G2 确认、草稿 hash 检测等能力。

### 7. 清理、保留与旧项目

1. 直接在现有代码上改造，不建长期双轨；删除未使用的 A2UI snapshot/Express/ops 作者与校验/`functionCall`/UiStore/AOT/QuickJS 前端编译/adapters/`current.json` 页面工具/原型 JSON 工件/旧项目兼容代码/旧 UI Pack 编译器与格式。
2. 保留并改造：现有 Svelte 组件源码（改标准组件+manifest）、编辑器外壳的可复用 UI 模块（选择/拖拽/属性/层级/撤销/预览/AI provider/截图）、工作台/需求/G2/票据流程、数据表/后端/发布、组件导入/UI Pack 入口、Rust `state` 后端、标准 spk 发布/模板构建接口。
3. 旧 A2UI 页面/项目不兼容、不自动迁移、不保留旧 runtime/编辑 fallback；`D:\test` 的 todo 工作区与 `req-0009` 文件先保留但不再由新系统支持/保证可运行，旧 releases 不主动删除；平台改造完成后再单独决定 todo。
4. 跨仓库：平台 ADR 在 plugins 仓（本 ADR）；WebXUI 源码仓新增 ADR-0015 引用本 ADR 并同步源码术语；实现票据按各仓 issue tracker 流程开（plugins 用 GitHub Issues，webxui 源码仓用 `.scratch/` Local Markdown）。

## 简单/复杂项目流程矩阵

| 能力 | simple | complex |
| --- | --- | --- |
| 标准 spk 工程 + Vite/Svelte 构建 + 发布 | 是 | 是 |
| workspace 路径创建、共用 `publish_workspace` | 是 | 是 |
| Svelte 原生编辑器、预览、组件、表数据/后端/发布 | 是 | 是 |
| `.workbench`/需求/票据/G1–G4/原型 G2 | 否 | 是 |
| git 提交与 worktree 开发流程 | 否 | 是 |
| G2 页面源码 hash + 截图基线/draft 检测 | 否（直接编辑） | 是 |

## 取舍与边界

- 放弃 A2UI/AOT 历史兼容，换取标准 Svelte/Vite 生态与 AI 先验；旧 A2UI 项目需重建。
- 可视化编辑不是任意 Svelte 的通用结构化编辑器：只对 `data-wx-id` 锚点和静态结构做可视化操作，其余代码编辑/AI 编辑；复杂动态/定位放原子组件或代码模式。
- 平台源码/编辑器自身仍遵守 `frontend-standards.md`（runes、共享 router、单一状态所有者、a11y、性能预算、浏览器冒烟）；生成用户项目页面采用标准 Svelte/Tailwind，不强制套用平台内部 token 约束；编辑器/平台首屏预算与项目页面构建预算分别验收。
- Node 是 WebXUI 构建/预览/校验的前置条件，运行时无 Node；Node 不可用时明确失败，不退回旧链。
- 旧 A2UI UI Pack 不兼容；旧 tests/tools/页面工具随 A2UI 下线。
- 本次不迁移 `D:\test` todo/req-0009；旧 releases 保留，但旧项目不再保证运行。

## 验证方式

- ADR/GLOSSARY/技能/提示词更新；两个仓库术语与 ADR 无冲突引用。
- 脚手架测试：标准工程含 Vite/Tailwind/Svelte 文件、无 `current.json`/A2UI 页面源；`build.sh` 构建顺序 Vite → Rust；`publish_workspace` 不经 QuickJS/AOT。
- 编辑器/IPC 测试：`.svelte` 解析/局部编辑保留脚本与注释；`data-wx-id` 唯一且只有编辑器 Rename 可改；代码修改已有 id 校验失败；布局白名单/未知 class 保留。
- 组件/UI Pack：`component.json` schema/校验测试；旧 pack 拒绝；新 Svelte pack 编译/导入。
- 工作台：复杂项目原型/G2 提交源码 hash + 截图；改动后 draft 检测；simple 无 workbench 流程；需求→G1→G2 流程保留。
- 删除旧 A2UI/AOT 后全量 Rust/前端测试 + 真实浏览器冒烟通过；已回写实施结果与未解决次要项。

## 实施记录与验证（2026-12-28）

### 已落地

- 源码仓：删除 A2UI/AOT/QuickJS/旧编辑器/旧 UI Pack/旧 runtime 与旧测试；保留 Svelte 编辑器内核、60 个通用内置组件 + `component.json` + helper、设计 token 工具；`pnpm typecheck`、`pnpm test`（13 files / 75 tests）、`pnpm run build:editor` 通过。
- 插件仓：删除旧 A2UI 组件引擎/页面工具/旧编辑器/AOT/QuickJS UI Pack 编译器/旧组件与项目页资产；只保留标准 Svelte 能力（`svelte_files_list/read/write/build`、`svelte_components_list/component_manifest_write`、`ui_packs`/`ui_pack_install`、`preview_url`、`refine`、`publish_workspace`）与工作台/需求/决策/票据/G2/发布能力；工作台独立成为插件 UI 入口（`workbench.html`）。
- 标准工程：simple/complex 创建都用标准 Vite + Svelte 5 + Tailwind 工程 + 内置组件库 + 宿主 SDK（`webxui/lib/webxui/host-sdk.ts`）；`build.sh` 顺序 Vite → cargo；无 `current.json`。
- 编辑器：Svelte 原生编辑器（文件树/图层拖拽/属性/锚点 Rename/布局/源码/AI/预览/组件清单诊断），真实宿主打开 simple/complex 项目并保存预览通过。
- 组件/UI Pack：component.json schema v1 校验与构建拦截；新 UI Pack `webxui.ui-pack/1` 索引与安装，旧 A2UI pack rejected 并提示重建；60 个通用内置组件默认出现在项目组件目录。
- 原型/G2：原型直接写 `webxui/pages/*.svelte`（提示词与流程移除 prototype 工件/旧页工具）；G2 确认构建 + 预览截图 + git 快照 + `prototype-confirmation.json`（schema/pageSourceHash/commit/screenshots/confirmedAt），共享组件/配置变化后 draft 检测通过；工作台原型 tab 只剩 Svelte 页面列表、打开新编辑器、确认 G2 源基线。
- 发布：`publish_workspace` 改为标准工程发布（package/manifest 元数据 → template.build → store.publish → releases/<version>.json），工作台发布任务经后台任务执行。
- 文档：ADR/GLOSSARY/runbook/prompts/skills 更新；删除旧 A2UI 页面工具说明。

### 验证

- 插件 `cargo test`：126 passed（当前清理后工作台 + 新能力测试；旧 A2UI/AOT/QuickJS 测试随代码删除）。
- 源码 `pnpm test`：75 passed；`pnpm run typecheck`；`pnpm run build:editor`。
- 真实宿主冒烟：清理后插件 UI 入口/工作台项目列表/新编辑器 simple 构建预览（10/10）、UI Pack 新旧格式与安装（10/10，另修正 preview favicon 404）、工作台原型 G2 确认/截图/草稿（11/11）、simple 标准工程（10/10）、组件清单诊断（8/8）、内置组件库交付（10/10）。
- 发布冒烟：`publish_workspace` 对 simple 标准工程真实执行 template.build → store.publish → releases/0.1.0.json，发布任务 completed；simple 工作台发布按钮/弹框可用。
- 已清理内置组件注释/清单旧 A2UI 字样与 `data-a2ui-id` 兼容引用（改用 `data-wx-id`）；`D:\test` 旧文件按用户决定未改动。

## 纠正与恢复范围（2026-12-28，用户明确要求）

用户明确指出：**要求恢复原产品功能，包括 UI 样式 1:1 还原；只是替换编辑器核心，其它功能都要保持。** 前面实施记录中把表数据、资源、应用元数据、版本、片段、AI 会话、导入导出、发布/复合发布、原项目 UI 等随旧代码删除，属于错误扩大范围，不构成本 ADR 的决策。自本节起以“功能对等迁移”为准。

### 必须恢复/保留

- 项目页与工作台 UI 样式/入口按迁移前基线 1:1 还原；旧项目树、概览、发布弹框等布局与文案不缩水。
- 非编辑器功能全部恢复或在新标准 Svelte 工程上重建，能力名/参数/返回形状优先保持兼容：
  - 表数据：`table_add`、`plan_table_change`、`save_tables`、`plan_copy_table`、`list_public_tables` 及 `CrudBlock`/`SchemaFormField`/forms 能力。
  - 资源与应用元数据：`list_assets`/`get_asset`/`upload_asset`/`delete_asset`、`get_app_meta`/`save_app_meta`（图标、入口页、平台等）。
  - 版本/片段/AI 会话：`*_version`、`*_snippet`、`*_refine_session`、`get_refine_config`/`get_refine_asset`。
  - 导入导出：文件/项目导入导出、`.wxui`、项目/页面/源码/站点导出（新栈实现，不能以 A2UI 下线为由删除入口；旧 A2UI 格式不兼容需明确错误）。
  - 发布：`publish_plan`/`publish`/`publish_app`/`publish_project` 与复合 spk/flow/plugin 依赖装配、发布计划预览。
  - 应用壳：路由/页面状态/滚动/Tab 同步/离线队列等原 `host`/`router`/`service` 能力按需恢复（新栈实现）。
  - 组件：内置组件目录按迁移前基线恢复；会话/平台组件若与更早指令冲突，先恢复功能与 UI，再单独确认排除策略。
- 仅编辑器核心替换为新的 Svelte 原生编辑器（`.svelte` 页面源/锚点校验/局部源码编辑）；编辑器外壳 UI 与非编辑器功能不得因替换核心而删减。
- 所有恢复项需建立“迁移前能力 → 新实现”对照表，逐项补行为测试与真实浏览器冒烟；未完成项不得宣称迁移完成。

### 验证补充

- 插件能力清单逐项核对（迁移前 160 能力对照）；恢复能力有测试与浏览器冒烟。
- 项目页/工作台 UI 截图对照原版；`.wxui`/资源/表数据/版本/发布等关键流程真实宿主走查。
- 旧 A2UI/AOT/QuickJS 引擎仍已移除；只删除引擎专用实现，不删除承载产品功能的入口和数据模型。

## 最终范围确认（2026-12-28）

- 旧版 UI/交互完整 1:1 保留：项目页、工作台、编辑器外壳/面板/画布/按钮/弹窗/快捷键不重写。
- 只替换组件与画布编辑的底层实现：旧 A2UI snapshot/PageDoc/QuickJS/AOT/Express/functionCall 改为 Svelte AST + `.svelte` 源码编辑内核；不新增 bridge/双轨/旧数据兼容层，旧 UI 直接驱动新实现。
- 组件 tab 保留旧版完整目录，仅去掉 conversation 分类；其它组件（含平台集成类）保留。
- 其它产品功能入口保持旧版 UI，底层在新标准 Svelte 工程上重做；旧 `.wxui`/旧 snapshot 格式不兼容。
- AOT 已删除；不做旧项目数据兼容；simple 项目创建交互不变，内部自动分配工作区。

## 实施现状（2026-12-28 收口）

- 已删除插件 QuickJS 引擎、旧编辑服务、旧 UI Pack 模块/旧编译资产、旧 A2UI 预览路由、旧 payload 组件/演示/运行时目录；插件 cargo test 通过。
- 简单项目：标准 Svelte 工程创建/列表/表/资源/版本/导入导出（`webxui-svelte-project/1`）/AI refine 截图/标准发布均已真实宿主验证。
- 复杂项目：工作台旧 UI 保留，原型页面源码编辑、资源查询、发布准备、标准发布、导出均已切标准 Svelte 工程；`wb_project_export` 输出新格式；标准发布通过真实宿主验证并写 `releases/*.json`。

## 更新：需求级逐页原型确认（ADR-0137）

- 第 6 节中“项目级单一 `.workbench/prototype-confirmation.json`、人工 G2 确认”的部分由 ADR-0137 修订：一个页面就是一个原型，页面归属需求；逐页确认，需求最后一面确认后自动形成需求级 G2 快照 `.workbench/prototype-confirmations/<requirement_id>.json` 并推进 flow，不再有独立提交原型/G2 人工确认入口。
- 旧项目级确认文件保留为单需求迁移/兼容来源；多需求历史页面归属不明时不自动猜测。
- 编辑器：旧外壳（旧 Palette/Tree/PreviewControls/VersionHistory/EditorAsk/OpenFileDialog/ExportMenu/图标/旧样式）保留；底层为 `src/svelte-editor` Svelte 源码内核；预览选择/拖放/移动/删除/属性/代码/主题/线框桥接已接通；旧编辑器入口与旧运行时不再构建。
- 尚有清理债：源码仓旧 A2UI/runtime/旧编辑器死代码与旧测试；插件旧 `workspace_publish.rs` 装配与复杂旧 agent/editor 流程的 `current.json` 兼容骨架。活动产品链路已不依赖 A2UI/AOT/QuickJS 新写入或旧编辑器入口。

## A2UI/事件编辑追加（2026-12-28）

- 插件删除旧 A2UI 组件适配器 `components.rs` 内容与旧 `pages.rs` 页面存储；`components.rs` 只保留路径工具。旧文件/资源 A2UI 测试删除。
- 旧编辑器外壳接入无代码事件能力编辑：选择事件、搜索能力、填参数、生成 Svelte 事件处理器；详细事实见源码仓 ADR-0015 与 `.scratch/a2ui-cleanup-event-editor/`。

- 事件编辑器追加多步骤动作：一个事件可配置多个顺序能力调用，支持步骤增删、排序和逐步骤参数表单；生成单一 Svelte 事件处理器中的顺序 `await invoke`。

- 预览 bridge 增加 `webxui:mode`：编辑模式拦截点击并选中锚点，预览模式放行组件事件；对应源码 ADR-0015 的检查记录。

## Code review 修复（2026-12-28 追加）

- 插件移除 `payload/web/components` 空目录与 `main.rs` 的旧组件目录说明；bridge 交互模式判断保留预览/编辑双态并补充单元测试；ADR 中 handler 生成函数更正为 `buildEventHandler`（多步）/`buildCapabilityHandler`（单步兼容）。
