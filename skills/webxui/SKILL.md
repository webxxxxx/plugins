---
name: webxui
description: 用 webxui 插件能力创建或修改标准 Vite + Svelte 5 + Tailwind 工程（webxui/pages/*.svelte、components/*.svelte + component.json、lib/webxui 宿主 SDK）；包含 svelte_files_*、svelte_build、组件清单/UI Pack、G2 源码基线与 data-wx-id 规则。
---

# WebXUI：AI 修改标准 Svelte 项目手册

WebXUI（simple 与 complex）共用标准 spk 工程：根 `src/` 只放 Rust 后端，前端工程根是 `webxui/`（Vite + Svelte 5 + TypeScript + Tailwind）。**页面与组件的唯一事实源是 `.svelte` 文件**，不再有 `webxui/current.json`、A2UI snapshot、`functionCall`、UiStore 或 QuickJS/AOT 前端编译。能力地址是 `webxui.<能力名>`。完整能力见 [REFERENCE.md](REFERENCE.md)。

## 0. 硬约束

1. **页面源**：`webxui/pages/<name>.svelte`（标准 Svelte 5 组件；只用 runes `$state/$derived/$props`、标准事件 `onclick/oninput` 等、`{#each}`/`{#if}` 与 Tailwind class）。不写页面 JSON。
2. **组件**：通用内置组件已复制到项目 `webxui/components/<Name>.svelte` + `<Name>.component.json`；项目自定义组件同名规则；UI Pack 组件安装到 `webxui/components/<Name>/component.json` + entry `.svelte`。组件清单 schema v1，缺失/非法清单会阻塞构建。
3. **读写页面/组件**统一走 `svelte_files_list` / `svelte_file_read` / `svelte_file_write`（带 `base_hash` 乐观锁），不要绕过能力直接假设路径；写组件清单用 `svelte_component_manifest_write`。
4. **`data-wx-id` 是编辑器锚点**：已有 id 不得修改或删除（只有编辑器 Rename 命令可改）；新增节点可省略（编辑器/校验会分配），同页不重复。校验失败会拒绝写入。
5. **预览前必须构建通过**：`svelte_build({project_id})` 执行真实 `pnpm install`（需要时）+ `pnpm run build`，返回 `ok/stage/stdout/stderr/preview_path`；Node/pnpm 是构建/预览前置条件，运行时不需要 Node；Node 不可用时报错，不退回旧链。
6. **宿主交互**：页面通过 `webxui/lib/webxui/host-sdk.ts` 的 `createHostSdk()`（模块 import，不用全局 `window` 桥）调用宿主 capability / flow / plugin action；业务数据走后端 `state` 能力（load/save/delete/get/set/patch）；临时 UI 状态用 runes + sessionStorage。
7. **simple 与 complex**：都使用标准工程、编辑器/预览/发布；complex 才有 `.workbench`/需求/票据/G1–G4/原型 G2/git/worktree。

## 1. 常用流程

1. 建项目：`wb_project_create({ workspace: "<绝对路径>", title, kind: "simple"|"complex" })`（需已登记/取 workspace 用 `wb_project_get` 或 `wb_bind_workspace`）。
2. 读文件：`svelte_files_list({ workspace })` → `svelte_file_read({ workspace, kind: "page"|"component", name })`。
3. 写页面：`svelte_file_write({ workspace, kind: "page", name: "home", source, base_hash? })`。新建页面名 `[a-z0-9][a-z0-9_-]*`。
4. 写组件：先 `svelte_file_write({ kind: "component", name: "TaskCard", source })`，再 `svelte_component_manifest_write({ workspace, name: "TaskCard", manifest })`；`manifest` 为 `{ format: "webxui.component/1", name, title?, description?, entry: "TaskCard.svelte", props?, slots?, events? }`。
5. 构建预览：`svelte_build({ project_id })`；预览路由 `/svelte/<project_id>/`（编辑器内点击保存并预览）。构建前会校验 `webxui/components` 的清单，失败返回 `stage: "validate"`。
6. 发布：`publish_workspace` 等标准工程发布能力（complex 的 G2/G4 流程见工作台）；旧 `export_site`/AOT/QuickJS 已退役。

## 2. 组件与 UI Pack

- 内置组件目录只收通用 UI（60 个：布局/内容/表单/数据/反馈/浮层）；会话（conversation）与平台集成类组件不在内置目录，可由项目组件或 UI Pack 提供。
- 组件清单 schema v1 字段：`format`、`name`（PascalCase，唯一）、`title`、`description`、`entry`（安全相对 `.svelte`）、`props`（`{type, required?, default?, description?}`）、`slots`、`events`。旧 A2UI 字段（catalog/implementation 等）会被拒绝。
- 浏览已安装 UI Pack：`ui_packs` 返回 `packs`（`webxui.ui-pack/1` manifest + components 元数据）与 `rejected`（旧 A2UI pack 不兼容并提示重建）。安装组件：`ui_pack_install({ project_id, pluginId?, pack_id, pack_version, component })` 复制到 `webxui/components/<Name>/`，不覆盖已有组件。
- 组件源码可以使用同目录 helper `.ts`（如内置 `components/accessibility.ts`）与 Tailwind；import 标准 Svelte/svelte 子模块、相对本地模块。

## 3. 原型/G2 源码基线（complex）

- 原型阶段 AI 直接用 `svelte_files_*` 写 `webxui/pages/*.svelte`，编辑器打开同一份文件；不写原型 JSON 工件。
- `wb_prototype_source_status` / `wb_prototype_pages_list`：列出 Svelte 页面与 `#/<page>` 路由、`pageSourceHash`、确认快照与 draft 判定；hash 是 `webxui/` 依赖闭包（pages/components/lib/shared/styles/配置，排除 node_modules/dist/.vite/缓存/tests）的确定性 SHA-256。
- `wb_prototype_source_confirm`：构建 → 预览服务按 `#/<page>` 与 1280×900 截图到 `.workbench/prototype-screenshots/` → git 提交快照 → 写 `.workbench/prototype-confirmation.json`（schema/pageSourceHash/commit/confirmedAt/screenshots/pages）。确认快照只读；开发修改源码后 hash 变化显示 draft，不覆盖确认快照。
- 工作台「提交原型」只发 `prototype.submitted` 信号；G2 通过时由决策钩子写确认快照。

## 4. 常见错误

| 现象 | 处理 |
| --- | --- |
| `hash_conflict` | 重新读取文件/清单拿最新 `base_hash` 后再写，不覆盖别人修改 |
| 清单校验失败（`stage=validate`） | 用 `svelte_components_list({ workspace })` 看 errors，补 `<Name>.component.json` 或修正 entry/name |
| 构建失败 | 看 `svelte_build` 的 stdout/stderr；先修 Svelte/TS/Tailwind 语法再重试 |
| 旧 UI Pack 被 rejected | 按 `webxui.ui-pack/1`（component.json + .svelte + assets）重建 |
| `data-wx-id` 校验错误 | 不要改已有 id；新增节点省略或让编辑器分配 |
| 只支持 complex 的能力报 simple 错误 | simple 只做编辑/预览/发布；需求/票据/原型/G2 需先升级 complex |

## 5. 参考

- [REFERENCE.md](REFERENCE.md)：常用能力与参数。
- [reference/frontend.md](reference/frontend.md)：标准工程目录、宿主 SDK、后端 state、组件规则。
