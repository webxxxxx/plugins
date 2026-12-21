# 06: 子集缺字报错 + 度量降级

Status: closed

**What to build:** 新文字需要的字形不在嵌入字体子集里 → 报错并**列出缺字**（不做字形补齐）；字体既无嵌入度量、也非标准 14 字体 → 该段降级为「只改内容不重排」并给出提示。

**Blocked by:** 05（增删 + 重排）

**Status:** done（commit 9b13cee）

- [x] 子集缺字 → 返回错误并列出缺的字（不静默回退成 `?`/空）
- [x] 无度量来源的字体 → 降级「只改内容不重排」并提示
- [x] 标准 14 字体 → 用内置度量重排
- [x] 嵌入字体 → 用自带度量重排

**落地**
- 内容改写不再走 `replace_text(..., Some("?"))`：新增 `write_op_text` / `replace_line_text`，按目标 `Tj`/`TJ` 当前生效字体的编码（含 `Differences` + `ToUnicode` 的嵌入子集字体）写回，操作序列不变；覆盖 `Tj` 与 `TJ` 数组。
- 缺字判据 = 编码往返：`string_to_bytes(单字)` 为空、或解不回同一个字 → 记入缺字。`errors[]` 里逐字列出缺的字与字体名（`edits[i]：字体 X 的子集里没有这些字的字形：α、β`），整批不写盘。
- `metrics_for` 返回 `None` 时不再报错：跳过宽度判断与重排、只做内容替换，并在 `edit` 输出的 `warnings` 里给一条中文提示。
- 标准 14 / 嵌入字体的重排由票 05 的 `metrics.rs` 承担，本票补测试确认（`tests::reflow::edit_reflow_measures_standard14_and_embedded_fonts`）。
- `tests::reflow::edit_reflow_rejects_font_without_metrics` 改名为 `edit_reflow_degrades_when_font_has_no_metrics`，断言降级成功 + `warnings` 非空。
- 新增 `src/tests/glyph.rs`（4 条）：子集缺字、标准 14 编不出的字、一次列出多个缺字、`Differences` 编码写回。
- `cargo test --offline` → 46 passed（41 + 新增 5）。
