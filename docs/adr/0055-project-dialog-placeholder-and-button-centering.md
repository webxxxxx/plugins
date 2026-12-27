# ADR-0055：项目弹窗 placeholder 改中性示例、操作按钮文字居中

- 状态：Proposed（2026-12-27；实施票待开）
- 关联：`plugins/webxui/package/payload/web/projects/app.js`、`plugins/webxui/package/payload/web/projects/app.css`

## 背景

用户反馈：新建项目弹窗项目名称 placeholder 是“例如 官网首页”；底部两个按钮（取消/创建）文字没有居中。

## 事实

- `projects/app.js` 新建项目/复制项目字段写死 `placeholder: "例如 官网首页"`。
- `projects/app.css` 的 `.btn { display:inline-flex; align-items:center; ... }` 没有 `justify-content:center`；`dialogs.css` 给 `.dialog-actions .btn` 设 `min-width:72px`，桌面端按钮宽于文字时 flex 主轴从左侧开始，所以文字偏左；只有 `@media (max-width:640px)` 的 `.dialog-actions .btn` 才加 `justify-content:center`。

## 决策

1. `projects/app.js` 新建/复制项目“项目名称”placeholder 从“例如 官网首页”改为中性的“例如 待办清单”。
2. `projects/app.css` 的 `.btn` 增加 `justify-content: center;`（所有项目 app 按钮文字水平居中；保留 padding 与 min-width）。
3. 测试：增加静态断言（placeholder 不再含“官网首页”、`.btn` 含 `justify-content: center`）；只升 WebXUI 0.3.189。

## Implementation

待实施后回写。

## Verification

待实施后回写。
