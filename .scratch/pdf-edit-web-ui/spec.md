---
title: "Spec: pdf-edit 网页编辑器 —— 上传 PDF、叠框在线编辑、保存与另存"
status: closed
labels: ["ready-for-agent", "enhancement"]
---

# Spec: pdf-edit 网页编辑器 —— 上传 PDF、叠框在线编辑、保存与另存

## Problem Statement

改一份 PDF 现在只有一条路：让 agent 调 `pdf-edit` 的 `inspect` / `edit` 能力，或者手工改。我要的是在浏览器里把一份 PDF 传上去，**看得见页面**，点一下要改的文字行、表单字段或图片，改完点「保存」就把改好的文件拿回来，还能「另存」到指定路径继续用。

第一版 `pdf-edit` 明确**不做网页 UI、不做渲染预览**（`docs/adr/0001-pdf-edit.md` 的形态决策：只做 tool、headerless）。这条前提现在要推翻，所以 ADR 也要补一条。

## Solution

给 `pdf-edit` 加一个**插件页**（宿主反代到 `/plugin-ui/pdf-edit/<token>/`，插件自己不起 HTTP）：

- **上传** PDF（拖入或选择文件）——上传来的文件在服务端是临时 blob，没有"原文件"可覆盖；
- 页面**按需渲染**当前页，把 `inspect` 返回的文字行 / 表单字段 / 图片按 `bbox` 叠成框，**点框选中**，在侧栏改；
- 改动先在页面**攒成草稿**，点「保存」时一次 `edit` 提交并把改好的 PDF **下载回本机**；点「另存」把它写到 `write_root` 下的相对路径；
- 提交成功后**源切到刚产出的文件**，页面重新 `inspect` + 重新渲染，接着改；
- 任一处失败**整批不写盘**，页面把 `errors[]` 按项标红到对应草稿上。

页面能用起来，后台要补齐四件事：新增 `render` 能力（单页 PNG blob）、`inspect` 加页尺寸、旋转角与下拉选项、`edit` 加 `output: "blob"` 并让路径参数接 `{"$blob": id}`、`errors[]` 结构化。

## User Stories

