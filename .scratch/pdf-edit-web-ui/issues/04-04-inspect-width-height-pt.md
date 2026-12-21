---
id: 04-04-inspect-width-height-pt
title: "04: inspect 每页加 width / height（pt）"
status: open
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 04: inspect 每页加 width / height（pt）

**What to build:** `inspect` 的每页加 `width` / `height`（pt，与 `lines[]` / `fields[]` / `images[]` 的 `bbox` 同口径）。复用现有「CropBox → MediaBox → 沿 `/Parent` 继承」的页 box 逻辑，不另造一套。页面靠它把 `bbox`（pt）换算成渲染图上的百分比位置。

**Blocked by:** 无（可立即开工）

**验收**
- [ ] `pages[]` 每项新增 `width` / `height`（数字，pt），缺页 box 的页有确定行为（写明并测到）
- [ ] 与 `bbox` 同口径：`bbox[0] + bbox[2] <= width`、`bbox[1] + bbox[3] <= height` 对常见语料成立
- [ ] manifest 的 `outputSchema` 与 `CAPABILITIES` 同步，drift 测试通过
- [ ] 原有 `inspect` 测试全绿

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 2 条）。
