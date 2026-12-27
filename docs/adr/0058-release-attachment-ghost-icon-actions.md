# ADR-0058：发布详情附件操作改为无边框 ghost 图标按钮

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/package/payload/web/workbench-details.mjs`、`plugins/webxui/package/payload/web/workbench.css`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景

用户反馈发布详情附件行的下载/打开资源管理器图标按钮带边框，像临时 demo，要求去掉边框。

## 事实

- `renderReleaseDetail` 使用通用 `iconButton`（`.wb-icon-btn` 默认 32px、1px 边框、白色背景）；附件行直接套用后视觉过重。
- 附件行 `.wb-release-attachment-actions` 目前是普通 span flex 布局，与 `.wb-icon-btn` 默认 32px 尺寸叠加。
- 其他表格/详情图标按钮需要保留边框；只有附件行应轻量化。

## 决策

1. `iconButton` 支持 `className` 传入；附件行两个按钮加 `className: "ghost"`。
2. CSS：`.wb-release-attachment-actions { display:inline-flex; align-items:center; gap:2px; }`；
   `.wb-icon-btn.ghost { width:28px; height:28px; border-color:transparent; background:transparent; color:var(--wx-color-muted); }`；
   `.wb-icon-btn.ghost:hover { border-color:transparent; background:var(--wx-color-surface-2); color:var(--wx-color-text); }`（默认无边框无底色，悬停浅底）。
3. 保留 title/aria-label 与点击行为；其他 iconButton 样式不变。
4. 测试：workbench-ui 静态断言 ghost class 与透明边框规则；只升 WebXUI 0.3.191。

## Implementation

- 实施分支 `fix/156`（#155 票）；WebXUI 0.3.191。
- `workbench-details.mjs` 附件行两个 `iconButton` 传 `className: "ghost"`。
- `workbench.css` 新增 `.wb-icon-btn.ghost`（28px、透明边框/背景、muted 图标；hover 浅底+正文色）与 `.wb-release-attachment-actions`（inline-flex、gap 2px）。

## Verification

- `workbench-ui-test.mjs`：**29 passed**（新增 ghost class + 透明边框/背景规则断言）。
- 真实宿主（2026-12-27，webxui 0.3.191 运行中）：安装资产 `workbench-details.mjs` 含 `className: "ghost"`（2 处），`workbench.css` 含 `.wb-icon-btn.ghost` 透明边框/背景规则。
