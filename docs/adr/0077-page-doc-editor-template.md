# ADR-0077：标准项目接入 PageDoc 直渲染编辑器并移除 Tailwind 模板

- 状态：Accepted（2026-12-28）
- 关联：issue #186、ADR-0076、源码仓 ADR-0016
- 后续：ADR-0123 清理各阶段 prompt 与脚手架说明中残留的 Tailwind 强制要求。
- 范围：`plugins/webxui/src/standard_project.rs`、`plugins/webxui/scripts/sync-editor.mjs`、`plugins/webxui/package/payload/web/editor/`

## 背景

源码仓已经把旧编辑器外壳接到 `svelte.html` 入口：App 内部以 PageDoc 编辑，文件边界用
`svelte_file_read/write` 和 PageCodec 直接读写 `.svelte`；预览/画布共用 PageRenderer，
不再依赖 iframe 构建链。插件当前同步的还是新 AST 编辑器产物，标准项目模板页仍是
Tailwind + 原生 HTML（`<main>`、`<button onclick>`），`PageCodec` 无法把它解析成
PageDoc，打开编辑器时会加载失败。

## 事实

- 旧编辑器入口的构建在 `.scratch/editor-dist`，同步脚本为
  `plugins/webxui/scripts/sync-editor.mjs`；脚本会把 `./assets/` 改成
  `editor/assets/`，目前还会删掉 `icons-sprite.svg` / `icons-index.json`，但旧编辑器
  通过 `ensureIconSprite` 在 `editor/` 下读取这两个文件。
- `standard_project.rs` 的 `HOME_SVELTE` 是 Tailwind 原生 HTML；`VITE_CONFIG_TS`
  引入 `@tailwindcss/vite`；`APP_CSS` 以 `@import "tailwindcss"` 开头；脚手架在
  `webxui/package.json` 写入 tailwind 依赖。
- 新编辑器入口（AST/源码编辑器）仍在插件 `package/payload/web/editor/`，插件路由
  通过 `editor/svelte.html` 提供；换掉该产物即替换编辑器入口。
- 源码仓旧编辑器入口的构建产物目前仍包含旧 A2UI runtime 依赖（只用于尚未迁移的
  refine/UI Pack 等旧功能），这是后续清理项，不代表继续保留 A2UI 页面格式。

## 决策

1. 用源码仓旧编辑器入口构建产物覆盖插件 `payload/web/editor/`；`sync-editor.mjs`
   保留 `icons-sprite.svg` 与 `icons-index.json`，只清理 demo/embed 临时文件。
2. 标准项目 `home.svelte` 改为 PageCodec 可往返的页面：内置组件 `Column`/`Text`/
   `TextField`，`data-wx-id="root"` 根节点，原生 CSS（组件自带），数据绑定使用
   `bind:value={data.name}`。
3. 移除新标准项目模板的 Tailwind：`webxui/package.json` 不写 `tailwindcss` /
   `@tailwindcss/vite`，`vite.config.ts` 只用 `@sveltejs/vite-plugin-svelte`，
   `app.css` 只保留 tokens/responsive/interactions 入口，`APP_SVELTE` 和
   `INDEX_HTML` 不再使用 Tailwind class。
4. 不改已有项目磁盘模板；模板只影响新脚手架。旧页面（Tailwind/原生 HTML）需要
   人工或后续转换才能进入旧编辑器，不静默重写。

## 验证

- `cargo test standard_project` 断言 home 模板含 `data-wx-id="root"` 与数据绑定、
  模板不写 tailwind 依赖/配置。
- 真实宿主（本机 svcd + 插件）新建标准项目，浏览器打开编辑器，修改属性并保存，
  确认 `.svelte` 页面写回。

## 结果（2026-12-28）

- `cargo test standard_project` 3 项通过；插件打包 `plugin-tools build` 成功
  （525 files，unsigned），本机 `svc install --strategy replace` 并重启后
  `webxui` 版本 0.3.210 运行。
- 通过宿主 `wb_project_create` 新建 `real-host-smoke2`；新模板
  `home.svelte` 已由 PageCodec 加载，旧编辑器入口从真实宿主 URL 打开。
