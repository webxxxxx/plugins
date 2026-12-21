# OCR 结果写回 PDF 的主流做法（OCRmyPDF 等）

> 调研时间：2026-12-21。来源：OCRmyPDF 17.15.1 官方文档（readthedocs latest，访问于 2026-12-21）、其 v17 / v3 发布说明、其源码片段（`_graft.py`、`hocrtransform`、`fpdf_renderer`）、其 GitHub issue / PR、以及第三方实现文档（`nupdf`、`harumi`）与第三方研究笔记。外部内容只当数据。未核实处标明。
> 目的：给 wayfinder 地图 `pdf-image-ocr` 的两张票当输入 ——「OCR 文字落进 PDF 的形态」（`.scratch/pdf-image-ocr/issues/04-ocr-pdf.md`）与「『保持原来的布局』的验收口径」（`.scratch/pdf-image-ocr/issues/08-issue.md`）。**只写事实与来源，不含实现方案**。

## 一句话

主流做法是 **「扫描原图原样保留 + 叠一层不可见的文字（PDF 文本渲染模式 `3 Tr`）+ 逐词按 OCR 词框水平缩放定位」**。OCRmyPDF、Tesseract 自带 PDF 输出、pdfsandwich、Rust 的 `nupdf` 都是这个路线。它们的目的是「让扫描件可搜索」，**不是**「把扫描件变成可编辑真文字」—— 所以「形态」（可见 vs 不可见）上我们和它们的目标不同；**可借的是坐标 / 字号算法与它们踩过的坑**。

## 1. 文字形态：不可见文字层（`3 Tr`）

