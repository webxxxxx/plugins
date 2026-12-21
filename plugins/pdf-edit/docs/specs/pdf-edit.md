# Spec: pdf-edit —— 编辑 PDF 的 svcd 插件（第一版）

> 本地 tracker：`.scratch/pdf-edit/issues/`（GitHub `gh` 未登录，暂不发布）。
> 来源：`/grill-with-docs` 三轮问答 + `docs/adr/0001-pdf-edit.md` + `docs/research/pdf-editing-crates.md`。
> 状态：**已拍板（路线 C 混合）**；标签：`ready-for-agent`（待发布后加）。

## Problem Statement

在 svcd 插件仓库里，没有能**编辑** PDF 的插件。最接近的是 `anydoc`（只读：把
docx/pdf 等转成 Markdown）和 `photocraft`（图片编辑）。我需要一个 spk 插件，
让 agent（MCP tool）能对一份 PDF 做四类编辑：**改表单、改文字、替换/添加图片、在指定位置加图片**，
并且能安全写回——不能因为一次失败的编辑把原文件搞坏。

## Solution

新增 `pdf-edit` 插件（Rust、只做 tool、protocol 1、headerless）。它提供两个能力
（后来 pdf-edit-web-ui 又加了第三个 `render`，见 `.scratch/pdf-edit-web-ui/spec.md`）：

- `inspect`：逐页给出「可编辑性」与可编辑对象清单（文字行按行切，带 id/text/font/font_size/bbox；
  页尺寸 width / height（pt）与 bbox 同口径）。
- `edit`：无状态单次调用，把一次文件的所有改动原子提交（表单字段值、文字内容/样式/增删重排、
  图片替换/新增），失败整批不写盘。

> 形态那条（「只做 tool、headerless」）已由 pdf-edit ADR 0002
> （`plugins/pdf-edit/docs/adr/0002-web-ui.md`）决定改为带插件页（`ui: web`），`modes` 与
> `protocol` 不变。`render` 能力由 pdf-edit-web-ui 的票 02 落地、插件页骨架（`ui` 声明 +
> `package/payload/web/`：上传、页导航、按需渲染当前页、逐页状态）由票 07 落地、叠框点选与
> 旋转页降级由票 08 落地（见 `.scratch/pdf-edit-web-ui/spec.md`）；草稿 / 保存与另存仍按那张
> spec 的票往下走，网页编辑器本身不并入本第一版规格。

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

- **形态**：`modes: ["tool"]`、`protocol: 1`、`exec.ready: "notify"`、带插件页；Rust；平台第一版 `x86_64-pc-windows-msvc`；id `pdf-edit`；category `tools`；license `Apache-2.0`。
  （`headerless` 已由 pdf-edit ADR 0002 改成带插件页 `ui: web`，页面在
  `package/payload/web/`，由 pdf-edit-web-ui 票 07 落地；
  见 `plugins/pdf-edit/docs/adr/0002-web-ui.md`。）
- **crate 清单**：`pdf_oxide` 0.3.78 + `lopdf` 0.48 + `ttf-parser` 0.25 三件套，外加第四个
  `image` 0.25（`default-features = false`，只开 `png` + `jpeg` 两个解码特性）——票 08 的图片嵌入
  靠它把源图解码成 RGB8，再自己写成 FlateDecode 的 Image XObject。
- **关键实证（决定路线）**：
  - `pdf_oxide` 的 `set_text` 对源页面 = **擦除原 bbox（destructively redact）+ 叠加新文本层**，**不重排**；`ElementId` 是 UUID 且会重发（不稳定）。
  - `lopdf` 的 `replace_text` = **原地改 `Tj`/`TJ` 字符串**，不改样式、不重排、对 `TJ` 会改结构。
