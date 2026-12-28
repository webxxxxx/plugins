# 0103 原生文本元素不再被当成空容器占位

## 背景与事实

- 原生元素接入 children 容器判定后，`canvas-dom.ts` 的 `emptyLayout` 只看 `element.children.length === 0`；原生文本元素（如 `span` 只有文本节点）被误判为空容器，画布上出现 `span` 标签、虚线框和 min-height 占位，遮住真实预览内容。
- 空布局容器占位 CSS 当前 72×72、虚线/底色/标签较重；零尺寸占位 120×44；预览态本来没有这些占位，用户希望编辑态更轻、更接近预览。

## 决策

- `emptyLayout` 增加“没有非空白文本内容”的条件：`element.children.length === 0 && (element.textContent ?? "").trim() === ""`，文本原生元素不再被标空；真正空的原生 div/section 仍保留空占位。
- 占位样式减轻：
  - 空容器 min 48×40（原 72×72），零尺寸占位 min 96×32（原 120×44）；
  - 虚线降到 45% 边框色，底色 2% muted；
  - 组件名标签更小、半透明，hover 时恢复清晰度。
- 不做常驻占位：默认画布保持预览样式；`Canvas` 在 `paletteDrag`/`snippetDrag`/`dragging`/`handleDragging`/`insertMode` 激活时给 surface 写 `data-canvas-dragging="true"`，CSS 此时才把空容器占位放大到 96×64、零尺寸占位到 96×32 并显示虚线/组件名标签。
- 不改行为断言（`data-canvas-empty*` 属性仍由原有扫描生成），只修误判与视觉。

## 验证

- 新增测试：原生 span 有文本不带空占位；空 div 仍带空占位；
- 既有画布空占位/拖放/内置组件测试；完整 vitest、构建安装。
