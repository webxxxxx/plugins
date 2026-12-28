# 0084 标准 Svelte 页面标题写入 dataModel.title

## 背景与事实

- 标准项目的页面标题由 `svelte-page-utils.ts::pageTitle` 从 PageDoc `dataModel.title` 读取；适配器加载页面时用它作为 `FilePage.title`。
- 编辑器重命名页面对话框修改标题时只调用 `store.renamePage(name,title)` 更新 `EditorPageMetadata.title`，没有改 `dataModel.title`；保存 `.svelte` 时标题不落盘，重新加载又被 `dataModel.title`（或页面名）覆盖。改名 id 时若标题原本依赖 dataModel/A2UI 标题，也会出现标题跟着变的现象。

## 决策

- `EditorStore.renamePage(name,title)` 同步维护 `snapshot.dataModel.title`：
  - title 非空：写入或更新 `dataModel.title`；
  - title 为空/未提供：删除已有 `dataModel.title`，由页面名兜底显示；
  - 保留 dataModel 其他字段（含 `$wxRef`、crud 数据等）与现有 snapshot 组件。
- 标题变更作为文档内容变更写入历史/ dirty，随自动保存写回 `.svelte`；改名同时继续同步 surfaceId/Embed 引用。

## 验证

- 单测：改名+改标题后 snapshot.dataModel.title 更新且文档可校验；仅改标题保留组件；清空标题删除 dataModel.title。
