# Rust 做 PDF 编辑（改文字/表单/图片）：调研

> 调研时间：2026-12。所有结论带来源；未核实的写「未核实」，不猜。
> 目的：给 `plugins/pdf-edit` 第一版范围（见 `docs/adr/0001-pdf-edit.md`）做选型依据。
> 本文不做最终选型决策——那是下一步的事。

## 结论速览

| crate | 版本 | 许可 | 能读 | 能写 | 能改已有文字 | 能填表单 | 能插图片 | 备注 |
|---|---|---|---|---|---|---|---|---|
| `lopdf` | 0.48.0 | MIT | ✅ | ✅ | ⚠️ 有 `replace_text` / `replace_partial_text`，但只做「字符串替换 + 编码」 | 未核实（只有 annotation 读取 API） | ✅ `insert_image` | 唯一「能改字」候选；改字只到内容层，**无重排** |
| `printpdf` | 0.13.4 | MIT AND BSD-3-Clause | ✅（0.13 起） | ✅ | 未核实 | 未核实 | 有 images feature | 主打「生成 PDF」；读取是新加的 |
| `pdf`（pdf-rs org） | 0.10.0 | MIT | ✅ | ⚠️ 0.6.x 后「moved to pdf-canvas」 | ❌（描述是 "PDF reader"） | 未核实 | 未核实 | 是 reader/parser，不是编辑器 |
| `pdf-writer` | 0.16.0 | MIT OR Apache-2.0 | ❌（只写） | ✅ 低层写 | ❌ | — | 有 `ImageXObject` writer | typst 的底层 PDF 生成器；不做读取/编辑 |
| `pdfium-render` | 0.9.7 | MIT OR Apache-2.0 | ✅ | — | 未核实 | 未核实 | 未核实 | 绑定 Google PDFium（C++）；默认要外部 pdfium 库 |
| `ttf-parser` | 0.25.1 | MIT OR Apache-2.0 | — | — | — | — | — | 字形度量解析（`glyph_hor_advance` 等），不是 PDF 库 |
| `oxidize-pdf` | **5.9.0** | 未核实 | 未核实 | 未核实 | 未核实 | 未核实 | 未核实 | 确认存在：248k 下载，"Pure Rust toolkit for PDF generation, parsing, manipulation..." |
| `pdf_oxide` | 0.3.78 | MIT OR Apache-2.0 | ✅ | ✅ | ✅ **DOM 直接改**（`set_text`/`set_style`/`replace`/`append`） | ✅ `set_form_field_value` | ✅ `PdfImage` / `ImageElementCollectionEditor` | **最贴合 ADR 的候选**；有 editor/dom/form_fields |

**一句话**：**`pdf_oxide` 是目前最贴合 ADR 的候选**——它有 `editor` 模块（`DocumentEditor` + DOM），
`PdfText` 提供 `set_text` / `set_style` / `replace` / `append` / `clear`（改内容 + 改样式 + 增删），
`set_form_field_value` 改已有 AcroForm 字段值，`PdfImage` / `ImageElementCollectionEditor` 处理图片。
**已源码核实：`set_text` 不重排；而且对源页面是「擦除原 bbox + 叠加新文本」而不是原位改**（见 §3）。这对「可检索文本」可能是个问题，需要拍板。

`lopdf` 的 `replace_text` / `replace_partial_text` 只做「字符串匹配替换 + 按字体编码重新编码」，
**不做重排、不调字号/颜色**——它仍是「低层兜底」。ADR 里「改已有文字是最重一块」的判断仍然成立。

---

## 1. lopdf（低层兜底：内容流 + replace_text）

### 1.1 基本事实（crates.io API）
- 最新 0.48.0，发布 2026-12-04；总下载 **41,060,588**，近 90 天 20,899,223。
- 许可 **MIT**（文档自己注明除 Montserrat 字体外）。
- **edition 2024，MSRV `rust_version: "1.88"`**（0.48.0）；0.42 及更早是 1.85。
  → 对插件仓库的工具链有要求，开工前要验证。
- `keywords: editing, manipulation, merge, pdf`；`description: "A Rust library for PDF document manipulation."`
- 来源：https://crates.io/api/v1/crates/lopdf

