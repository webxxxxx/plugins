---
id: 12-12-errors
title: "12: 提交失败按项标红（结构化 errors → 草稿项）"
status: open
labels: [ready-for-agent]
blocked_by: [6, 11]
part_of: pdf-edit-web-ui/spec
---

# 12: 提交失败按项标红（结构化 errors → 草稿项）

**What to build:** 把结构化的 `errors[]` 按 `kind` + 项下标（+ 目标 id）映射回对应草稿项，在页面上**标红到那一条**并显示 `message`；无法映射的错误列在顶部。逐条显示缺字、越界、互斥等具体原因。

**Blocked by:** 06（结构化 errors）、11（保存流程）

**验收**
- [ ] 每条失败都能落在对应的草稿项上（文字 / 表单 / 图片三类各测一条）
- [ ] 未匹配到草稿项的错误有兜底展示，不静默丢弃
- [ ] 标红后草稿内容保留、可原地改再提交
- [ ] 「整批不写盘」时页面明确告知没有写入任何文件

见 `.scratch/pdf-edit-web-ui/spec.md`（User Stories 27；Implementation Decisions §草稿模型）。
