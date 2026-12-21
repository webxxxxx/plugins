# 03: 文字内容改写（lopdf 原地改 Tj/TJ）

Status: closed
**What to build:** `edit` 能力支持「改文本内容」：按 `inspect` 的片段 id（或文本查找兜底）定位，用 `lopdf` **原地**改 `Tj`/`TJ` 字符串（不动内容流结构），改前/改后 `extract_text` 比对只差该段。

**Blocked by:** 02（写回边界与参数校验）

**Status:** done（已实现：`edit` 的 `edits` 用 lopdf 原地改 Tj/TJ；新增 6 个测试，`cargo test` 16 passed）

- [x] `edit` 接受「按 id」「按文本查找」两种定位，能改到指定文字行的内容
- [x] 用 lopdf 原地改 `Tj`/`TJ` 字符串，不重排内容流结构（视觉与文本结构保持）
- [x] 改前/改后 `lopdf::extract_text` 比对：差异只出现在被改的那段
- [x] 找不到目标 → 整批不写盘，返回 `errors[]`

## Comments

### comment 1

done —— edit 新增 edits[]（按 id / find 定位）；lopdf 原地改 Tj/TJ；extract_text 比对只差该段；找不到目标整批不写盘 + errors[]；cargo test 16 passed；提交 5d798e6

### comment 2

**03 已实现（提交 `5d798e6`）**

- **入参**：`edit` 新增 `edits: [{ id | find, text, page? }]` —— 按 `inspect` 的片段 id（`p{页}-t{序号}`，页 0 起）或按文本 `find` 定位，`text` 是新内容；`find` 可带 `page`（0 起）限定一页，缺省全文档。
- **原地改**：`lopdf::Document::replace_text(page, old, new, Some("?"))` 改 `Tj`/`TJ` 字符串，不重构内容流（测试断言改前后**操作序列完全一致**）。
- **命中判定**：改前/改后 `doc.extract_text(&[page])` 比对；变了才算命中。任一条找不到 → `ToolOutcome::error({"errors":[…]})`，**一个字节不写盘**。
- **写回**：lopdf `save` 到临时文件 → `fs::rename` 原子替换；沿用 02 的 read_root/write_root、锁、overwrite 规则。无 `edits` 时行为与 02 完全一致（原样另存）。
- **输出**：`{ out, bytes, edits: <命中页数> }`；manifest 的 edit inputSchema/outputSchema/desc 同步更新。
- **测试**：`cargo test` **16 passed**（原 10 + 新 6：按 id 改、按 find 改、extract_text 差异只在该行、找不到目标不写盘+errors[]、坏 edits 报错、内容流操作序列不变）。

**已知限制**（留给后续）：`replace_text` 只匹配「整段解码文本 == 目标文本」的单个 `Tj`/`TJ` —— 一行被拆成多个 Tj 拼成时匹配不上（报「找不到目标文本」）；同一文本在页上多次出现时会全被换掉。

### comment 3

提交哈希更正：amend 之后为 `d7c1134`（含票文件归档）。