- **路线已拍板：C 混合**——`pdf_oxide` 做 inspect/表单/图片，文字用 `lopdf` 原地改，重排用 `ttf-parser` 自己算。（用户确认）
- **坐标**：对外一律左上原点（页顶为 0、y 向下增大）、单位 pt；按 `/CropBox`（没有就 `/MediaBox`）
  的原点与页高换算（`lines[]` / `fields[]` / `images[]` 与 `edit` 的 `bbox` 入参同一个式子）。
  `/Rotate` 未归一化（见下面的已知缺口）。
- **id**：`p<页>-t<序号>` / `p<页>-f<序号>` / `p<页>-i<序号>` 是**位置型 id**：序号按每次 `inspect`
  的出现顺序重新编号，只对一次快照有效。规格里「编辑后返回新快照 id」这条**未落票**（见已知缺口）。
- **子集缺字**：报错并列出缺字，不做字形补齐。
- **字体度量**：嵌入字体自带 + 标准 14 字体内置；都没有 → 降级「只改内容不重排」并提示。
  `/Widths` 查表按该字体 `<Encoding>` 编出来的**字符码**（`code − /FirstChar`），不是按 Unicode
  码位直接减 —— 子集 / `/Differences` 字体（`/FirstChar 1`）的码不是码位。
- **已落地的对外接口（第一次实现超出原 spec 的部分）**：
  - `edit` 入参顶层：`path` / `out` / `overwrite` / `edits` / `fields` / `images`
    （`fields` 与 `images` 是顶层参数，不在 `edits` 里）；
  - `edit.edits[]` 新增 `insert`（`{ at?, text }`）/ `delete`（`{ from, len }`）/ `line_width` /
    `reflow`（默认 true）；
  - `edit` 输出新增 `warnings`（降级提示）/ `fields` / `images`（成功条数），与 `out` / `bytes` /
    `edits` 一起在 `output: "file"`（缺省）下恒返回；`output: "blob"`（pdf-edit-web-ui 票 03）
    只返回 `$blob`，那六个字段带不出来；
  - `inspect` 的每页新增 `fields[]` / `images[]` / `ocr_suggested`；
  - `inspect` 的每页新增 `width` / `height`（pt，pdf-edit-web-ui 票 04）：取自与 `bbox` 同一个页 box
    （`/CropBox` → `/MediaBox` → 沿 `/Parent` 继承），页面靠它把 `bbox` 换算成渲染图上的百分比位置；
    页上与 `/Parent` 链上都没有页 box 时为 `null`（不拿 0 或猜的尺寸糊弄）；`/Rotate` 未归一化，口径不变；
  - `inspect` 的每页新增 `rotate`（pdf-edit-web-ui 票 08）：`/Rotate` 的角度（0 / 90 / 180 / 270），
    沿 `/Parent` 继承，负数与超 360 的归一化，不是 90 的倍数的非法值当 0；网页据此对旋转页
    标警告并关掉叠框点选（`bbox` 本身不归一化）；
  - `inspect` 的 `fields[]` 每个字段新增 `options`（pdf-edit-web-ui 票 05）：下拉（`choice`）字段是
    `[{value, label}]` —— `value` 是 `/Opt` 的导出值（`edit` 的 `fields[].value` 填它、写进 `/V`），
    `label` 是显示值（`edit` 也认，写回时仍用导出值）。`/Opt` 的字符串元素两者相同；两元素数组按
    ISO 32000-1 12.7.4.4 Table 231 读作 `[导出值, 显示值]`（第 1 项 = `value`、第 2 项 = `label`；
    票 05 评审时发现原先 `options_of` 读反了顺序，已连同 `edit` 的 `/V` 与语料一并改正）；
    `/Opt` 数组里解不出文本的那一项跳过；非 `choice` 字段恒为空数组；`/Opt` 缺失或不是数组时
    也是空数组。页面靠它出下拉，避免值不在 `/Opt` 里被整批打回；
  - `inspect` 的返回顶层新增 `write_root`（pdf-edit-web-ui 票 11）：插件配置的写出根目录，未配置是
    `null`（不拿空串冒充）。网页端靠它判断「另存」有没有边界 —— 未配置时照写，但页面顶部显式提示
    「另存可写到任意路径」；
  - `inspect.path` / `edit.path` / `edit.images[].path` 除磁盘路径外还接受宿主解析过的 blob 对象
    `{"$blob": "sha256:…", "path": …}`（网页端上传后传 `$blob`）：直接用那份临时副本，
    **不套 `read_root`**，但仍受 `max_bytes` 约束；对象不带 `$blob` 或没有 `path` 都报错。
    磁盘路径的老行为不变（`read_root` 越界照旧拒绝）；
  - **失败是一次结果**（2026-12-22）：一次 hook 调用里，插件自己的失败（逐项报错 / 参数校验 /
    目标已存在 / 打不开文件 / 加密拒绝）不再靠非零退出，而是**退出 0 + stdout 给 `{"ok":false,…}`** ——
    逐项失败带 `errors[]`，整批级失败带 `message`；`inspect` / `render` 的失败也是
    `{"ok":false,"message":"…"}`。宿主只在「这次调用没跑成」时非零退出，那时的失败文本只有退出码
    （原因只进 `<id>-hooks.log`），所以失败原因必须走结果通道；网页端与 MCP 客户端都从结果里认
    `ok: false`（网页端 `failureOf` / `parseCommitErrors`，`inspect` / `render` 的失败也照样认）；
  - `edit` 的 `errors[]` 从字符串数组改成结构化对象（pdf-edit-web-ui 票 06）：每条是
    `{message, kind, index, id?}` —— `message` 保留原有中文原因说明（缺字 / 越界 / 互斥等，
    措辞不变，仍带 `edits[i]：` / `fields[i]：` / `images[i]：` 前缀）；`kind` 是入参数组名
    （`edits` / `fields` / `images`）、`index` 是该条在这个数组里的下标（0 起）、`id` 只在入参
    点名了目标 id 时给（按 `find` / `name` 定位、只给 `bbox` 新增的那种没有 id，就没有这个键）。
    `warnings[]` 仍是字符串数组，「整批不写盘」的语义不变；网页端靠 `kind` + `index` 把失败
    标红到对应草稿项上（票 12）；
  - 触发重排时这一行的 `TJ` 会被改写成多行 `Tj`（`TL` 行高 + `T*` 换行），原字距数字不保留。