- 浏览器（Edge + playwright-core）在真实宿主中选中 `home-title`，把 `text`
  改为「真实宿主标题」；自动保存把修改写进磁盘
  `.scratch/real-host-smoke2/webxui/pages/home.svelte`，同时保留
  `bind:value={data.name}`。
- 该项目的 `svelte_build` 成功（`stage=build`、`ok=true`），预览服务
  `/svelte/real-host-smoke2/` 返回 200。
- 插件全量 `cargo test`：176 通过，1 项失败
  `workbench::tests::dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat`
  （workbench 重试路径，与本次 standard_project/payload 改动无关，未在本票修）。
- 已知限制：PageCodec 只接受 PageCodec 规范的静态数据状态（模板中的
  `$state({"name": ...})` 使用引号）；旧模板用无引号对象键
  `$state({ name: ... })` 时会被拒绝。旧模板/手写任意 Svelte 页面仍需后续放宽
  或走源码回退；模板不迁移已有项目。
- 源码仓删除新 AST 编辑器与 AOT 工具链后，已再次同步编辑器构建到 payload、重建
  插件并安装（0.3.210），真实宿主浏览器冒烟再次通过；旧编辑器 payload 仍包含尚未
  清理的 A2UI runtime（refine/UI Pack/草稿等），这是源码仓票 05 的后续工作。
- 追加（2026-12-28）：源码仓把旧 App 的 refine 改源码模式、草稿改 PageRenderer、
  editor-runtime 改 catalog-only 后，活动编辑器入口 bundle 不再含 A2UI runtime 标记；
  payload 已再次同步并重打包/安装。真实宿主再次通过编辑保存 `.svelte`、`svelte_build`
  与预览 200；插件全量测试仍是 176 通过/1 项无关 workbench 重试失败。
- 追加（2026-12-28 最终清理）：源码仓完整 `vitest run` 173 文件 / 1341 项通过，活动
  编辑器与插件 payload 中旧 A2UI runtime 标记为 0；旧 `src/a2ui`/`src/runtime`/
  `src/edit-core`/`src/ui-pack`/旧 preview 已删除。插件 `sdk/page-action.ts` 补齐本地
  能力地址（`webxui.data.set`、`webxui.overlay.open|close`）与能力结果写回，PageCodec
  在需要时给 `createPageAction([...], data)` 传 `data`；临时 SDK 冒烟验证数据写入、
  浮层关闭事件与结果写回通过。payload 再次同步、`plugin-tools build` 成功并以
  `svc install --strategy replace` 重装；真实 Edge 宿主再次完成打开、编辑标题、磁盘
  保存、`svelte_build` 成功与预览 200；`cargo test standard_project` 3 项通过；插件全量 `cargo test` 随后复跑为 177 通过、0 失败。
- 追加（2026-12-28 晚，PageCodec/最终页补全）：源码仓新增 `src/page-sdk/` 作为
  最终页 SDK 源码（`host-sdk.ts`、`page-action.ts`、本地地址常量、4 项单测），插件
  `scripts/sync-svelte-kit.mjs` 改为从 `src/page-sdk/` 同步 SDK，并把 70 个内置
  组件重新同步进 payload（含 `Tabs.svelte` 正常模式支持 `panel` snippet）。源码
  PageCodec 已支持只读动态 props、`visible` 布尔/路径、children 数据模板与
  Tabs/Accordion/Carousel 面板 snippet。payload 再次同步、重打包、`svc install
  --strategy replace` 重装；真实 Edge 宿主再次完成打开、编辑标题、磁盘保存、
  `svelte_build` 与预览 200。