### 1.2 能力（docs.rs 0.48.0，有据）
`Document` 上直接可用的相关方法（来源：https://docs.rs/lopdf/latest/lopdf/struct.Document.html）：
- 读写：`load` / `load_mem` / `save` / `save_to` / `save_modern` / `save_with_options`（object streams、xref streams 可省 11–61%）
- 文本：`extract_text` / `extract_text_chunks` / `extract_text_with_limit`（后者防解压炸弹，默认限 256 MiB）
- 文本替换：**`replace_text(page_number, text, other_text, default_str)`**、**`replace_partial_text(page_number, search_text, replacement_text, default_char)`**
- 内容流：`get_and_decode_page_content` / `add_to_page_content` / `get_page_content` / `change_page_content` / `change_content_stream`
- 图片：**`insert_image(page_id, img_object, position, size)`**、`add_xobject`、`get_page_images` → `PdfImage { id, width, height, color_space, filters, bits_per_component, content, origin_dict }`
- 表单相关：只有 `get_page_annotations` / `get_page_annotations_mut`（能读 Widget 注释）、`insert_form_object`。**没找到设置 AcroForm 字段值的 API**（`/V` 值写入要自己改字典）。
- 加密：`is_encrypted` / `authenticate_password` / `decrypt`；文档说明「只支持空密码自动解密，带密码的需 `authenticate_password`」。

### 1.3 `replace_text` 到底做了什么（源码级证据）
来源：https://docs.rs/lopdf/latest/src/lopdf/parser_aux.rs.html（`replace_text` 在 234–273 行）

读源码后的结论（**关键**）：
- `replace_text` 解析页面内容流（`Content::decode`），遍历 `Tj`/`TJ` 操作，用页面字体编码
  （`get_page_fonts` → `get_font_encoding`）把字符串解码出来；**解码后的文本 == `text` 才替换**。
- `replace_partial_text` 同理，`decoded_text.contains(search_text)` 就替换全部出现。
- **它做不到的事**（由源码直接推出）：
  - **不重排**：只改字符串字节，`Tj`/`TJ` 的位置、`Td`/`T*` 移动都不动；字数变了就会跟原位置不匹配（溢出或留空）。
  - **不改样式**：没有触碰 `Tf` 字号、颜色（`rg`/`g`）、字重等操作。
  - `TJ` 数组里的替换是「把整段塞进第一个字符串槽、其余槽清空、kerning 数字留着」
    （源码注释自己写了 "Least bad option"）——**结构会变**。
  - **编码受限**：`encode()` 用字体编码，未映射字符回退 `default_str`（`replace_text` 传 `None` 时是空串，`replace_partial_text` 是 `"?"`）——**嵌进子集外的字形不会凭空出现**。

### 1.4 `insert_image` 的行为（源码 330–357 行）
- 把 `img_object` 加进文档对象，`add_xobject` 挂到页面资源，然后往内容流 push：
  `q` / `cm`（size0,0,0,size1,pos0,pos1）/ `Do`（X 名字）/ `Q`。
- 这就是 ADR 里「图片作为独立 XObject 插入」的现成实现；**替换**则需自己处理（改已有 Do 或覆盖）。

## 2. 其他候选

### 2.1 printpdf
- 0.13.4（2026-12-17），**MIT AND BSD-3-Clause**，edition 2021，MSRV 1.88。
- 总下载 4,829,728。
- 描述：「Rust library for reading and writing PDF files」；features 里有 `images`、`html`、`svg`、`text_layout`。
- 判断：**以「生成 PDF」为核心**（历史版本 0.7 之前描述是 "writing PDF files"），
  「读」是 0.13 才加的能力。**能否改已有页面的文字：未核实**（docs.rs 没细看）。
- 来源：https://crates.io/api/v1/crates/printpdf

### 2.2 `pdf`（pdf-rs org）
- 0.10.0（2026-03-02），MIT，edition 2021。
- 描述只有 "PDF reader"。0.6.3 的描述写着「Crate that previously resided here moved to pdf-canvas」。
- 判断：**reader/parser，不提供编辑文字**。可用作读取/解析，但和 lopdf 功能重叠。
- 来源：https://crates.io/api/v1/crates/pdf

### 2.3 `pdf-writer`
- 0.16.0（2026-12-14），**MIT OR Apache-2.0**，edition 2021，MSRV **1.88.0**；总下载 11,851,390。
- 描述：「A step-by-step PDF writer.」仓库 `github.com/typst/pdf-writer`（typst 的底层 PDF 生成器）。
- docs.rs 自述：只负责**写**——不分配/校验 indirect reference ID，不检查必填字段，"This crate is rather low-level"。
- 有 `Content`（content stream builder）、`ImageXObject`、`Page` 等 writer。
- 判断：**write-only**，不读、不改已有文件 → 不能承担「改已有文字」。
- 来源：https://crates.io/api/v1/crates/pdf-writer ，https://docs.rs/pdf-writer/latest/pdf_writer/