1. 作为用户，我想把本地 PDF 拖进页面或点选文件上传，这样我不用去记文件路径。
2. 作为用户，我想在文件超过插件的 `max_bytes` 上限时被告知原因，这样我知道为什么传不上去。
3. 作为用户，我想看到当前页被渲染成图，这样我知道自己改的是哪一页哪一行。
4. 作为用户，我想只看当前页的渲染、翻页时才拉取，这样打开几十页的文档不用先等一整轮。
5. 作为用户，我想已渲染过的页被缓存，这样来回翻页不重复等渲染。
6. 作为用户，我想在页面上看到文字行 / 表单字段 / 图片的框，这样我不用对着坐标数字猜目标。
7. 作为用户，我想点某个框就选中那个对象并在侧栏看到它的属性，这样选中不靠手输 id。
8. 作为用户，我想点空白处取消选中，这样我能快速换目标。
9. 作为用户，我想在旋转页（`/Rotate` ≠ 0）上看到警告并且没有叠框，这样我不会点到错位置。
10. 作为用户，我想看到每一页是否可编辑以及不可编辑的原因，这样我知道这页为什么改不了。
11. 作为用户，我想扫描页被告知「建议先做 OCR」（`ocr_suggested`），这样我知道要另找 OCR 手段而不是白试。
12. 作为用户，我想在加密 / 权限受限的 PDF 上看到明确的拒绝原因，这样我知道是密码问题还是权限问题。
13. 作为用户，我想把选中的文字行整行改掉（一个文本框，预填当前文本），这样改错别字最直接。
14. 作为用户，我想给选中的文字行改字号，这样我能让它和版面一致。
15. 作为用户，我想给选中的文字行改颜色（颜色选择器出 `#rrggbb`），这样我能标红重点。
16. 作为用户，我想给选中的文字行加粗，并在源字体不是标准 14 时看到开关被禁用与原因，这样我不会提交一条注定失败的改动。
17. 作为用户，我想看到每个选中的表单字段按类型给出对应控件（文本框 / 勾选 / 下拉），这样我不用手填值的形式。
18. 作为用户，我想下拉字段的选项直接列出来选，这样我不会因为值不在 `/Opt` 里被整批打回。
19. 作为用户，我想用上传的新图替换文档里已有的某张图，并默认保持它的原位置与尺寸，这样换 logo 不用重新排版。
20. 作为用户，我想看到自己攒下的草稿清单（哪一页、哪个对象、改成什么），这样提交前我能核对。
21. 作为用户，我想单独删掉某一条草稿或原地改它，这样我能改主意而不必重新上传。
22. 作为用户，我想在刷新页面后得到「草稿只在内存、已丢失」的明确后果，这样我不会以为改动还在。
23. 作为用户，我想在同一行既改样式又改内容到需要重排时被预检拦下并告知需分开两次提交，这样我不会提交一整批注定失败的改动。
24. 作为用户，我想点「保存」就把改好的 PDF 下载回本机，这样本地原文件交给我自己决定覆盖还是另存。
25. 作为用户，我想点「另存」填一个 `write_root` 下的相对路径，页面回显落盘路径，这样改好的文件能在服务器侧留档。
26. 作为用户，我想在 `write_root` 未配置时看到「另存可写到任意路径」的提示，这样我知道这次写入没有边界保护。
27. 作为用户，我想在一次提交失败时看到每条错误标红在对应的草稿项上，这样我知道该改哪一条。
28. 作为用户，我想在保存成功后被自动刷新到新的快照（新 `inspect` + 新渲染），这样我能接着改下一处。
29. 作为用户，我想保存成功后草稿被清空且源换成刚产出的文件，这样下一次保存不会把历史草稿重放一遍。
30. 作为用户，我想在改完后知道这次改了文字几处、字段几个、图片几张、以及有没有降级提示（`warnings`），这样我对结果有数。
31. 作为用户，我想源 blob 过期（2 小时 TTL）时被提示重新上传，这样我不会对着一份取不到的文件继续改。
32. 作为维护者，我想新加的能力与字段都进 `cargo test`，这样契约不会被悄悄改坏。
33. 作为维护者，我想页面有一条 headless 浏览器的 DOM 回归，这样页面交互坏了 CI 能红。
34. 作为维护者，我想 ADR 0002 记录这次推翻「不做网页 UI」的前提与渲染 / 草稿 / 保存语义的决定，这样后来的人不用猜为什么改了。

## Implementation Decisions

### 形态
- `pdf-edit` 从 headerless 变成**带插件页**：源清单加 `ui: {type: "web", entry: "index.html"}`；仍 `modes: ["tool"]`、`protocol: 1`。页面静态文件放包的 web payload 里，由宿主反代到 `/plugin-ui/pdf-edit/<token>/`，页面用相对路径，不写死前缀。
- 插件进程**不起 HTTP / WebSocket 服务**；页面只有 `plugin-ui` 客户端那几样手段（`invoke` / `invokeResult` / `uploadBlob` / `downloadBlob`）。
- 只做插件页，不加 Agent 侧栏 panel 入口。

### 能力契约变更（七条）
1. **新增能力 `render`**：入参 `path`（接受 `{"$blob": id}`）+ `page` + `dpi`（默认 144），返回单页 PNG 的 `$blob`。渲染用 `pdf_oxide` 自带的 `rendering::render_page`（`RenderOptions{dpi, format}` 直出 PNG，不引 pdfium）——**实测更正**：`rendering` 是 pdf_oxide 的特性开关（默认关），打开它带进 18 个传递依赖（`tiny-skia` / `fast_image_resize` / `fontdb` / `harfrust` / `hayro-jbig2` / `hayro-jpeg2000` 等），不加新的**直接**依赖、仍不引 pdfium。`render` 与 `inspect` / `edit` 过**同一道拒绝闸门**（`[need_password]` / `[permissions_deny_modify]` / `[encrypted_no_writeback]`）与同一份 `read_root` / `max_bytes` 边界。
2. **`inspect` 每页加 `width` / `height`**（pt，与 `bbox` 同口径，复用现有 CropBox → MediaBox → 沿 `/Parent` 继承的页 box 逻辑）。叠框要把 pt 换算成图上百分比，必须有它。
3. **`inspect` 的 `fields[]` 对 `choice` 加 `options: [{value, label}]`**（`/Opt` 的导出值与显示值；表单解析里已存在，之前没进 JSON）。
4. **`edit` 加 `output: "file" | "blob"`**（默认 `file`）。`blob` 模式写宿主 `incoming` 并返回 `$blob`，**不接受** `out` / `overwrite`；`file` 模式行为不变。这是「保存 = 下载」的出口。
5. **`path` 与 `images[].path` 接受 `{"$blob": id}`**（照 `ocr` 的先例：宿主解析成临时只读副本，**绕过 `read_root`**）。
6. **`errors[]` 改结构化**：保留 `message` 字符串，另加 `kind`（`edits` / `fields` / `images`）+ 项下标 + 目标 id，页面按下标标红。
7. **`inspect` 每页加 `rotate`**（票 08 落地时补的第七条）：0 / 90 / 180 / 270，沿 `/Parent` 继承（`/Rotate` 本来就是可继承属性），负数与超 360 的归一化，不是 90 的倍数的非法值当 0。旋转页降级要靠它 —— 没有这个字段，页面无从判断哪页该关掉叠框点选。