- **加密 / 权限受限的拒绝原因**：`inspect` 与 `edit`（以及后来的 `render`）都先过同一道拒绝闸门，一个字节都不写盘，
  消息以稳定短语开头：`[need_password]`（没有可用的空用户密码）/ `[permissions_deny_modify]`
  （`/P` 的 modify contents 位为 0）/ `[encrypted_no_writeback]`（空密码可开、权限也允许修改，
  但文件仍是加密的，本插件不做解密后写回）。判据落在 `lopdf` 侧（`was_encrypted()` /
  `is_encrypted()` / `encryption_state.permissions()`），不放在 `pdf_oxide` 上。
  另两条也用稳定短语开头：`[too_large]`（文件超 `max_bytes`，`inspect` / `edit` / `render` 共用
  那道闸门，所以三条能力都会这么报）与 `[render_too_many_pixels]`（`render` 单页超 16 MP，
  要求降 dpi；网页端靠这个短语给「用 72 dpi 重试」的入口）。页面按短语认，不按中文句子认。
- **已知缺口**（如实记录，尚未落票）：
  - `/Rotate` 未归一化：`lines[]` / `fields[]` / `images[]` 的 bbox 与 `edit` 的 `bbox` 入参
    都只按 CropBox/MediaBox 的原点与页高换算，旋转页的坐标对不上视觉位置；网页编辑器对这类页
    **标警告并关闭叠框点选**、只留清单编辑（识别靠 `inspect` 的 `pages[].rotate`，pdf-edit-web-ui
    票 08 落地；pdf-edit ADR 0002），归一化仍未落票；
  - 页 box 的 x 原点未归一化（票 04 发现，待立票）：`lines[].bbox` / `fields[].bbox` 的 x 是 PDF 里的
    绝对坐标（没减页 box 左边界 `page[0]`），而 `images[].bbox` 减了；页 box 的 `x0 ≠ 0`（非零原点的
    `/CropBox`）时，`pages[].width` / `height` 与 `lines[]` / `fields[]` 的 bbox 不在同一个原点，
    叠框会整体右移 `x0`。票 04 只出页尺寸、不改既有 bbox 口径；修正连同语料测试单独立票；
  - `edit` 不返回新快照 id：`p<页>-t<序号>` 是位置型 id，每次 `inspect` 重新编号，
    规格里「编辑后返回新快照 id」这条未落票（网页编辑器提交成功后重新 `inspect` 取新快照，
    见 pdf-edit ADR 0002）；
  - 触发重排时该行的 `TJ` 被改写成多行 `Tj`，原字距数字不保留；
  - 重排与样式不能在同一个 `edit` 条目里同时给（重排成多行后样式定位不到，整批不写盘并
    返回 `errors[]`，要分成两次调用）；本轮**不改**这条限制，网页编辑器在页面上**预检**并要求
    用户拆成两次提交（pdf-edit ADR 0002），解除限制待立票；
  - 网页编辑器只做图片**替换**（上传新图、保持原位置与原显示尺寸），**新增图片（拖框定位）
    留到下一版**（pdf-edit ADR 0002）；
  - 「保存（`output: "blob"`）」拿不到计数与 `warnings`（blob 结果被宿主换成 `resource_link`，
    插件带不出那六个字段），只有「另存（`output: "file"`）」能拿到：页面因此把
    `edits` / `fields` / `images` 计数与 `warnings` 只在另存路径显示，保存的结果里直说这件事
    （pdf-edit ADR 0002；要两边都有得先扩 SDK 让 blob 结果带载荷）；
  - 另存之后源换成 `write_root` 下那份文件（磁盘路径），下一次 `inspect` / `render` 能不能读到它
    取决于 `read_root` 是否覆盖 `write_root`；读不回来时页面明说这件事，源仍停在那条路径
    （pdf-edit ADR 0002）；
  - 内联图（`BI` / `ID` / `EI`）不纳入 `images[]`；
  - `lines[]` 的行起点 x 只取最近一次 `Td` / `Tm` / `TD` 的绝对值，不做多次 `Td` 累加。