### 2.4 `ttf-parser`
- 0.25.1（2024-11-29），MIT OR Apache-2.0，edition 2018，MSRV 1.63.0。
- 总下载 **167,606,688**。
- 描述：「A high-level, safe, zero-allocation font parser for TrueType, OpenType, and AAT.」
- 用途：**字形度量**（取 `glyph_hor_advance` 这类宽度做重排）——不是 PDF 库。
- 来源：https://crates.io/api/v1/crates/ttf-parser

### 2.5 `pdfium-render`
- 0.9.7（2026-12-06），**MIT OR Apache-2.0**，edition 2021，MSRV 1.70；总下载 4,971,064。
- 描述：「A high-level idiomatic Rust wrapper around Pdfium, the C++ PDF library used by the Google Chromium project.」
- 功能开关：`pdfium_latest`、`image_latest`、`thread_safe`、`bindings`、`pdfium_use_win32` 等——**要带外部的 pdfium（C++）库**。
- 判断：可做渲染/表单/文本，但依赖外部二进制/库；对「无网页 UI、只做 tool」的 ADR 来说要先评估体积与许可。**是否支持改已有文字：未核实**。
- 来源：https://crates.io/api/v1/crates/pdfium-render

### 2.6 `oxidize-pdf`
- 存在：**5.9.0**，crates.io 经 rsproxy.cn 搜索接口查到（此前直连 crates.io 三次超时，不是名字写错）；下载 249,758。
- 描述：「Pure Rust toolkit for PDF generation, parsing, manipulation, text extraction, AI/RAG pipelines, signatures, and PDF/A validation.」
- 许可证 / edition / MSRV：**未核实**（rsproxy 的单 crate 端点 404，需另查）。
- 能力：描述覆盖 generation / parsing / manipulation / text extraction / signatures / PDF/A，**能否改已有文字与表单：未核实**。

### 2.7 `pdf_oxide`（本轮新发现，最贴合 ADR 的候选）
- **0.3.78**，2025-11-05 起，83 个版本；下载 **2,148,424**，近 90 天 1,166,376。
- 许可 **MIT OR Apache-2.0**（docs.rs 原文）；仓库 github.com/yfedoseev/pdf_oxide；主页 oxide.fyi。edition / MSRV 未核实。
- docs.rs 自述能力：Reading & Extraction（Text/Reading Order/Forms & Annotations/Image Extraction）、Writing & Creation、
  **Editing（DOM-like API: `PdfText`/`PdfImage`，Find and replace text, modify images, paths, tables），Page Operations、Encryption、Incremental Saves**。
- **`editor` 模块**：`DocumentEditor`（`set_title`/`remove_page`/`move_page`/`save`/`save_incremental`）；
  `dom` 子模块：`PdfText`、`PdfImage`、`PdfPath`、`PdfTable`、`PdfPage`、`PdfStructure`、`PdfElement`；
  `form_fields` 子模块：`FormFieldType`、`FormFieldValue`、`FormFieldWrapper`。
- **`PdfText` 的方法**（docs.rs 一手）：`set_text`、`set_style(TextStyle)`、`set_value`、`append`、`replace(old, new)`、`clear`、
  `text`、`font_name`、`font_size`、`is_bold`、`is_italic`、`color`、`bbox`、`origin`、`rotation_degrees`、`matrix`、`set_matrix`、`set_origin`、`set_rotation`。
- **`form_fields` 用法**（docs.rs 例子）：`editor.set_form_field_value("name", FormFieldValue::Text("John".into()))`——**改已有字段的值**；还有 `editor.add_form_field(0, TextFieldWidget::new(...))`。
- 来源：https://docs.rs/pdf_oxide/latest/pdf_oxide/ ；.../editor/index.html ；.../editor/form_fields/index.html ；.../editor/dom/struct.PdfText.html
## 3. pdf_oxide 源码级复核（v0.3.78，`editor/dom.rs`）

来源：https://docs.rs/pdf_oxide/latest/src/pdf_oxide/editor/dom.rs.html

**本轮补上「重排」这个最关键的未核实项：`set_text` 不重排。**
- `PdfText::set_text`（行 127-129）只做 `self.content.text = new_text.into();`
- `append`（159-161）只 `push_str`；`replace`（174-178）只做字符串替换；`clear`（189-191）只 `clear()`；
  **全部只改 `TextContent.text` 字段，没有触碰 bbox / origin / matrix，也没有按行宽重算断行的任何代码。**
- 结论：**没有内置重排**。要重排得自己算（`ttf-parser` 取字形宽度 + 行宽），或者接受溢出。

