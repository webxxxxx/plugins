---
id: 06-06-errors-message-kind-id
title: "06: errors[] 结构化（message + kind + 下标 + id）"
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 06: errors[] 结构化（message + kind + 下标 + id）

**What to build:** `edit` 的 `errors[]` 从字符串数组改成结构化对象：保留 `message`，另加 `kind`（`edits` / `fields` / `images`）+ 项下标 + 目标 id（有就给）。页面靠它把失败标红到对应草稿项上。`warnings[]` 保持原样。

**Blocked by:** 无（可立即开工）

**验收**
- [x] 每条错误是 `{message, kind, index, id?}`（`message` 文案与现有语义一致，仍含缺字 / 越界 / 互斥等说明）
- [x] 每条错误都能对上具体的入参项（`edits[i]` / `fields[i]` / `images[i]`），下标 0 起
- [x] 「整批不写盘」语义不变
- [x] 现有错误路径测试全部改到新形状并通过
- [x] manifest 的 `outputSchema` / `desc` 与 `CAPABILITIES` 同步，drift 测试通过

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 6 条）。

---

## 收口（已交付）

提交：`e672b89`（实现）+ `aea0ec6`（两轴评审收口），分支 `feat/pdf-edit-spec-v1`。

**形状**（`src/main.rs` 的 `ErrorKind` + `edit_error`，三个 push 点各只加一次）：
- `{ "message": <原有中文原因>, "kind": "edits"|"fields"|"images", "index": <0 起下标>, "id"?: <入参点名的目标 id> }`
- `id` 只在入参点名了 id 时出现：`edits[].id` / `fields[].id` / `images[].id`；按 `find` / `name`
  定位、或只给 `bbox` 新增的那种没有 id，就没有这个键（测试双向断言）。
- `message` **逐字保持原样**（仍带 `edits[i]：` / `fields[i]：` / `images[i]：` 前缀），
  与 `warnings[]` 同风格 —— 票要求 `warnings[]` 保持原样，所以没顺手剥前缀。
- `warnings[]` 仍是字符串数组；`errors` 非空仍直接 `ToolOutcome::error`，一个字节都不落盘。

**测试**（`cargo test`：124 passed；`cargo fmt --check` 过；clippy 余下告警都是改动前就有的）：
- 新增 `src/tests/errors.rs`：三组 kind 各一条、下标指回入参项、`id` 有就给 / 没有就不出现、
  三组各两条混合失败精确对上 `(kind, index, id)` 六元组、整批不写盘。
- 既有错误路径测试全部改到新形状（`text` / `glyph` / `style` / `widths` / `reflow` / `forms` /
  `images`，全仓已无 `contains("errors")` 这类旧形状断言）。
- manifest：`edit.outputSchema.properties.errors` 声明完整 item schema（`kind.enum` 三值、
  `index.minimum 0`、`required: [message, kind, index]`）+ `anyOf` 第三支（`required: ["errors"]`）；
  `edit.desc` 写明结构与 warnings 保持原样；`tests/manifest.rs` 新增第 9 组契约断言；
  `declared_capabilities_match_manifest`（drift）仍绿。
- `docs/specs/pdf-edit.md` 的契约变更清单补了这一条（含「message 措辞不变」的口径）。

**给票 12 的两条实测事实**：
1. **parse 阶段的逐项失败不进 `errors[]`**：像 `fields[0] 只能给 id 或 name 之一`、
   `images[0] 需要 id 或 bbox`、`edits[0] 需要 id 或 find 之一` 是顶层纯文本错误
   （`ToolOutcome::error(字符串)`，没有 `{errors: [...]}` 信封），页面要按「兜底纯文本错误」展示。
2. 页面只要按 `kind` + `index` 映射回草稿项即可；`id` 用来交叉核对（同一批里同下标多义时更稳）。
   `message` 自带 `edits[i]：` 前缀，直接展示即可，不必在页面里剥。

## Comments

### comment 1

票 06 已完成：errors[] 结构化（message + kind + index + id?），manifest / 文档 / 测试同步，cargo test 124 绿。
