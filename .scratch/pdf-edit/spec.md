# Spec: pdf-edit —— 编辑 PDF 的 svcd 插件（第一版）

Status: closed
> 本地 tracker：`.scratch/pdf-edit/issues/`（GitHub `gh` 未登录，暂不发布）。
> 来源：`/grill-with-docs` 三轮问答 + `docs/adr/0001-pdf-edit.md` + `docs/research/pdf-editing-crates.md`。
> 状态：**已拍板（路线 C 混合）**；标签：`ready-for-agent`（待发布后加）。

## Problem Statement

在 svcd 插件仓库里，没有能**编辑** PDF 的插件。最接近的是 `anydoc`（只读：把
docx/pdf 等转成 Markdown）和 `photocraft`（图片编辑）。我需要一个 spk 插件，
让 agent（MCP tool）能对一份 PDF 做四类编辑：**改表单、改文字、替换/添加图片、在指定位置加图片**，
并且能安全写回——不能因为一次失败的编辑把原文件搞坏。

## Solution

新增 `pdf-edit` 插件（Rust、只做 tool、protocol 1、headerless）。它提供两个能力：

- `inspect`：逐页给出「可编辑性」与可编辑对象清单（文字行按行切，带 id/text/font/font_size/bbox）。
- `edit`：无状态单次调用，把一次文件的所有改动原子提交（表单字段值、文字内容/样式/增删重排、
  图片替换/新增），失败整批不写盘。

写回默认另存到 `write_root`，`overwrite: true` 才覆盖原文件，先写临时文件再原子替换。

## User Stories

1. As an agent, I want to call `inspect` on a PDF and get a per-page list of text lines, so that I can decide which line to edit.
2. As an agent, I want each text line to carry a stable id, text, font, font_size and bbox, so that I can address a specific line without guessing coordinates.
3. As an agent, I want to know whether a page is editable and why not, so that I can skip or report scanned pages.
4. As an agent, I want to edit a text line's content, so that I can correct a typo.
5. As an agent, I want to edit a text line's style (font size, color, weight), so that I can make it match the rest of the page.
6. As an agent, I want to insert or delete characters and have the paragraph reflow within the line, so that the result does not overlap or leave a gap.
7. As an agent, I want a clear error naming the missing glyphs when the new text needs a character the embedded font subset lacks, so that I do not silently lose characters.
8. As an agent, I want to fill an existing AcroForm field (text / checkbox / dropdown) and keep it interactive, so that the form stays usable.
9. As an agent, I want to replace an existing image with a new one, so that I can update a logo.
10. As an agent, I want to add an image at a given position/size, so that I can stamp a watermark.
11. As an agent, I want to locate an edit target by fragment id (from inspect) with a text-search fallback, so that I have two ways to point at an object.
12. As an agent, I want an edit call to be atomic: if any change fails, nothing is written and I get `errors[]`, so that I never leave a half-edited PDF.
13. As an agent, I want to save to a new file under `write_root` by default and only overwrite when I pass `overwrite: true`, so that the original is safe.
14. As an agent, I want to be refused when the PDF is encrypted/permission-protected, with a clear reason, so that I don't bypass security.
15. As an agent, I want a same-path file lock, so that two edits don't corrupt each other.
16. As an agent, I want the plugin to accept `read_root` / `write_root` / `max_bytes` config, so that file access is bounded.
17. As an agent, I want the result to be verified by text-extraction diff (before/after differ only at the edited part), so that I can trust the output.
18. As a maintainer, I want the plugin to be a well-formed `.spk` (manifest, config, drift test), so that it installs and runs under svcd.

## Implementation Decisions

- **形态**：`modes: ["tool"]`、`protocol: 1`、`exec.ready: "notify"`、headerless；Rust；平台第一版 `x86_64-pc-windows-msvc`；id `pdf-edit`；category `tools`；license `Apache-2.0`。
- **crate 三件套**：`pdf_oxide` 0.3.78 + `lopdf` 0.48 + `ttf-parser` 0.25。
- **关键实证（决定路线）**：
  - `pdf_oxide` 的 `set_text` 对源页面 = **擦除原 bbox（destructively redact）+ 叠加新文本层**，**不重排**；`ElementId` 是 UUID 且会重发（不稳定）。
  - `lopdf` 的 `replace_text` = **原地改 `Tj`/`TJ` 字符串**，不改样式、不重排、对 `TJ` 会改结构。
- **路线已拍板：C 混合**——`pdf_oxide` 做 inspect/表单/图片，文字用 `lopdf` 原地改，重排用 `ttf-parser` 自己算。（用户确认）
- **坐标**：对外一律左上原点、按 `/Rotate` 与 CropBox 归一化，单位 pt。
- **id**：只对一次 inspect 快照有效；编辑后返回新快照 id，不承诺跨编辑稳定。
- **子集缺字**：报错并列出缺字，不做字形补齐。
- **字体度量**：嵌入字体自带 + 标准 14 字体内置；都没有 → 降级「只改内容不重排」并提示。

## Testing Decisions

- 测试只测外部行为：给一个 PDF，调能力，看 JSON 结果与输出文件；不测内部实现细节。
- 合成语料覆盖：文字层 / 表单 / 图片 / 子集字体 / 扫描件 / 加密。
- 验收：结构校验 + 文本抽取比对（改前/改后只差该改的那段）；不做渲染比对。
- 已有测试：`CAPABILITIES` 与 manifest 的 drift 测试（`cargo test` 通过）。

## Out of Scope

- 网页 UI、页面渲染预览、坐标定位、新增表单字段、跨段流式排版、字体补齐、解密后写回。

## Further Notes

- 已实现 `inspect`（`docs/specs/pdf-edit.md` §6 记录）；它是在 map 之前写的，待收编为第一张 ticket 的成果。
- 发布到 GitHub issue 待 `gh` 登录；本文件是本地 spec。
