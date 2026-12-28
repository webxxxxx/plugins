# 0104 Button 编辑态空槽占位与 label 对齐

## 背景与事实

- Button manifest 有单 child 槽和 `label` prop；PageRenderer 设计态在槽为空时把 `SlotPlaceholder` 渲染进 Button 的 children snippet。
- Button 当前是 `inline-flex; justify-content:center`，但占位是普通子元素（min 80×44 + 虚线 + 文案），会把 label 往左挤，画面出现“label｜拖组件到这里”的并排丑陋效果。
- Button 组件同时在最终页使用；不能为编辑器增加只在编辑器生效的 DOM 逻辑，样式按真实 DOM 状态适配即可。

## 决策

- Button 根节点增加 `data-has-label`（根据 `label` 是否非空），供样式区分。
- Button 样式规则（组件自身 CSS，`:has` + `:global` 识别设计态占位）：
  - 槽为空（存在 `SlotPlaceholder`）且 label 非空：Button 保持 `justify-content:center`；占位改为绝对覆盖整个按钮的透明热区，不再占布局/不显示虚线文案。
  - 槽有真实子组件且 label 非空：`justify-content:flex-start`，label 靠左，子组件跟随。
  - 无 label 时保持原居中，不改变只在槽放图标的 Button。
- 最终页没有 SlotPlaceholder，规则只影响有真实子组件的 Button；PageRenderer 的 `data-wx-slot` 仍由占位提供，画布投放不受影响。

## 验证

- 设计态空槽 Button：label 存在、占位仍有 `data-wx-slot`、`data-has-label="true"`；
- 有真实 child 的 Button：不渲染空占位；
- 完整 vitest、构建安装。
