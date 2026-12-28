# 0100 原生元素作为拖放容器

## 背景与事实

- 原生元素已进入 PageDoc/PageRenderer，可选择、可编辑 props、可绑定事件；但 `src/editor/grid.ts` 的 `isChildrenContainer` 仍写死 `Row/Column/List/Grid`，导致 `canvas-layout` 不为原生 `div` 等生成投放容器；拖拽移动时没有任何合法落点，原生命令 `moveComponent` 本身已支持 manifest 的 children 槽且能接收原生父容器。
- `canvas-layout`、`canvas-dom`、`Tree.svelte` 都使用 `isChildrenContainer` 决定布局容器/空占位/树内投放位置。

## 决策

- `isChildrenContainer(component, catalog = webxuiCatalog)` 改为：
  - 保留 Row/Column/List/Grid 的兼容快路径；
  - 仅当 `getComponent` 返回 `native: true` 且 slots 中有 `children` 槽时返回 true（原生 div/section 等）。VirtualList/ExtensionHost 等内置组件的 children 语义不在此列，保持原行为。
- 画布投放、空容器占位、树内“放进容器”都会自动覆盖原生元素；`moveComponent`/`assertTargetChildAccepted` 继续走现有 manifest/slot 校验，不新增命令分支。
- 原生布局方向暂仍按默认 vertical 处理；pin 作用域仍只认 Row/Column/List（不在本次范围）。

## 验证

- 单元测试 `isChildrenContainer("div")` 为 true，`isChildrenContainer("Text")` 为 false；
- 命令测试原生 div 作为父容器移动子节点成功；
- 完整 vitest、构建安装。