### 页面结构与数据流
- 页面三栏：页导航 / 渲染页 + 叠框 / 检查器与草稿面板。
- **草稿模型（一次提交）**：交互只改页面内存里的草稿；点「保存」或「另存」时把全部草稿拼成**一次** `edit` 调用（契合 `edit` 的原子性与「整批不写盘」）。提交成功后**源切到刚产出的文件**（下载场景换成返回的 `$blob`；另存场景换成 `write_root` 路径，其可读性依赖 `read_root` 配置），草稿清空，重新 `inspect` + 重新渲染。
- **草稿只在内存**：刷新即丢，不做 `localStorage` 持久化（源 blob 有 2h TTL，救回来的草稿会指向失效源）。每条草稿可单独移除、可原地改——这就是撤销，不另做撤销 / 重做栈。
- **文字行编辑**：一个可编辑文本框，提交时整行发 `text`；页面**不暴露** `insert` / `delete`、不做 diff（三条写法在插件侧收敛到同一条改写路径，输出等价）。
- **样式控件**：字号输入 + 颜色选择器（出 `#rrggbb`）+ 粗体开关；粗体按该行 `font` 是否标准 14 **预判**，不支持就禁用并写明原因。
- **重排与样式的冲突**：页面**预检**——同一行草稿里既有样式改动、又有会把内容改到需要重排的改动时标红，要求用户拆成两次提交（不改插件侧的限制）。
- **旋转页降级**：检测到 `/Rotate` ≠ 0 的页，页面标警告并**关闭该页的叠框点选**，只留清单编辑。
  页面靠 `inspect` 的 `pages[].rotate` 判断（第七条契约变更）；`bbox` 本身不归一化，所以这类页仍然
  只能从清单里选对象。
- **保存 / 另存语义**：保存 = `edit` 的 `blob` 模式 + 页面 `downloadBlob`；另存 = `edit` 的 `file` 模式 + `out` 填 `write_root` 相对路径并回显。`write_root` 未配置时照写，但页面顶部显式提示「另存可写到任意路径」。
- 保存成功后在页面显示本次 `edits` / `fields` / `images` 计数与 `warnings`。
  **实测约束（票 03 落地时发现）**：`output: "blob"` 的结果被宿主替换成 `resource_link` +
  `structuredContent.$blob`，插件带不出那六个字段（`ToolOutcome::Blob` 只有 path/name/mime）。
  所以「保存（blob）」这条路径**拿不到计数与 `warnings`**，只有「另存（file）」能拿到 —— 票 11
  要么把计数显示限定在另存路径，要么先扩 SDK 让 blob 结果带载荷，二者选一。
- **实测约束（票 07 落地时解决）**：`render` 的 `$blob` 要显示成图片，页面需要一个能喂给
  `<img src>` 的地址；而 `plugin-ui.mjs` 原本只给了 `downloadBlob`（会触发浏览器下载），没暴露
  blob 的 URL。票 07 给 `sdk/web/plugin-ui.mjs` 加了 `blobUrl(id)`（返回宿主内容库
  `/api/v1/blobs/<id>`，并像 `downloadBlob` 一样校验 id 形状），再 `plugin-tools sync` 刷各插件的
  vendored 副本；页面因此只用 SDK 的手段，**没有任何硬编码的绝对路径**。

