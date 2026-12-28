# 0105 画布格栅默认只显示当前/祖先容器

## 背景与事实

- `GridLayer.svelte` 对每个布局容器都画虚线 frame + 点状轨道；默认 `showLines=true` 且 `opacityOf` 让所有非 active 容器也按 depth 显示，页面上嵌套容器多时产生大量虚线，视觉很乱。
- `activeKey` 已经由 hover/selected/pin/drop 计算，`ancestorKeys` 也已经算出；无需改变几何测量。
- 拖拽时需要通过格栅识别所有可投放容器；普通编辑态不需要同时显示所有容器边界。

## 决策

- `GridLayer.opacityOf` 调整：
  - disabled/pinned/drop 保持原有可辨识度；
  - 拖拽中其它容器降到 0.7（仍可看到投放区）；
  - 非拖拽时仅 active 容器 1、祖先容器 0.35，其它容器 opacity 0（隐藏）。
- 不改 `GridLayer` DOM 结构/`data-canvas-grid` 属性，不改 drop target 逻辑；测试继续按属性计数。
- 空容器占位继续沿用 ADR-0103 的拖拽时放大策略。

## 验证

- 画布拖拽/格栅/插入相关测试通过；完整 vitest、构建安装。