**更关键的发现：对「从已有文件加载的页面」，改文本是「擦掉 + 叠加」，不是原位改写。**
- `PdfPage.original_child_count`（行 946-949）注释：`Some(n)` 表示页面是从已有文件加载的，
  `save_page` 走 overlay 路径——**只追加新元素，不重新序列化原内容流**。
- `record_original_text_edit`（行 1043-1064）注释直说：对 pre-existing 内容调 `set_text` /
  `remove_element`，因为 `save_page` 无法重新序列化原内容流，所以把原 bbox 记进
  `pending_erasures`，**save 时 destructively redacted（销毁性擦除原内容）**，再把新文本作为
  overlay 追加。行 1055-1064：非空的新文本会被 push 成新的 `ContentElement::Text`。
- `remove_element`（行 1747-1775）同样：源页面里被删的元素进 `pending_erasures`，并缩小
  `original_child_count`。
- 结论：**pdf_oxide 的「改已有文字」= 擦除原 bbox + 叠加新文本层**，不是把原内容流的 `Tj` 原地换字符串。
  视觉结果可能对，但**可检索文本/无障碍结构/原内容流都会被破坏**。这与 lopdf 的 `replace_text`
  （原地改 Tj/TJ 字符串，不动结构）是两条完全不同的路。
- `PdfText`（行 127-258）另有 `set_style(TextStyle)`、`set_matrix`、`set_origin`、`set_rotation`、
  `set_text` ——样式几何可改，但同样只改 DOM 元素，不保证回到原内容流。

**`TextStyle` 的内容**（本文件测试里可见）：`TextStyle::bold()`、`TextStyle::bold_italic()`、
`style.color = Color::new(r,g,b)`；`TextContent { text, bbox, font: FontSpec{name,size}, style,
reading_order, origin, rotation_degrees, matrix }`（行 2174-2189）。所以 **style 有 color/bold/italic**，
font_size 在 `FontSpec.size`。字号改见 `FontSpec.size` 字段（文档未列 setter，是否可改需确认）。

**一个隐患**：`ElementId` 是 `Uuid::new_v4()`（行 49-56），`rebuild_element_map()` 会给每个元素
**重新生成新 id**（行 1068-1086）——所以 `ElementId` 不是稳定 id，不能跨操作/跨保存持久化引用。

## 4. 实证 probe（cargo run，2026-12）

跑法：`probe/` 是一个最小 cargo 工程（依赖 `pdf_oxide = "0.3.78"` + `lopdf = "0.48"`）。
用 lopdf 造一个 1 页 PDF（`BT /F1 12 Tf 72 720 Td (Hello) Tj ET`），
用 pdf_oxide `get_page(0)` → `find_text_containing("Hello")` → `set_text(id, "Hello World This Is A Much Longer Line Of Text")` → `save_page` → `save`，
再用 lopdf 读回输出 PDF 的 content stream。

**结果（输出 PDF 的 content stream 原文节选）：**

```
q
BT
/F1 12.000000 Tf
72.000000 720.000000 Td
ET
Q
q
0 0 0 rg
72 720 27.336 12 re
f
Q

/Document <</MCID 0>> BDC
BT
0 0 0 rg
/Helvetica 12 Tf
1 0 0 1 72 720 Tm
(Hello World This Is A Much Longer Line Of Text) Tj
EMC
```

**读出来的三件事（实证，不是推测）：**

1. **不重排**：新文本仍是一条 `(…) Tj`，**一整行**，没有按行宽断行；bbox 仍是原来的 27.336×12。
2. **原文本被擦除**：原来的 `(Hello) Tj` 没了（`BT … Td … ET` 成了空壳），
   原位置被 `72 720 27.336 12 re f`（画黑矩形）盖住 —— 这就是 `pending_erasures` 的 destructively redact。
3. **新文本是叠加的一层**：`/Document <</MCID 0>> BDC … EMC` 是新的 text object，和原内容流是两套。

`lopdf::extract_text` 输出：`"\nHello World This Is A Much Longer Line Of Text"` —— 开头那个 `\n` 就是被擦除的残留。

**对选型的直接含义**：
- 「改已有文字」在 pdf_oxide 里 = **擦除原 bbox + 叠加新文本**。视觉可能对，但
  原内容流被改（空壳 BT/ET + 黑矩形）、原文字不可检索。
- **要重排必须自己算**（`ttf-parser` + 行宽）或接受溢出——两个 crate 都不给。
- probe 还验证了：`pdf_oxide` 的 `PdfText` 确实能拿到 `text`/`font_name`/`font_size`/`bbox`；
  `page.set_text(id, ...)` 存在（`PdfPage::set_text(ElementId, impl Into<String>)`）；
  `editor.save(path)`/`save_page(page)` 需要 `use pdf_oxide::editor::EditableDocument;`（trait 方法）。