### 边界与已知缺口
- `max_bytes` 超限、加密 / 权限受限、扫描页（`ocr_suggested`）都只做**提示与降级**，不新做 OCR、不做解密。
- `render` 超像素预算（默认 16 MP）时插件明确报错并让调用方降 dpi：页面把这条错误摊出来，并给一个
  「用 72 dpi 重试」的按钮（页面不静默降采样）。
- 源 blob 过期（2h TTL）时页面提示重新上传。
- 三项明确留到下一版并单独立票：**新增图片（拖框定位置与尺寸）**、**`/Rotate` 归一化**（`inspect` 的全部 bbox 输出 + `edit` 的 bbox 入参 + 语料测试）、**解除「重排与样式不能同条」限制**。

### 文档
- 新增 `plugins/pdf-edit/docs/adr/0002-web-ui.md`：记录推翻 ADR 0001 的「只做 tool、headerless」前提，以及渲染 / 草稿一次提交 / 保存与另存语义 / 旋转页降级这几条决定。
- 同步 `plugins/pdf-edit/docs/specs/pdf-edit.md` 的 Out of Scope 与「已知缺口」。
- 根 `GLOSSARY.md` **不动**（「草稿」「源」是 pdf-edit 内部词，不是本仓库的领域词）。

## Testing Decisions

- **好测试只测对外行为**：给一份 PDF、给一次调用，看返回的 JSON 与产出的文件；页面侧看真实 DOM 上的框、草稿、调用参数。不测内部函数拆分。
- **seam 一（沿用现有）**：Rust 侧走现有协议 seam——在 `cargo test` 里调能力、看 JSON 与文件。覆盖新增/变更的契约：`render` 出 PNG blob、`edit` 的 `output: "blob"`、`path` / `images[].path` 吃 `{"$blob": id}`、`errors[]` 结构化、`pages[].width/height`、`fields[].options`，外加 `CAPABILITIES` 与 `package/manifest.json` 的 drift 测试。
- **seam 二（新增，只有这一个）**：页面走 headless 浏览器的 DOM 回归——照 `plugins/deck/tests/ui-dom.test.mjs` 的范式，node 起本地 http、用桩 `plugin-ui.mjs` 返回固定的 `inspect` / `render` 数据、打开**真实**页面，断言叠框位置、选中与草稿增删、预检标红、保存 / 另存传给 `edit` 的参数。把换算与草稿状态的断言放在这一条里，不再另开纯函数测试 seam。
- 现有语料（文字层 / 表单 / 图片 / 子集字体 / 扫描件 / 加密）继续用于 Rust 侧回归。
- 再加一遍**人工验收**：真实上传 → 叠框点选 → 改草稿 → 保存（下载）→ 另存（写 `write_root`）。

## Out of Scope

- 新增图片（在渲染页上拖框定位置与尺寸）。
- `/Rotate` 归一化（旋转页在 v1 只降级，不点选）。
- 解除「重排与样式不能同条 `edit`」的限制。
- 打开服务器上已有路径的入口（v1 只支持上传）。
- Agent 侧栏 panel 入口。
- 撤销 / 重做栈、草稿跨刷新持久化。
- OCR（扫描页只提示 `ocr_suggested`）、解密后写回。
- 多文件 / 批量处理、协同编辑、访问权限模型。

## Further Notes

- 结论来源：三轮 `/grill-with-docs` 的 20 个决策；上游文档 `plugins/pdf-edit/docs/specs/pdf-edit.md`、`plugins/pdf-edit/docs/adr/0001-pdf-edit.md`。
- 已核实的事实依据：`pdf_oxide 0.3.78` 自带 `rendering::render_page`（PNG / JPEG 直出，`image` crate 已在依赖里）；表单解析已把 `/Opt` 解析成（导出值, 显示值）；`inspect` 目前不返回页尺寸；`edit` 的 `errors[]` 目前是字符串数组；`text` / `insert` / `delete` 在插件侧收敛到同一条改写路径；blob 有 2 小时 TTL、上限 512 MiB；`plugins/pdf-edit` 目录下没有 `changelog.json`。
- 仓库里可照抄的先例：`plugins/ocr` 的 `payload/web`（上传 → 能力 → 结果 的页面形态）、`plugins/photocraft`（渲染出图返回 `$blob`）、`plugins/deck/tests/ui-dom.test.mjs`（UI DOM 回归）。
