# 0108 项目页面预览右上角增加编辑入口

## 背景与事实

- 插件项目页 `index.html` 的主窗口标题栏 `.stage-head` 只有左侧 crumbs（`项目 / 页面`），没有直接进编辑器的按钮；用户需要回到左侧项目树点页面行尾编辑图标。
- `projects/app.js` 已有 `openEditor(fileId, page)`，跳转 `editor/svelte.html?project=...&page=...`；`renderCrumbs()` 在每次 `renderStage()` 时更新标题栏。
- 标准 Svelte 项目页面预览走 `renderPreview`，当前选中页面有 `selectedFile()`/`selectedPage()`。

## 决策

- `index.html` 的 `.stage-head` 在 crumbs 后新增 `#stage-edit` 图标按钮（铅笔图标，title/aria-label 明确“在编辑器里打开/编辑当前页面”）。
- `renderCrumbs()` 默认隐藏该按钮，仅在选中页面时显示，并更新页面标题；其它视图（项目总览/数据表设计/简单分组/复杂工作台）保持隐藏。
- 点击按钮调用现有 `openEditor(file.id, page.name)`；不改变左侧树已有编辑入口，不新增路由参数。
- 样式只加 `.stage-edit` 右对齐与隐藏规则，沿用 `.icon-btn` 视觉。

## 验证

- 插件页面 `index.html`/`projects/app.js` 更新并可打包；
- 选中页面预览后右上出现编辑图标，点击进入 `editor/svelte.html?project=<id>&page=<name>`；
- 插件构建安装。