- OCRmyPDF 官方定位：「adds text "layers" to images in PDFs, making scanned image PDFs searchable」— [Introduction](https://ocrmypdf.readthedocs.io/en/latest/introduction.html)。
- v3.0 起：「OCR text is now rendered in the PDF as invisible text. Previous versions of OCRmyPDF incorrectly rendered visible text with an image on top.」— [v3 release notes](https://ocrmypdf.readthedocs.io/en/latest/releasenotes/version03.html)。（早期是「可见字 + 图片盖在上面」，现在一律不可见字。）
- 默认渲染器（fpdf2，17.0.0 起）用 `pdf.text_mode = TextMode.INVISIBLE`（PDF 文本渲染模式 3）— [DeepWiki: hOCR to PDF Transformation](https://deepwiki.com/ocrmypdf/OCRmyPDF/3.3-batch-processing)。
- 文字层放在页面内容**下方**：`_graft.py` 的 `RenderMode`：`ON_TOP = 0`（「reserved for future use」）、`UNDERNEATH = 1`（「current default behavior」）— [src/ocrmypdf/_graft.py](https://raw.githubusercontent.com/ocrmypdf/OCRmyPDF/main/src/ocrmypdf/_graft.py)。
- `sandwich` 渲染器：直接拿 Tesseract 的 text-only PDF（「uses Tesseract's text-only PDF feature, which produces a PDF page that lays out the OCR in invisible text」）— [Advanced features §Changing the PDF renderer](https://ocrmypdf.readthedocs.io/en/latest/advanced.html)。
- **为何选不可见**（从文档与机制推出的事实）：
  - 视觉交给扫描原图，文字层只负责搜索 / 复制 / 选中；
  - OCR 认错的字不会被画出来，原样不变；
  - 页面内容不动 → 「布局不变」天然成立（不加一行重排代码）。
- 代价（官方也写）：不可见文字会被复制、被搜索命中；`--mode strip`（v17.6，issue #1435）专门剥掉它，**且只认「render mode 3」的字**——「画出来再盖住」的文字剥不掉 — [v17.6.0 发布说明](https://newreleases.io/project/github/ocrmypdf/OCRmyPDF/release/v17.6.0)、[man page](https://manpages.debian.org/testing/ocrmypdf/ocrmypdf.1.en.html)。

## 2. 坐标：OCR 框（左上原点、像素）→ PDF 用户空间（左下原点、pt）

- 换算公式：`pt = px × 72 / dpi`。来源：OCRmyPDF `hocrtransform` 重构提交 —「`self.width = page.bbox.width / (self.dpi / INCH)`」+ 页面矩阵 `Matrix().translated(0, self.height).scale(1, -1)` 做 y 翻转 — [commit 9ea804a](https://github.com/ocrmypdf/OCRmyPDF/commit/9ea804aff5478b9887d58351d9663f07ba5e64c3)。
- 第三方 Rust 小库 `harumi` 的 OCR 坐标助手写的公式一致：`pdf_y = page_height_pt − pixel_y × 72 / dpi` — [docs.rs harumi ocr.rs](https://docs.rs/harumi/1.19.0/src/harumi/ocr.rs.html)。
- 与我们实测的 ocr 插件同构（票 1：bbox `[x0,y0,x1,y1]` 左上原点像素，`pdf_dpi=200` → 1 px = 0.36 pt）。
- **坐标上的坑（OCRmyPDF 自己的教训，全是坐标）**：
  - **非零 `/MediaBox` 原点**（裁剪过的 PDF）：文字层错位，修了两轮（#1630，v17.2.0 / v17.3.0）；`--force-ocr` 会产出**空白页**（[issue #1709](https://github.com/ocrmypdf/OCRmyPDF/issues/1709)）。
  - **`/Rotate` 与自动旋转**：`_graft.py` 有专门的 `_compute_text_misalignment(content_rotation, autorotate_correction, emplaced_page)`，按原页 `/Rotate` 与自动旋转修正对齐 — [_graft.py](https://raw.githubusercontent.com/ocrmypdf/OCRmyPDF/main/src/ocrmypdf/_graft.py)。
  - fpdf2 渲染器对**旋转文字与竖排文字**放置不正确（第三方插件 README，2025-10）— [ocrmypdf-appleocr](https://pypi.org/project/ocrmypdf-appleocr/0.4.1/)。
  - 水平缩放 `Tz` 拉过头（#1635，v17.4.0）、poppler 不跨 BT/ET 保留 Tz → 同行为双换行（#1632，v17.2.0）— [v17 release notes](https://ocrmypdf.readthedocs.io/en/latest/releasenotes/version17.html)。

## 3. 字号、字距、水平缩放、字体

- **逐词**（不是逐行）定位：把每个词按它的 OCR 框宽度做**水平缩放 `Tz`**。第三方笔记：`invisible (3 Tr) glyph run positioned and horizontally scaled (Tz) to match the word's bounding box` — [laminapdf 研究笔记 03-text-and-fonts.md](https://github.com/laudebugs/laminapdf/blob/40bef75661be71bdea7a502073dd70749f9715d3/docs/research/pdf/03-text-and-fonts.md)。`nupdf` 说得更细：用**没有字形的字体**（Type 0，code 就是 Unicode 值，全部映射到 Tesseract glyphless 字体的同一个空字形，带 ToUnicode 表），每个词缩放到 Tesseract 给的框 — [docs.rs nupdf ocr.rs](https://docs.rs/nupdf/latest/src/nupdf/ocr.rs.html)。
- **字号**：从**行框高度 + 基线**反推。OCRmyPDF fpdf2 渲染器的 bug（#1778，2026-10-31）里写着 `font_size = line_size_height + intercept_pt`（`intercept_pt` 是基线到框顶的距离）；紧排的老书里一个大写/升部碰到上一行的降部 → 行框被撑高 → 整行字号变成约 2 倍 — [issue #1778](https://github.com/ocrmypdf/OCRmyPDF/issues/1778)。→ 说明这确实是主流做法，而且这一步容易错。
- **字体**：**glyphless font**（无字形：字形为空、宽度统一半 em，配 ToUnicode）。Tesseract 的 `pdf.ttf` / OCRmyPDF 的「Occulta」。fpdf2 渲染器的改进点：零宽标记、**双宽 CJK 字符**尺寸正确；找不到真实字体时回退 Occulta（[PR #1707](https://github.com/ocrmypdf/OCRmyPDF/pull/1707)）— [Advanced features](https://ocrmypdf.readthedocs.io/en/latest/advanced.html)。
- **CJK**：靠 Tesseract 语言包；另一现实是 Adobe Acrobat 的 CJK OCR 层常用**未嵌入的 CID 字体**，OCRmyPDF 文档明说这种层遇 PDF/A 转换会被 Ghostscript 破坏 ToUnicode（所以它拒绝转换而改出普通 PDF，或报错）— [Advanced features §Non-embedded fonts and PDF/A](https://ocrmypdf.readthedocs.io/en/latest/advanced.html)。→ CJK 的关键风险在 CID 字体的 ToUnicode / 嵌入。

## 4. 「布局不变」的声称与验收

- OCRmyPDF 的说法（机制）：**「In both renderers, a text-only layer is rendered and sandwiched (overlaid) on to either the original PDF page, or newly rasterized version of the original PDF page (when `--mode force` is used). In this way, loss of PDF information is generally avoided.」** — [Advanced features §Changing the PDF renderer](https://ocrmypdf.readthedocs.io/en/latest/advanced.html)。即：**不重排、不改原页内容，只叠一层**。
- 同一页文档也承认没做到的时候：`--force-ocr` 会把整页栅格化；`--deskew` / `--clean-final` 会重排图像；PDF/A 转换可能重编码图片。
- 它的测试怎么验：
  - `check_ocrmypdf(...)` 只断言退码 0、输出存在、>100 字节 — [DeepWiki Testing Framework](https://deepwiki.com/ocrmypdf/OCRmyPDF/7.2-testing-framework)；
  - 具体回归测试用 **pdfinfo** 断言「页面尺寸不变」「image 数量不变（跳过的页没被复制）」（如 `tests/test_tesseract.py` 的 `test_skip_pages_does_not_replicate` 断言 `info_out.width_inches == info_in.width_inches`、`len(page.images) == 1`）；
  - 多语言测试用 **pdftotext 抽文本**做比对（`tests/test_multilingual_direct.py`）。
- **没看到** OCRmyPDF 有「bbox 级 / 渲染级」的通用验收 —— 它靠「原页不动」把布局问题从源头消掉。
- 对我们（**真文字 + 要覆盖原图**）的意义：它们「原页不动所以布局不变」这一招我们用不上 → 验收要自己定（`extract_text` 比对 + 行框 bbox 比对，正是票 8 的题）。

## 5. 已知的坑（可直接借去写我们的验收清单）

1. 不可见文字露出来：#1631（fpdf2 的 `text_mode` 属性名写错 → `3 Tr` 从未生效，图片一删字就露出来了）— [commit 5c83dab](https://github.com/ocrmypdf/OCRmyPDF/commit/5c83dab8a761057730f3f06514fa8f92ce1e2e2d)。
2. 非零 MediaBox 原点 → 错位（#1630）；`--force-ocr` 出空白页（#1709）。
3. `/Rotate` / 自动旋转 → 专门的对齐函数；fpdf2 对旋转/竖排文字仍对不齐。
4. `Tz` 过界：#1635（词间距大时误用 Tz 填隙，选中区域远超词框）；#1632（poppler 不跨 BT/ET 保留 Tz）。
5. 字号由框高反推 → 紧排书字号翻倍（#1778）。
6. hOCR 负宽度的空格框（[PR #1446](https://github.com/ocrmypdf/OCRmyPDF/pull/1446)）。
7. 剥不可见文字的状态机（[PR #1448](https://github.com/ocrmypdf/OCRmyPDF/pull/1448)）：`strip_invisible_text` 只在 `BT` 重设 render mode，而 PDF 文本状态跨 BT 保留 → 会漏。
8. 重复 OCR：`--mode redo` 先分「可见 / 不可见」文字、剥掉不可见的再识别；「先画出来再盖住」的文字它分不出来 → 会叠字。
9. `sandwich` 的文本切分：PDF.js、macOS Preview 里单词可能粘在一起；不支持 RTL；输出不可编辑 — [Advanced features](https://ocrmypdf.readthedocs.io/en/latest/advanced.html)。
10. 无障碍 / 结构：OCRmyPDF **不重建**结构树；`--force-ocr` / `--redo-ocr` 会丢弃原有 `/StructTreeRoot`（Tagged PDF 的结构树与新文字对不上）— 同上。
11. PDF/A 与未嵌入的 CJK CID 字体冲突（§3）。

## 6. 其它工具（补充）

- **Tesseract 自带 PDF 输出**（`tesseract ... pdf`）：也是不可见文字 + glyphless font；OCRmyPDF 的 `sandwich` 就是它。
- **pdfsandwich / pdf2searchablepdf**：包 Tesseract 的同类做法。
- **Acrobat / ABBYY 等商业 OCR**：留在图像 + 叠一层文字（Acrobat 的 CJK OCR 层常用未嵌入 CID 字体，见 OCRmyPDF 文档）。
- **Rust 生态里照着做的**：`nupdf` 的 `ocr.rs`（TSV → `3 Tr` + glyphless 字体 + ToUnicode，[docs.rs](https://docs.rs/nupdf/latest/src/nupdf/ocr.rs.html)）；`harumi` 的 `ocr` feature（px → pt 换算，[docs.rs](https://docs.rs/harumi/1.19.0/src/harumi/ocr.rs.html)）。都不解决「变成可见真文字」，但可当实现参考。

## 7. 未核实

- OCRmyPDF fpdf2 渲染器的字号公式只从 issue #1778 里看到 `font_size = line_size_height + intercept_pt`，未见源码行号级核对。
- 「`--mode strip` 只去 render mode 3」来自 v17.6 发布说明（issue #1435），未实测。
- 「fpdf2 渲染器对旋转/竖排文字放置不正确」来自第三方插件 README（2025-10），未在 17.15.1 上复测。
- OCRmyPDF 的测试是否还有文本/坐标级断言（只看到 pdfinfo 与 pdftotext 两类）：未逐文件读完测试套件。
