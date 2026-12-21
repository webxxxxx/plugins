---
id: 03-03-edit-output-file-blob-blob-blob
title: "03: edit 加 output: \"file\" | \"blob\"（blob 模式返回 $blob）"
status: open
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 03: edit 加 output: "file" | "blob"（blob 模式返回 $blob）

**What to build:** `edit` 加可选 `output: "file" | "blob"`（默认 `file`）。`blob` 模式把结果写进宿主 `incoming` 目录并返回 `$blob`（`BlobWriter`），**不接受** `out` / `overwrite`（给了就报错）；`file` 模式行为完全不变。这是页面「保存 = 下载」的出口。

**Blocked by:** 无（可立即开工）

**验收**
- [ ] `output: "blob"` 时返回 `$blob`（`structuredContent.$blob`），文件内容与 `file` 模式对同一次改动写出的文件等价（文本抽取比对一致）
- [ ] `output: "blob"` + `out` 或 `overwrite` → `isError` 并说明互斥
- [ ] 缺省 `output` 等于 `file`，老调用方行为不变（原有测试全绿）
- [ ] `output` 取值非法 → `isError`
- [ ] manifest 的 `inputSchema` / `outputSchema` / `desc` 与 `CAPABILITIES` 同步，drift 测试通过

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 4 条）。
