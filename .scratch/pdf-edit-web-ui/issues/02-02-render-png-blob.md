---
id: 02-02-render-png-blob
title: "02: 新能力 render —— 单页渲染成 PNG 的 $blob"
status: open
labels: [ready-for-agent]
blocked_by: [1]
part_of: pdf-edit-web-ui/spec
---

# 02: 新能力 render —— 单页渲染成 PNG 的 $blob

**What to build:** 新增能力 `render`：入参 `path`（接受 `{"$blob": id}`）+ `page`（0 起）+ `dpi`（默认 144）；返回该页 PNG 的 `$blob`。渲染用 `pdf_oxide` 自带的 `rendering::render_page`（`RenderOptions{dpi, format: Png}`）直出 PNG，**不引 pdfium、不加新依赖**。`render` 与 `inspect` / `edit` 过同一道拒绝闸门（`[need_password]` / `[permissions_deny_modify]` / `[encrypted_no_writeback]`）与同一份 `read_root` / `max_bytes` 边界。`CAPABILITIES` 与 `package/manifest.json`（含 `outputSchema`）同步。

**Blocked by:** 01（`$blob` 入参）

**验收**
- [ ] `tools/call render` 返回 `$blob`（PNG，`resource_link` + `structuredContent.$blob`）
- [ ] `dpi` 缺省 144；输出像素尺寸 ≈ 页尺寸(pt) × dpi / 72
- [ ] `page` 越界、`dpi` 非法（0 / 过大）返回 `isError` 且消息说明原因
- [ ] 加密 / 权限受限的 PDF 被拒，消息以稳定短语开头
- [ ] `{"$blob": id}` 与磁盘路径两条入口都通；`max_bytes` 超限被拒
- [ ] `CAPABILITIES` 与 manifest 的 drift 测试通过

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 1 条）。
