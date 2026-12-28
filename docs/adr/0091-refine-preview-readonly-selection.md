# 0091 AI refine 自动预览期间支持选中预览组件

## 背景与事实

- 自动运行停止但未保留时，画布显示 `refineAuto.state.previewSnapshot`；`displaySnapshot` 用预览快照渲染。
- 画布点击仍调用 `store.select(target)`，store 的 `createSelection(currentSnapshot(), ...)` 只校验 base 文档；AI 新增/改名的 component id 不在 base 中会抛 `EditorSelectionError`，用户无法选中预览里的模型结果，属性面板也仍读 base snapshot。
- 自动预览期间文档编辑仍应锁定（`canMutateDocument()` false），但只读选中/查看应当可用。

## 决策

- App 维护自动预览专用只读选择：`previewSelection` / `previewSelectedAddresses`，在 `previewSnapshot` 变化时清空。
- 预览激活时：
  - Canvas 的 `selection` / `selectedIds` / `selectedAddresses` 用预览选择；
  - `onSelect` / `onToggleSelect` / `onSelectMany` 用 `createSelection(previewSnapshot, ...)` 解析，不写 store；
  - Inspector 的 `inspection` / `selectedSpec` / PropsPanel snapshot/dataModel 改用 `activeSnapshot`（预览快照）；编辑回调仍由 `canMutateDocument()` 拒绝，保持只读；
  - 保留/放弃后清空预览选择，回到 store 选择。
- 不改变自动运行引擎、保留/撤销行为。

## 验证

- 单测：预览快照中新增组件可经 createSelection 解析；base 快照解析失败返回空选择（helper）。
- 构建/真实自动 refine 预览后点击生成组件可高亮并显示属性（只读）。
