---
name: webxui
description: 用 webxui 插件能力创建或修改标准 Vite + Svelte 5 工程（webxui/pages/*.svelte、components/*.svelte + component.json、lib/webxui 宿主 SDK）；包含 svelte_files_*、svelte_build、组件清单/UI Pack、G2 源码基线与 data-wx-id 规则。
---

# WebXUI：AI 修改标准 Svelte 项目手册

WebXUI（simple 与 complex）共用标准 spk 工程：根 `src/` 只放 Rust 后端，前端工程根是 `webxui/`（Vite + Svelte 5 + TypeScript；样式使用项目现有 CSS、`styles/` 令牌与内置组件样式）。**页面与组件的唯一事实源是 `.svelte` 文件**，由标准 Vite + Svelte 5 工程直接编译；页面交互用标准 Svelte 事件/runes 与宿主模块 SDK。能力地址是 `webxui.<能力名>`。完整能力见 [REFERENCE.md](REFERENCE.md)。

## 0. 硬约束

1. **页面源**：`webxui/pages/<name>.svelte`（标准 Svelte 5 组件；只用 runes `$state/$derived/$props`、`{#each}`/`{#if}` 与项目现有 CSS/class；需要可视化编辑时事件使用下方 PageCodec 子集的 `createPageAction`；先读项目 `package.json`/app.css/现有组件，不凭空引入新的 CSS 框架）。不写页面 JSON。
2. **组件**：通用内置组件已复制到项目 `webxui/components/<Name>.svelte` + `<Name>.component.json`；项目自定义组件同名规则；UI Pack 组件安装到 `webxui/components/<Name>/component.json` + entry `.svelte`。组件清单 schema v1，缺失/非法清单会阻塞构建。
3. **读写页面/组件**统一走 `svelte_files_list` / `svelte_file_read` / `svelte_file_write`（带 `base_hash` 乐观锁），不要绕过能力直接假设路径；写组件清单用 `svelte_component_manifest_write`。
4. **编辑器可编辑子集**：`data-wx-id` 是编辑器锚点，页面必须恰好一个 `data-wx-id="root"` 根组件，每个组件/原生元素都要有非空且唯一的 `data-wx-id`；已有 id 不得修改或删除（只有编辑器 Rename 命令可改），新节点不要省略 id。默认保持经典 PageDoc 可完整可视化编辑：只用内置组件（`../components/<Name>.svelte`）或原生 HTML/SVG（常用 ARIA 属性、内联 SVG 和原生节点的 `{data.xxx}` 动态文本可用）；默认子集不要 import 项目自定义组件（经典 PageCodec 不支持，会进入 PageDoc 扩展模式）。动态数据用 `let data = $state({...})` 静态对象/数组字面量（JS/JSON 风格均可，但不能引用变量/调用函数），绑定用 `bind:<prop>={data.xxx}`、只读动态用 `prop={data.xxx}`；列表用 `{#each data.rows as item, index}`（模板内恰好一个带唯一 id 的组件）、条件用单分支 `{#if data.flag}` 或 visible 规则；经典模式事件只写 `onclick={createPageAction([...], data)}` / `oninput={...}`（从 `../lib/webxui/page-action` 导入，函数事件会进入扩展模式）；文字只用静态文本或单一数据路径，`{#each}` 中不能直接写 `{item}`，用对象的 `{item.field}` 显示；经典模式不写复杂 JS 表达式、keyed each、each else、任意页面级 script 副作用或 `{@html}`。确需任意事件/路由/localStorage/onMount 或常见 Svelte 语法（动态表达式、keyed each、each else、`{#await}`/`{#key}`/`{#snippet}`/`{@html}` 等）时，可按 PageDoc 扩展模式交付：编辑器会在 Shadow DOM 画布只读预览浏览器内编译的页面（页面内交互可正常点击输入），不提供手动字段/节点编辑 UI，修改请用 AI Refine 或源码工具；`data-wx-id` 锚点仍必须保留在源码中。浏览器内编译不依赖 Node/pnpm；在需要时说明“扩展模式页面在编辑器中只读预览，修改请用 AI Refine 或源码工具”，不能宣传手动画布字段/节点编辑或声称整页可被可视化拖拽编辑。
5. **编辑器预览不依赖 Node**：编辑器在浏览器内编译当前页面与项目内相对模块（`.svelte`/`.ts`/`.svelte.ts`/`.js`/`.css`/`.json`）并实时挂载；自动/交互 AI Refine 的候选也在浏览器内即时刷新，预览区会明确报出第三方 npm import、`import.meta`、`?raw`、动态 `import()` 或二进制资源 import 不支持。`svelte_build({project_id})` 仅用于可选的完整应用构建/导出与预览路由 `/svelte/<project_id>/`（执行真实 `pnpm install`（需要时）+ `pnpm run build`，返回 `ok/stage/stdout/stderr/preview_path`，需要 Node/pnpm）；缺少 Node 时不要阻塞编辑器预览。`island:true` 仅保留兼容，不再是编辑器预览前置。
6. **宿主交互**：页面通过 `webxui/lib/webxui/host-sdk.ts` 的 `createHostSdk()`（模块 import，不用全局 `window` 桥）调用宿主 capability / flow / plugin action；业务数据走后端 `state` 能力（load/save/delete/get/set/patch）；临时 UI 状态用 runes + sessionStorage。
7. **simple 与 complex**：都使用标准工程、编辑器/预览/发布；complex 才有 `.workbench`/需求/票据/G1–G4/原型 G2/git/worktree。简单项目工作台的 Svelte 页面入口直接打开浏览器编辑器，不调用 `svelte_build`、不依赖 Vite/Node 或项目必须有 `webxui/package.json`；新建页面模板自带 `data-wx-id`（标题为 `title`），旧自动生成空模板在首次 `svelte_file_read` 时精确迁移，用户改过的源码不动。

## 1. 常用流程

1. 建项目：`wb_project_create({ workspace: "<绝对路径>", title, kind: "simple"|"complex" })`（需已登记/取 workspace 用 `wb_project_get` 或 `wb_bind_workspace`）。
2. 读文件：`svelte_files_list({ workspace })` → `svelte_file_read({ workspace, kind: "page"|"component", name })`。
3. 写页面：`svelte_file_write({ workspace, kind: "page", name: "home", source, base_hash? })`。新建页面名 `[a-z0-9][a-z0-9_-]*`。
4. 写组件：先 `svelte_file_write({ kind: "component", name: "TaskCard", source })`，再 `svelte_component_manifest_write({ workspace, name: "TaskCard", manifest })`；`manifest` 为 `{ format: "webxui.component/1", name, title?, description?, entry: "TaskCard.svelte", props?, slots?, events? }`。
5. 预览与构建：编辑器预览由浏览器内编译器实时完成，不需要 Node/pnpm；需要完整应用构建/导出或独立预览路由 `/svelte/<project_id>/` 时再调用 `svelte_build({ project_id })`（校验 `webxui/components` 清单，失败返回 `stage: "validate"`；完整构建需要 Node/pnpm）。源码模式页面的编辑器画布不再调用 `svelte_build({ project_id, island: true })`。
6. 发布：`publish_workspace` 等标准工程发布能力（complex 的 G2/G4 流程见工作台）。

## 2. 组件与 UI Pack

- 内置组件目录只收通用 UI（60 个：布局/内容/表单/数据/反馈/浮层）；会话（conversation）与平台集成类组件不在内置目录，可由项目组件或 UI Pack 提供。
- 组件清单 schema v1 字段：`format`、`name`（PascalCase，唯一）、`title`、`description`、`entry`（安全相对 `.svelte`）、`props`（`{type, required?, default?, description?}`）、`slots`、`events`。不在 schema v1 内的字段会被拒绝。
- 浏览已安装 UI Pack：`ui_packs` 返回 `packs`（`webxui.ui-pack/1` manifest + components 元数据）与 `rejected`（不兼容的 pack 会被拒绝并提示重建）。安装组件：`ui_pack_install({ project_id, pluginId?, pack_id, pack_version, component })` 复制到 `webxui/components/<Name>/`，不覆盖已有组件。
- 组件源码可以使用同目录 helper `.ts`（如内置 `components/accessibility.ts`）；样式使用项目现有 CSS 与内置组件样式。import 标准 Svelte/svelte 子模块、相对本地模块。

## 3. 原型/G2 源码基线（complex）

- 原型阶段 AI 直接用 `svelte_files_*` 写 `webxui/pages/*.svelte`，默认保持经典 PageCodec 可编辑（root/每节点唯一 data-wx-id、内置组件或原生 HTML/SVG、不 import 自定义组件、受支持的数据绑定/列表/条件、事件只写 `createPageAction`）；示例数据直接写在 Svelte/TS 源码中，不要求生成任何单独的 JSON 数据文件或原型 JSON 工件，也不强制接后端 state。确需任意 Svelte 交互或常见语法时按 PageDoc 扩展模式交付，并说明该页面在编辑器中只读预览、修改请用 AI Refine 或源码工具；编辑器在浏览器内编译预览，不依赖 Node，`svelte_build` 只做可选完整构建；`.workbench/prototype-pages.json` 与 `.workbench/prototype-confirmations/<requirement_id>.json` 是逐页确认/需求 G2 的工作台内部基线，不由 AI 创建/修改。
- `wb_prototype_source_status` / `wb_prototype_pages_list`：列出 Svelte 页面与 `#/<page>` 路由、`pageSourceHash`、页面归属、逐页确认状态与需求级确认；hash 是 `webxui/` 依赖闭包（pages/components/lib/shared/styles/配置，排除 node_modules/dist/.vite/缓存/tests）的确定性 SHA-256。
- `wb_prototype_page_confirm`：对单个页面构建 → 预览服务按 `#/<page>` 与 1280×900 截图到 `.workbench/prototype-screenshots/` → 写页面元数据；需求最后一个页面确认后自动写需求级 `.workbench/prototype-confirmations/<requirement_id>.json` 并发 `prototype.confirmed`，没有独立“提交原型”或整项目 G2 确认入口。开发修改源码后的页面 draft 不回退已完成的需求 G2。

## 4. 常见错误

| 现象 | 处理 |
| --- | --- |
| `hash_conflict` | 重新读取文件/清单拿最新 `base_hash` 后再写，不覆盖别人修改 |
| 清单校验失败（`stage=validate`） | 用 `svelte_components_list({ workspace })` 看 errors，补 `<Name>.component.json` 或修正 entry/name |
| 完整构建失败（可选） | 看 `svelte_build` 的 stdout/stderr；先修 Svelte/TS/CSS 语法与项目依赖使用再重试 |
| 旧 UI Pack 被 rejected | 按 `webxui.ui-pack/1`（component.json + .svelte + assets）重建 |
| `data-wx-id` 校验错误 | 不要改已有 id；代理写页面时每个新节点都必须显式带唯一 data-wx-id，不能省略 |
| 编辑器预览编译失败 | 看预览区错误；检查第三方 npm import、`import.meta`、`?raw`、动态 `import()`、二进制资源 import 或缺失本地文件。浏览器内编译不需要 Node，源码变化会自动重编译，界面没有手动构建按钮；完整构建/导出另用 `svelte_build` |
| 只支持 complex 的能力报 simple 错误 | simple 只做编辑/预览/发布；需求/票据/原型/G2 需先升级 complex |

## 5. 参考

- [REFERENCE.md](REFERENCE.md)：常用能力与参数。
- [reference/frontend.md](reference/frontend.md)：标准工程目录、宿主 SDK、后端 state、组件规则。