## 5. 缺口 / 未核实（诚实清单）

- **重排**：已核实——`pdf_oxide` 的 `set_text`/`append`/`replace`/`clear` **不重排**（见 §3）；lopdf 的 `replace_text` 也不重排。重排要自己做（`ttf-parser` 取字形宽度 + 行宽）。
- **`pdf_oxide` 的「改已有文字」是擦除 + 叠加**（见 §3）：`set_text` 对源页面 = destructively redact 原 bbox + 追加 overlay 新文本。**可检索文本/无障碍/原内容流会被破坏**——这与 ADR 里的「视觉等价即可」是否可接受，需要拍板。
- **`pdf_oxide` 的 `set_style` 字段**：已核实有 `color` / `bold` / `italic`（`TextStyle`）；**字号**在 `FontSpec.size`——能否改未核实（无 setter 文档）。
- **`pdf_oxide` 的 edition / MSRV**：未核实（许可 MIT OR Apache-2.0 已核实）。
- **`pdf_oxide` 的成熟度**：0.3.78（0.x），2025-11 起，83 个版本——**版本号低、历史短**，风险点。
- **`pdf_oxide` 的 `ElementId`**：UUID，`rebuild_element_map` 会重发 id（见 §3）——**不稳定**，不能跨操作持久化引用。
- **`oxidize-pdf`**：已确认存在（5.9.0）；**许可证 / edition / 能否改文字未核实**。
- **`pdfium-render` / `printpdf` 是否能改已有文字**：未核实。
- **字体子集缺字形**：lopdf 源码级确认 `encode` 在字符未映射时回退（`default_str`/`"?"`）；`pdf_oxide` 是否同样回退**未核实**——上层要报错而非静默回退。
- **lopdf 的 `replace_text` 对 `TJ` 数组会改动结构**（清空多余串槽）——ADR 的「允许改内容流结构、只要视觉等价」目前对此是接受的。

## 6. 对 `pdf-edit` 第一版的含义

1. **`pdf_oxide` 覆盖「改文字/改样式/表单/图片」的 API 面**（`editor` + `dom` + `form_fields`），
   但它的「改已有文字」是**擦除原 bbox + 叠加新文本**（§3），不是原位改内容流。
2. **`lopdf` 是原位改内容流的另一条路**：`replace_text`/`replace_partial_text` 改 Tj/TJ 字符串、
   不动结构，但**不改样式、不重排**；A 档文字只改内容时它更「稳」。
3. **重排要自己做**（`ttf-parser` 取字形宽度 + 行宽），两个 crate 都不提供。
4. **风险**：`pdf_oxide` 0.3.x/2025 才出现；`ElementId` 不稳定（UUID 重发）。
5. **两条路线的取舍要拍板**（见 §6 待补的第 1 条）：
   - 路线 A：`pdf_oxide` 做编辑（擦除+叠加，可能丢可检索文本/结构）；
   - 路线 B：`lopdf` 原地改 Tj/TJ（保结构、可检索，但样式/重排自己补）；
   - 路线 C：混合——`pdf_oxide` 做 inspect/表单/图片，文字用 lopdf 原地改。
   已核实**不进入技术栈**：`pdf-writer`（只写不能读）、`pdf`（纯 reader）。
   未核实：`printpdf` / `pdfium-render` / `oxidize-pdf` 能否改文字。

## 7. 待补（下一步）

- **拍板路线**：`pdf_oxide`（擦除+叠加） vs `lopdf` 原地改 vs 混合——这是「视觉等价即可」是否接受破坏可检索文本的问题。
- 核实 `pdf_oxide` 的 `TextStyle` / `FontSpec.size` 能否改字号。
- 核实 `pdf_oxide` 的 edition / MSRV、`form_fields` 的 checkbox/dropdown 写入。
- 核实 `pdf_oxide` 的**字体子集缺字形**行为（是回退还是报错）。
- 核实 `pdf_oxide` 的「擦除」用什么机制（redaction 引擎）以及是否可检索。
- 核实 `printpdf` 0.13 是否能改已有文字（若行，可作为第二备选）。
- 核实 `oxidize-pdf` 的许可证 / edition / 能否改文字。
- 核实 `pdfium-render` 是否能改已有文字（若行，是第二个候选；但要带外部 pdfium 库）。
- 已核实 `pdf-writer`：只写不能读，不进入技术栈。
