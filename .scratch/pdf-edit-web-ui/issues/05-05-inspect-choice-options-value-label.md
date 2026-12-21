---
id: 05-05-inspect-choice-options-value-label
title: "05: inspect 的 choice 字段加 options: [{value, label}]"
status: open
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 05: inspect 的 choice 字段加 options: [{value, label}]

**What to build:** `inspect` 的 `fields[]` 对 `choice` 字段加 `options: [{value, label}]`（`/Opt` 的导出值与显示值；`forms.rs` 已经解析成 `(导出值, 显示值)`，只是没进 JSON）。页面靠它出下拉，避免值不在 `/Opt` 里被整批打回。

**Blocked by:** 无（可立即开工）

**验收**
- [ ] `choice` 字段返回 `options` 数组，字符串元素时 `value == label`，`[导出值, 显示值]` 时两者分别对应
- [ ] 非 `choice` 字段的 `options` 行为写明（空数组或缺省）并测到
- [ ] `/Opt` 缺失或非法时 `options` 有确定行为
- [ ] manifest 的 `outputSchema` 与 `CAPABILITIES` 同步，drift 测试通过

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 3 条）。