- 追加（2026-12-28 深夜，资产/预览/发布）：标准项目资产改为 `webxui/public/assets`，资源接口返回相对 `assets/<stored>` 并由编辑器解析器/预览 public 回退支持；移除预览 HTML 注入的旧编辑器 bridge（首页预览不再显示 hover 边框/手柄）；简易发布对话框移除精简/完整包形态，依赖改由 `package/manifest.json` `dependencies` 声明（新脚手架默认空数组）。源码 180 文件 / 1381 项通过。
- 追加（2026-12-28 深夜，Table 选择修复）：填充空串占位选中 key 不再被 Table 视为真实选择；旧项目内置 Table 只升级仍含旧实现片段、未被用户改写的文件。修复 CrudBlock 展开页编辑保存报 `turso.update: NOT_FOUND`（key.id 为空）的问题；真实项目实测 `turso.update` 200、affected=1。
- 追加（2026-12-28 深夜，收口）：标准 kit 复制 `forms/host/service` 并在构建/绑定时补齐；框架 SDK 变化时覆盖更新；`svelte_file_delete` 支持页面删除；旧 page API 从编辑器适配器移除；UI Pack/旧 audit 脚本删除；flow options 与 action owner 注册表随 SDK 同步到项目。源码 180 文件 / 1381 项通过，真实宿主构建/预览通过。
- 追加（2026-12-28 深夜，持久化/kit）：snippets 通过插件磁盘持久化（重连后仍可读回）；自定义组件/剪贴板携带根数据路径并在粘贴时补缺；CrudBlock 展开补齐 filters/selectedRow/selectedIds/capability 结果数据；PageCodec 支持 `@accessibility` ↔ `a11y`；标准 kit 复制并安装 `components/shared/service/host/forms/styles/sdk`，`svelte_build` 和绑定工作区时自动补缺失文件，含 FlowResult 的页面构建通过。源码 180 文件 / 1381 项测试通过。
- 追加（2026-12-28 晚，数据表 palette）：标准项目适配器 `getFile()` 合并 `get_file.tables`，真实宿主编辑器「数据表」页签显示当前项目表（1/1，订单 orders · 4 字段）；payload 已再次同步重装。
- 追加（2026-12-28 晚，生命周期/非空/模板作用域）：plugin payload 的 `sdk/` 增加 `page-lifecycle.ts`、`page-visible.ts`、`local-action-addresses.ts`，共享目录增加 `page-lifecycle.ts`；`sync-svelte-kit.mjs` 会同步这些文件。源码仓 180 文件 / 1381 项测试通过，真实宿主冒烟重新通过。
- 追加（2026-12-28 晚，内置动作回归）：编辑器补回 `setData`/`callComponent`/`openOverlay`/`closeOverlay`/`plugin.action` 五个内置动作入口；PageRenderer 与 `src/page-sdk` 支持 `webxui.component.call` / `webxui.plugin.action`，本地地址常量由 `sync-svelte-kit.mjs` 同步为 `sdk/local-action-addresses.ts`。真实宿主新浏览器会话确认导出菜单为「导出页面 .svelte」、内置动作列表可见；旧页面截图中的「面板插槽尚未支持写入 Svelte」是浏览器仍运行旧已加载 bundle 所致，当前 payload 重新同步后已无此文案，且带 Tabs/Accordion/VirtualList 的页面可保存并构建。
- 验证结果：源码完整 `vitest run` 180 文件 / 1381 项通过；插件标准项目
  `cargo test standard_project` 3 项通过；插件全量 `cargo test` 最近几次为 175 通过/2 失败或 176 通过/1 失败，失败均集中在
  无关 workbench 计时用例（`dev_run_wakes_on_ticket_completion_before_fallback_interval`、
  `dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat`），单独复跑均通过。
- 已知限制（本票未关闭）：本地数据/浮层动作与结果写回尚未在真实新模板生成页面上做
  浏览器端到端点击验证；页面 lifecycle 动作在预览与最终页均未执行、PageCodec 也不
  支持保存；`visible` 的 `nonEmpty` 条件与模板动作 `$item` 输入引用尚未支持；
  flow 描述符的 version/bindings 元数据在 PageAction 简化中丢失；PageCodec 仍不
  支持 page 级样式/脚本与任意 Svelte 页面；插件旧 A2UI 页面 API/历史文档仍在；
  源码仓与插件分支尚未合并到各自 `main`/推送。

- 追加（2026-12-28 深夜）：草稿退出隔离、版本历史接真实插件能力、数据库命名带项目名并迁移旧库/页面（ADR-0081）。
