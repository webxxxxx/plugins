# ADR-0053：发布详情附件操作改用图标按钮

- 状态：Proposed（2026-12-27；实施票待开）
- 关联：`plugins/webxui/package/payload/web/workbench-icons.mjs`、`plugins/webxui/package/payload/web/workbench-details.mjs`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景

发布详情页附件行的“下载”“打开资源管理器”目前是文字按钮，占用横向空间且不统一；用户要求这两个功能改用图标。

## 事实

- `workbench-icons.mjs` 维护统一 SVG `PATHS` 与 `iconButton`（32px `.wb-icon-btn`，带 title/aria-label）；当前没有下载/打开资源管理器图标。
- `workbench-details.mjs::renderReleaseDetail` 目前创建两个 `.wb-btn` 文本按钮“下载”“打开资源管理器”，点击回调 `handlers.onDownloadAttachment/onRevealAttachment`。
- 其他表格/详情操作（查看、播放、删除等）已统一用 `iconButton`。

## 决策

1. `workbench-icons.mjs` 新增 `download`（向下箭头+托盘）与 `folder`（文件夹）SVG 路径。
2. `renderReleaseDetail` 附件操作改用 `iconButton`：下载 = `icon: "download"`，label/title“下载”；打开资源管理器 = `icon: "folder"`，label/title“打开资源管理器”；保持回调与 disabled 语义不变，去掉文字按钮。
3. `workbench-ui-test.mjs` 增加静态断言：`workbench-icons.mjs` 含这两个图标，`workbench-details.mjs` 附件操作使用 `iconButton` 且不再包含文字按钮 `textContent = "下载"` / `"打开资源管理器"`。
4. 只升 WebXUI（0.3.187）。

## Implementation

待实施后回写。

## Verification

待实施后回写。
