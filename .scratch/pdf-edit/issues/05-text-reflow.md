# 05: 文字增删 + 段落内重排（ttf-parser 度量 + 行宽）

Status: closed

**What to build:** `edit` 支持在文字行内插入/删除字符，并按行宽在**段落内**重算断行（用 `ttf-parser` 取字形宽度）；超宽报错/警告；不流向其它段落、不做整页/块级流式排版。

**Blocked by:** 04（文字样式）

**Status:** done（commit e6bfd88）

- [x] 插入/删除字符后，该行按行宽重算断行（行内重排）
- [x] 超宽时报错/警告（不静默溢出）
- [x] 不流向相邻段落；不做跨段流式排版
- [x] 重排只用 `ttf-parser` 的字形度量 + 行宽，不依赖外部排版引擎

**落地**
- `edits[]` 新增 `insert {at,text}` / `delete {from,len}` / `line_width` / `reflow`；`text` / `insert` / `delete` 三选一，越界与冲突进 `errors[]`。
- `src/metrics.rs`：度量优先级 `/Widths` → 嵌入字体程序（ttf-parser cmap + glyph_hor_advance）→ 标准 14 内置 AFM 表（ASCII 32..126，Courier 600，斜体取正体）→ 无度量。
- `line_width` 缺省 = 页宽（CropBox，无则 MediaBox，沿 /Parent 继承）− 2 × 本行起点 x。超宽才重排；不超宽仍走 `replace_text` 原地改（操作序列不变）。
- 重排：贪心断行（拉丁按空格、CJK 按字），第一行原地 `Tj`，之后每行 `T*` + `Tj`，行高 = 字号×1.2，用 `TL` 给出并在末尾还原（lopdf 的 `extract_text` 只在 `Tf`/`'`/`"`/`T*`/`ET` 断行，`Td` 不产生换行）。只重写命中的那一个 `Tj`/`TJ`。
- 断行后仍有一行超宽 → 整批不写盘，`errors[]` 说明哪行、需要多宽、上限多少。
- 无度量来源时本票**报错**（票 06 改成降级 + `warnings` 提示）；`edit` 输出新增 `warnings` 字段。
- 已知折扣：行起点 x 只取最近一次 `Td`/`Tm`/`TD` 的绝对值，不做多次 `Td` 累加；`reflow` 与样式同条 edit 时重排会让样式找不到目标操作（静默跳过）。
- `cargo test --offline` → 41 passed（原 30 + 新增 11）。
