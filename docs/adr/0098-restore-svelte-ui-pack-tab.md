# 0098 恢复 Svelte UI Pack 发现/安装与 SPK 组件页签

## 背景与事实

- 新 Svelte UI Pack（`webxui.ui-pack/1`）的后端模块 `svelte_ui_packs.rs` 与能力 `ui_packs`/`ui_pack_install` 在清理旧 A2UI UI Pack / QuickJS 时被一并删除；编辑器 Palette.svelte 的“SPK 组件”页签随后也被移除。
- Svelte UI Pack 与旧 A2UI UI Pack 不同：组件目录是标准 Svelte 5 + `component.json`；安装到项目 `webxui/components/<Name>/`，由项目 Vite 构建，不需要 QuickJS 编译。
- 当前编辑器还没有项目自定义组件的动态 catalog/渲染接入，所以页签先恢复“发现已安装 pack + 安装组件到项目”的闭环；安装后提示组件目录，不假装已进入内置 catalog。

## 决策

- 恢复插件 `svelte_ui_packs` 模块与能力：
  - `ui_packs`：扫描父级插件目录的已启用插件 `uiPacks`，返回 revision/packs/components/rejected（旧 A2UI pack 进入 rejected）。
  - `ui_pack_install`：把选中组件目录原子复制到目标项目 `webxui/components/<Name>/`，不覆盖已有组件。
- 恢复前端 `SPK 组件` 页签（在组件列表之后）：
  - `src/editor/ui-packs.ts` 提供 index/install 类型、分组、搜索与计数；
  - `ui-pack-controller.svelte.ts` 调用 `uiPacks`/`uiPackInstall`，维护安装中状态；
  - `UiPackPalette.svelte` 按 pack 分组展示组件，提供“安装”按钮和刷新；
  - Palette 页签接入搜索/刷新/空状态；标准 Svelte 适配器实现两个 PluginApi 方法。
- 安装结果通过 toast 显示组件目录；不改变 `webxuiCatalog` 和已有组件列表。
- rejected 旧包错误在页签里单行省略显示，完整原因放在 `title` tooltip，避免长错误占满/重叠列表。

## 验证

- Rust `svelte_ui_packs` 测试（发现/旧包拒绝/安装）通过。
- 前端类型、页签渲染/搜索/安装回调测试；完整 vitest、构建安装。