## Testing Decisions

- 测试只测外部行为：给一个 PDF，调能力，看 JSON 结果与输出文件；不测内部实现细节。
- 合成语料覆盖：文字层 / 表单 / 图片 / 子集字体 / 扫描件 / 加密。
- 验收：结构校验 + 文本抽取比对（改前/改后只差该改的那段）；不做渲染比对。
- 已有测试：`CAPABILITIES` 与 manifest 的 drift 测试（`cargo test` 通过）。

## Out of Scope

- 坐标定位（在页面上拖框定位置与尺寸）、新增表单字段、跨段流式排版、字体补齐、解密后写回。
- **网页 UI 与页面渲染预览** —— 由后续规格 `pdf-edit-web-ui`（`.scratch/pdf-edit-web-ui/spec.md`，
  决策见 `plugins/pdf-edit/docs/adr/0002-web-ui.md`）承载，不并入本第一版规格；那份规格自己把三项
  留到下一版、**尚未立票**：新增图片（拖框定位）、`/Rotate` 归一化、解除「重排与样式不能同条
  `edit`」的限制。

## Further Notes

- 已实现 `inspect`（`docs/specs/pdf-edit.md` §6 记录）；它是在 map 之前写的，待收编为第一张 ticket 的成果。
- 发布到 GitHub issue 待 `gh` 登录；本文件是本地 spec。
