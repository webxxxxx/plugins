# ADR-0059：发布详情提交标题修正与附件行布局

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/package/payload/web/workbench-details.mjs`、`plugins/webxui/package/payload/web/workbench.css`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景

截图显示 0.1.1 已发布详情里出现“待发布提交（2）”，且附件行名称与下载/打开资源管理器图标紧贴、无右对齐。用户指出不美观与多轮返工。

## 事实

- `renderReleaseDetail` 对 `row.commits` 固定输出标题“待发布提交（N）”，发布成功后 `finish_pending_publish` 保留了 pending 的 commits 字段，所以已发布记录也显示“待发布提交”。
- `.wb-release-attachment` 没有布局样式；label 与 actions span 是普通行内元素，列表 li 只有边框/内边距，图标紧贴名称。
- `.wb-list li` 自带 `border/padding`；附件行应在 li 内用 flex 排布：名称弹性占满，操作组右对齐。

## 决策

1. `renderReleaseDetail` 提交标题按状态：已发布（`row.status === "published"` 或默认）显示“发布提交（N）”；未发布显示“待发布提交（N）”。
2. CSS：
   - `.wb-release-attachment { display:flex; align-items:center; gap:12px; }`
   - `.wb-release-attachment-name { flex:1 1 auto; min-width:0; overflow-wrap:anywhere; }`
   - `.wb-release-attachment-actions { display:inline-flex; align-items:center; gap:4px; margin-left:auto; flex:0 0 auto; }`
   - ghost 图标按钮沿用（28px、无边框、hover 浅底）。
3. 测试：workbench-ui 断言已发布/待发布标题分支、附件 flex 与右对齐样式；只升 WebXUI 0.3.192。

## Implementation

- 实施分支 `fix/157`（#156 票）；WebXUI 0.3.192。
- `workbench-details.mjs`：commits 标题按 `row.status === "published"` 输出“发布提交”否则“待发布提交”。
- `workbench.css`：`.wb-release-attachment` flex、gap 12px；名称 flex:1、min-width:0、overflow-wrap:anywhere；操作组 margin-left:auto、gap 4px。

## Verification

- `workbench-ui-test.mjs`：**29 passed**（含提交标题分支、附件 flex/右对齐、ghost 样式断言）。
- 真实宿主（2026-12-27，webxui 0.3.192 运行中）：安装资产 `workbench-details.mjs` 含已发布/待发布标题分支，`workbench.css` 含 `.wb-release-attachment-actions` 右对齐规则。
