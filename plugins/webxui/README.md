# WebXUI 插件

WebXUI 的 svcd 插件：标准 **Vite + Svelte 5 + Tailwind** 工程能力、Svelte 原生编辑器、交付工作台（complex）与标准 spk 发布。A2UI snapshot/Express/`functionCall`/UiStore/AOT/QuickJS 前端编译已移除（ADR-0075）。

## 能力面

- 编辑器/文件：`svelte_files_list`、`svelte_file_read`、`svelte_file_write`（`base_hash` CAS）、`svelte_build`、`svelte_components_list`、`svelte_component_manifest_write`、`preview_url`、`refine`。
- 组件包：`ui_packs`（`webxui.ui-pack/1` 索引 + rejected 旧包原因）、`ui_pack_install`（组件目录装进项目 `webxui/components/<Name>/`）。
- 工作台（complex）：`wb_*` 项目/需求/决策/票据/流程/原型/G2/开发/发布/诊断能力；simple 与 complex 创建都用标准工程，simple 跳过需求/票据/git 工作台流程，共用编辑器/预览/发布。
- 原型/G2：页面源 `webxui/pages/*.svelte`；`wb_prototype_pages_list` / `wb_prototype_source_status` / `wb_prototype_source_confirm` / `wb_prototype_submit`；确认快照 `.workbench/prototype-confirmation.json`（schema/pageSourceHash/commit/confirmedAt/screenshots）。
- 发布：`publish_workspace` 构建标准工程（template.build）并交给 store.publish，写 `releases/<version>.json`。

## 可编辑前端资产

- `package/payload/web/workbench.html` + `workbench*.mjs/js/css`：插件 UI 入口（工作台与项目列表）。
- `package/payload/web/editor/svelte.html` + `assets/*`：Svelte 原生编辑器构建产物（由源码仓 `pnpm run build:editor` 后经 `scripts/sync-editor.mjs` 同步）。
- `package/payload/web/svelte-kit/`：标准工程内置组件库/helper/样式/宿主 SDK（由 `scripts/sync-svelte-kit.mjs` 从源码仓同步），创建项目时复制到 `webxui/`。
- `package/prompts/`、`package/workbench-flows/`、`skills/webxui/`：工作台提示词、流程定义与 AI 技能文档。

## 开发

```sh
cd plugins/webxui
node scripts/sync-svelte-kit.mjs --webxui ../webxui   # 若改了内置组件/SDK
node scripts/sync-editor.mjs --webxui ../webxui       # 若改了编辑器
cargo test
plugin-tools build --platform x86_64-pc-windows-msvc --out dist/webxui.spk
```

Node 只用于构建/预览/校验；运行时不需要 Node。旧 `D:\test` 文件按用户决定不动。
