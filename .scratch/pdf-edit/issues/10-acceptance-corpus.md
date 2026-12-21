# 10: 验收闭环 — 文本抽取比对 + 合成语料

Status: closed

**What to build:** 建立「改前/改后 `extract_text` 比对」的验收手段与合成 PDF 语料基线（文字层 / 表单 / 图片 / 子集字体 / 扫描件 / 加密），让 `cargo test` 覆盖外部行为。

**Blocked by:** 01（inspect 骨架）

**Status:** done（commit 7f71c6a）

- [x] 合成语料生成：文字层 / 表单 / 图片 / 子集字体 / 扫描件 / 加密（各 1+ 个）
- [x] 改前/改后 `extract_text` 比对：差异只在被改的那段
- [x] 测试只测外部行为（调能力看 JSON 结果与输出文件）
- [x] 不做渲染比对

**落地**
- `src/tests/` 子模块拆分（boundary / text / style / corpus / acceptance），`main.rs` 只留 `#[cfg(test)] mod tests;`，行为零变化。
- `src/tests/corpus.rs`：`write_text_pdf` / `write_form_pdf` / `write_image_pdf` / `write_subset_font_pdf` / `write_scanned_pdf` / `write_encrypted_pdf`，全部代码生成、无二进制资产，供后续票复用。
- `src/tests/acceptance.rs`：`assert_only_edited_line_changed` + 7 条语料验收测试。
- `cargo test --offline` → 30 passed。
- 现状记录：加密语料当前 inspect 不会拒绝（票 09 处理）；表单语料当前 inspect 只报正文（票 07 处理）。
