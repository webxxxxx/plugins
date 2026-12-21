---
id: 06-06-errors-message-kind-id
title: "06: errors[] 结构化（message + kind + 下标 + id）"
status: open
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 06: errors[] 结构化（message + kind + 下标 + id）

**What to build:** `edit` 的 `errors[]` 从字符串数组改成结构化对象：保留 `message`，另加 `kind`（`edits` / `fields` / `images`）+ 项下标 + 目标 id（有就给）。页面靠它把失败标红到对应草稿项上。`warnings[]` 保持原样。

**Blocked by:** 无（可立即开工）

**验收**
- [ ] 每条错误是 `{message, kind, index, id?}`（`message` 文案与现有语义一致，仍含缺字 / 越界 / 互斥等说明）
- [ ] 每条错误都能对上具体的入参项（`edits[i]` / `fields[i]` / `images[i]`），下标 0 起
- [ ] 「整批不写盘」语义不变
- [ ] 现有错误路径测试全部改到新形状并通过
- [ ] manifest 的 `outputSchema` / `desc` 与 `CAPABILITIES` 同步，drift 测试通过

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 6 条）。
