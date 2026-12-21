---
id: 03-03-edit-output-file-blob-blob-blob
title: "03: edit 加 output: \"file\" | \"blob\"（blob 模式返回 $blob）"
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 03: edit 加 output: "file" | "blob"（blob 模式返回 $blob）

**What to build:** `edit` 加可选 `output: "file" | "blob"`（默认 `file`）。`blob` 模式把结果写进宿主 `incoming` 目录并返回 `$blob`（`BlobWriter`），**不接受** `out` / `overwrite`（给了就报错）；`file` 模式行为完全不变。这是页面「保存 = 下载」的出口。

**Blocked by:** 无（可立即开工）

**Status:** done —— `e591db1` + 评审收口 `8aab774`；`cargo test --offline` **101 passed**

**验收**
- [x] `output: "blob"` 时返回 `$blob`（`structuredContent.$blob`），文件内容与 `file` 模式对同一次改动写出的文件等价 —— `ToolOutcome::Blob`；用例 `edit_blob_output_returns_the_edited_pdf_as_a_blob`（`%PDF` 魔数 + 文本抽取比对）、`edit_blob_output_matches_what_file_mode_writes`（两种 output 文本抽取一致）、`edit_blob_output_also_covers_the_plain_copy_branch`（无 edits 的原样另存分支）
- [x] `output: "blob"` + `out` 或 `overwrite` → `isError` 并说明互斥 —— `edit_blob_output_rejects_out_and_overwrite`（含两者同给时消息都点出来、`out: null` 等于没给、`overwrite: false` 也算给了这三条边界）
- [x] 缺省 `output` 等于 `file`，老调用方行为不变 —— `edit_output_defaults_to_file_and_rejects_unknown_values`；原有测试全绿
- [x] `output` 取值非法 → `isError` —— 同上（`"pdf"` / `"BLOB"` / `1`），并断言不写盘
- [x] manifest 的 `inputSchema` / `outputSchema` / `desc` 与 `CAPABILITIES` 同步，drift 测试通过 —— `manifest_edit_declares_output_modes` + `manifest_edit_output_schema_covers_both_output_modes`

**落地**

- `edit.output` 解析成 `EditOutput`（`file` / `blob`），再算出 `EditSink`（`File` / `Blob { temp, name }`）：blob 模式不碰调用方路径——产物先落 `temp/pdf-edit-out-{pid}-{nanos}.pdf`，`deliver` 把它读进 `BlobWriter` 后**无论成败都删掉**（评审查出的泄漏路径已堵）。
- `deliver` 收口两种返回：`File` 原样返回那份 JSON 结果，`Blob` 返回 `$blob`；结果名沿用输入 PDF 的文件名（`report.pdf` 改完下载回来还是 `report.pdf`，取不到才用 `edited.pdf`）。
- blob 模式**不需要**同路径锁，也没有「目标已存在」这回事（`overwrite` 与 `out` 本来就互斥）。
- manifest：`edit.inputSchema.properties` 加 `output`（`enum: ["file","blob"]`）；`outputSchema` 改成 `anyOf` 两支（file 分支 required 六个字段 / blob 分支 required `$blob`），`properties` 补 `$blob`；`desc` 与 `out` / `overwrite` 的描述都写明 blob 模式的约束。
- `docs/specs/pdf-edit.md` 的「恒返回」改成「在 `output: "file"` 下恒返回」。

**给票 11 的前提（实测，已同步进 spec）**：`output: "blob"` 的结果被宿主替换成 `resource_link` + `structuredContent.$blob`，插件**带不出** `edits` / `fields` / `images` 计数与 `warnings`（`ToolOutcome::Blob` 只有 path/name/mime）。所以「保存（blob）」这条路径拿不到计数与降级提示，只有「另存（file）」能拿到 —— 票 11 要么把计数显示限定在另存路径，要么先扩 SDK 让 blob 结果带载荷。

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 4 条）。

## Comments

### comment 1

票 03 完成：edit 加 output: "file" | "blob"（blob 模式返回 $blob），commit e591db1 + 8aab774，cargo test 101 passed

### comment 2

done —— commit `e591db1`（实现）+ `8aab774`（两轴评审收口）；`cargo test --offline` **101 passed / 0 failed**；`cargo fmt` 干净。分支 `feat/pdf-edit-spec-v1`。

**两轴评审（子代理）发现与处置**
- 两轴都指到同一条真问题：**`edit.outputSchema` 没跟着 `output` 模式改**（仍写死 required 六个字段，而 blob 模式不返回它们），而原测试只改了注释没改断言，等于验收 ⑤ 少验一格。→ 已把 `outputSchema` 改成 `anyOf` 两支（file: 六个字段 / blob: `$blob`），`properties` 补 `$blob`；测试改成 `manifest_edit_output_schema_covers_both_output_modes`，逐支断言 required 集合。
- **临时产物泄漏**（Spec 轴 C3）：`deliver` 原来先 `read` 再删，`read` 失败会把一份改好的 PDF 留在 temp。→ 现在先 `read` 结果，**无论成败都删**，再决定报错还是写 blob。
- **blob 模式丢 `warnings` 与计数**（Spec 轴 C1）：这是 SDK 形状决定的（`ToolOutcome::Blob` 只有 path/name/mime，宿主把结果替换成 `$blob`），票 03 内改不了。已写进 `.scratch/pdf-edit-web-ui/spec.md` 的「实测约束」并作为前提转给票 11（计数显示限定在另存路径，或先扩 SDK）。
- 其它已修：结果名写死 `edited.pdf` → 沿用输入文件名；互斥报错只提第一个键 → 两个都提；`out: null` / `overwrite: false` 边界补测试；`deliver` 的 `fields: Value` 改名 `result`（本仓 `fields` 专指表单字段）；`deliver` 里不可达的 `None` 分支删掉（改成 `EditSink` 直接带 `temp` 与结果名）；`edit` 的过期文档注释；`docs/specs/pdf-edit.md` 的「恒返回」措辞。
- 保留未改（记录在案）：`output` 的校验仍在 `checked_target`（会读盘）之后，纯参数错配先做一次读盘；`blob` 产物仍是整份读进内存（`max_bytes` 默认 64 MiB，可接受）；`edit.desc` 越来越长是存量问题；`temp_dir` 守卫句现在两份（`render` 与 `edit`），没再抽小 helper。

**已验证的边界口径**：`out: null` 视作没给（放行）；`overwrite: false` 视作给了（报错）；两者一起给时消息同时点出 `out / overwrite`。

