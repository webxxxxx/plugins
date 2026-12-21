# ADR: pdf-edit —— 编辑 PDF 的 spk 插件

> 状态：**已定稿（第一版范围）**；**形态那条已被 [ADR 0002](0002-web-ui.md) 推翻**（现在带插件页，
> 不是 headerless；也不再「不做网页 UI / 页面渲染预览」）。其余决策仍然有效。
> 日期：2026-12
> 来源：`/grill-with-docs` 三轮问答的全部决策
> 位置：`plugins/pdf-edit`（仓库 `D:\learn\harmess_workspace\plugins`）

## 背景

需要一个支持「编辑 PDF」的 svcd .spk 插件。当前插件仓库里没有 PDF 编辑类插件；最接近的是
`anydoc`（只读：把 docx/pdf 等转成 Markdown），以及 `photocraft`（Rust 二进制 + 能力 hook +
web UI 的形态参考）。

这个插件要解决四类编辑：**改表单、改文字、替换/添加图片、在指定位置加图片**。

## 决策（第一版范围）

### 形态

- **只做 tool**：`modes: ["tool"]`，`protocol: 1`，`exec.ready: "notify"`，headerless（无网页 UI）。
  理由：调用方是 agent（MCP tool），不需要页面；因此**不做页面渲染预览**（没有网页就不需要把
  PDF 页渲染成图——那是做点选式编辑才要的）。
  ⚠️ 这条已被 [ADR 0002](0002-web-ui.md) 推翻：插件现在带插件页，并有 `render` 能力出单页 PNG。
- Rust 实现；平台第一版只做 `x86_64-pc-windows-msvc`。
- id `pdf-edit`，`category: "tools"`，`license: "Apache-2.0"`，`minSvcd` 对照 anydoc。
- 走 `plugin-tools template` 脚手架（`--lang rust --ui headerless`）。

### 能力（第一版）

1. **`inspect`** —— 返回页面结构：逐页的可编辑性 + 可编辑对象清单。
   - 文字按**行**切（一行一条记录：`page`、`bbox`、`text`、`id`）。
   - 图像 XObject、AcroForm 字段各带 `id` 与 `bbox`。
   - 逐页给出可编辑性判断与原因（扫描件/无文字层 → 标为不可编辑）。
   - id 只对一次 inspect 快照有效；编辑后返回新快照 id，不承诺跨编辑稳定。

2. **`edit`** —— 无状态单次调用，把一次文件的所有改动原子提交。
   - **表单**：改已有 AcroForm 字段的值（文本 / 勾选 / 下拉），**保留可交互性、不拍平**；
     第一版不新增字段。
   - **文本**：
     - 改内容（同字体换字符）；
     - 改样式（字号、颜色、字重）；
     - **增删文字 + 段落内重排**（重排在行内做，不流向其它段落；按行宽重算断行，
       超宽报错/警告）。
     - 不做整页/块级流式排版；不改字体本身。
     - **子集缺字**：明确报错并列出缺字（不做字形补齐）。
     - 字体度量来源：嵌入字体自带的度量 + 标准 14 字体的内置度量；两者都没有的
       （未嵌入的自定义字体）→ 该段降级为「只改内容不重排」并提示。
   - **图片**：替换或新增为独立 XObject；不做原位资源槽复用。
   - **定位**：主路径按 `inspect` 的片段 `id`；辅以按文本查找；坐标定位第一版不做。
   - 无状态、无会话：一次调用提交全部改动。
   - 任何一处失败 → **整批不写盘**，返回 `errors[]`（带每项失败原因）。
   - 改完后结构校验 + 文本抽取比对（改前/改后只差该改的那段）作为验收标准；不做渲染比对。

3. **写回与边界**
   - 默认**另存**到 `write_root`（显式 `out` 路径）；`overwrite: true` 才覆盖原文件；
     先写临时文件再原子替换。
   - 配置：`read_root`、`max_bytes`（默认 64 MiB），并补 `write_root`（anydoc 的配置只有
     `read_root` + `max_bytes`，写边界是本插件新增的）。
   - 同一路径做文件锁；目标路径已存在默认报错（`overwrite: true` 才覆盖）。

### 技术选型（2026-12 调研 + 实证后的决策）

