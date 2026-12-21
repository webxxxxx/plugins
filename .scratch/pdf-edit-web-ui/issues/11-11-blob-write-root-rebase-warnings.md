---
id: 11-11-blob-write-root-rebase-warnings
title: "11: 保存与另存（blob 下载 / write_root 落盘 / rebase / 计数与 warnings）"
status: open
labels: [ready-for-agent]
blocked_by: [3, 9]
part_of: pdf-edit-web-ui/spec
---

# 11: 保存与另存（blob 下载 / write_root 落盘 / rebase / 计数与 warnings）

**What to build:** 提交与保存。「保存」= 一次 `edit`（`output: "blob"`）把全部草稿提交并把改好的 PDF 用 `downloadBlob` 下载回本机；「另存」= 一次 `edit`（`output: "file"` + `out` 填 `write_root` 相对路径）并把落盘路径回显在页面上。`write_root` 未配置时照写但页面顶部显式提示「另存可写到任意路径」。提交成功后：**源切到刚产出的文件**（下载场景换成返回的 `$blob`；另存场景换成 `write_root` 路径）、草稿清空、自动重新 `inspect` + 重新渲染；显示本次 `edits` / `fields` / `images` 计数与 `warnings`。源 blob 过期（2h TTL）时提示重新上传。

**Blocked by:** 03（`output: "blob"`）、09（草稿）

**验收**
- [ ] 保存：一次 `edit` 调用（`output: "blob"`、草稿拼成 `edits`/`fields`/`images`），随后 `downloadBlob` 拿到改好的 PDF
- [ ] 另存：`output: "file"` + `out` 相对路径，页面回显落盘路径；`write_root` 为空时顶部有提示
- [ ] 成功后源换成刚产出的文件（下一次保存不再重放旧草稿），草稿清空，视图按新快照刷新（新 `inspect` + 新渲染）
- [ ] 显示 `edits`/`fields`/`images` 计数与 `warnings`
- [ ] 源 blob 失效时页面提示重新上传，不发出必然失败的调用
- [ ] 失败（`isError`）时不改源、不丢草稿

见 `.scratch/pdf-edit-web-ui/spec.md`（User Stories 24–31；Implementation Decisions §页面结构与数据流）。
