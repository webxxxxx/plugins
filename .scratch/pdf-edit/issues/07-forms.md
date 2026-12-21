# 07: 表单 — 改已有 AcroForm 字段值

Status: closed

**What to build:** `edit` 支持改已有 AcroForm 字段的值（文本 / 勾选 / 下拉），**保留可交互性、不拍平**；`inspect` 补上表单字段清单（id/name/type/bbox）。不新增字段。

**Blocked by:** 02（写回边界与参数校验）— 可与 03–06 并行

**Status:** done（commit af96f3d）

- [x] `inspect` 返回表单字段清单（id、name、type、bbox）
- [x] `edit` 改已有文本字段值、勾选框、下拉选择
- [x] 改后字段仍可交互（不拍平）
- [x] 不新增字段（第一版不做）

**落地**
- 新增 `src/forms.rs`：遍历页面 `/Annots` 收 Widget，`/T` `/FT` `/V` 沿 `/Parent` 继承链解，`/Rect` 归一到左上原点。
- `inspect` 每个 page 新增 `fields[]`：`{id: "p<页>-f<序号>", name, type: "text"|"checkbox"|"choice", bbox, value}`，序号按该页 `/Annots` 顺序，与文字行 id `p<页>-t<序号>` 同风格。
- `edit` 新增顶层入参 `fields[]`（`id` 或 `name` + `value`）：文本字段写 `/V`；勾选框写 `/V` + `/AS`（开状态名取 `/AP /N` 里除 `/Off` 外的键，退化为 `/Yes`）；下拉写 `/V` + `/I`，`/Opt` 同时支持字符串与 `[显示值, 导出值]` 两种形态，越界报错。
- 不拍平：不改 `/Annots`、不删 `/AcroForm`，只在 `/AcroForm` 上置 `/NeedAppearances true` 让阅读器重算外观流。
- `fields` 与 `edits` 同一原子批次，任一失败整批不写盘并返回 `errors[]`；`edit` 输出新增 `fields` 计数。
- 不做新增字段。两个能力的 `desc` / `inputSchema` / `outputSchema` 已同步。
- 新增 `src/tests/forms.rs`（9 条）；`corpus_form_pdf_exposes_acroform_fields` 改写为断言字段清单。
- `cargo test --offline` → 55 passed（46 + 新增 9）。