> 依据：`docs/research/pdf-editing-crates.md`（§1–§4 有源码级与 `cargo run` 实证）。
> **待用户最终确认**：本节的路线取舍需要拍板（见末段）。

- **`pdf_oxide`（0.3.78）+ `lopdf`（0.48）+ `ttf-parser`（0.25）** 三件套：
  - `pdf_oxide` 的 `editor` + `dom` + `form_fields` 提供：`PdfText`（`set_text`/`set_style`/
    `replace`/`append`/`clear` + `text`/`font_name`/`font_size`/`bbox`/`origin`/`rotation`/`matrix`）、
    `set_form_field_value`、`PdfImage`/`ImageElementCollectionEditor`、`PageEditor` 链式 API。
  - `lopdf` 做**低层兜底**：`replace_text`/`replace_partial_text` 可**原地**改 `Tj`/`TJ` 字符串
    （不动内容流结构）、`insert_image`、`extract_text`（用于验收比对）。
  - `ttf-parser` 做**字形度量**（重排用）。
- **关键实证（决定路线的依据）**：`pdf_oxide` 的 `set_text` 对已存在的页面 = **擦除原 bbox
  （destructively redact）+ 叠加新文本层**，**不原位改内容流**，且**不重排**；`lopdf` 的
  `replace_text` 是**原地改字符串**，但不改样式、不重排、对 `TJ` 会改结构。
  → 详见 `docs/research/pdf-editing-crates.md` §3（源码）与 §4（cargo run 输出）。
- **路线取舍（待拍板）**：
  - **A**：全用 `pdf_oxide`（接受「擦除+叠加」，可能丢可检索文本/结构）。
  - **B**：文字用 `lopdf` 原地改（保结构、可检索），样式/重排自己补；
    表单/图片若用 `pdf_oxide` 则为 **C 混合**。
  - **C（推荐）**：`pdf_oxide` 做 inspect/表单/图片，**文字用 `lopdf` 原地改**，
    重排用 `ttf-parser` 自己算。→ 推荐 C。
- 已知风险：`pdf_oxide` 0.3.x / 2025 才出现（成熟度）；`ElementId` 是 UUID 且
  `rebuild_element_map` 会重发（**不稳定**，不能持久化引用）；`pdf_oxide` edition/MSRV 未核实。

### 约束

- **加密/权限**：拒绝编辑并明确报错，区分「需要密码」与「权限禁止修改」两种原因；
  不做解密后写回。
- **不可编辑页**（扫描件/无文字层）：逐页返回可编辑性与原因；预留接 ocr 插件的口子
  （插件不互调，只能走 flow 编排，参照 anydoc），不内嵌 OCR。
- **对外坐标**：一律用**左上原点、按 `/Rotate` 与 CropBox 归一化**的页面坐标，单位 pt；
  内部换算自行处理。
- **性能/体积**：复用 anydoc 的 `max_bytes` 模式（默认 64 MiB、可配）。

### 技术实现（选型已调研，见上）

- `docs/research/pdf-editing-crates.md` 里有完整选型事实：`lopdf`/`printpdf`/`pdf`/`pdf-writer`/
  `pdfium-render`/`ttf-parser`/`oxidize-pdf`/`pdf_oxide` 的版本、许可、能力、源码级证据、实证 probe。
- 实测环境：本机 Rust 工具链在 `D:\soft\rust`（cargo 1.99.1 / rustc 1.99.1）。

## 验收语料

- 先由实现方生成一批合成 PDF 覆盖用例：文字层 / 表单 / 图片 / 子集字体 / 扫描件 / 加密。
- 之后由用户补真实业务 PDF 作为回归语料。

## 后果

- 第一版不含：网页 UI、页面渲染预览、坐标定位、新增表单字段、跨段流式排版、字体补齐、
  解密后写回。
  （「网页 UI / 页面渲染预览」已由 [ADR 0002](0002-web-ui.md) 起改：那些改由后续规格
  `pdf-edit-web-ui` 承载；「新增表单字段 / 跨段流式排版 / 字体补齐 / 解密后写回」仍不属范围。）
- 「改已有文字」是第一版中风险最高的一块（内容流改写 + 重排 + 字体度量），
  需要先调研再拆 tracer-bullet。
