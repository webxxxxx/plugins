# ADR: pdf-edit 网页编辑器 —— 从 headerless tool 到带插件页

第一版把 `pdf-edit` 定成「只做 tool、headerless」，理由是调用方是 agent、不需要页面，因此**不做页面渲染预览**（ADR 0001）。现在要在浏览器里上传 PDF、看得见页面、点框编辑并保存与另存，这条前提被推翻：插件加一个插件页，新增 `render` 能力出单页 PNG，改动在页面攒成草稿、一次 `edit` 提交。

> 状态：**已定稿**；来源：`/grill-with-docs` 三轮 20 问 + 规格 `pdf-edit-web-ui`
> （`.scratch/pdf-edit-web-ui/spec.md`）；日期：2026-12

## 背景

需求：在浏览器里**上传**一份 PDF、**在线编辑**、**保存**与**另存**。

动手前查证到的约束（决定了后面的取舍）：

- 宿主把插件页反代到 `/plugin-ui/<id>/<token>/`，**插件进程不起 HTTP**；页面只有 `invoke` /
  `uploadBlob` / `downloadBlob` 这几样手段。
- 上传来的文件在服务端**只是临时 blob（2 小时 TTL）**，没有「原文件」可覆盖。
- `inspect` / `edit` 以 id 寻址、单次调用**整批原子写盘**；但 id 是**位置型**、每次 `inspect`
  重新编号。
- `/Rotate` 未归一化：旋转页的 `bbox` 与视觉位置对不上。
- `pdf_oxide 0.3.78` 自带 `rendering::render_page`（PNG / JPEG 直出），`image` crate 已在依赖里，
  **不需要 pdfium**。

## 决策

1. **形态**：只做**插件页**（源清单加 `ui: {type: "web", entry: "index.html"}`），仍
   `modes: ["tool"]`、`protocol: 1`；不挂 Agent 侧栏 panel。页面**按需渲染当前页**（新增
   `render` 能力：入参 `path`/`{"$blob": id}` + `page` + `dpi`，默认 144，返回单页 PNG 的
   `$blob`），把 `inspect` 的 `bbox` 叠成可点选的框，点框在侧栏改。
2. **渲染与坐标**：叠框靠 `inspect` 新增的 `pages[].width` / `height`（pt，与 `bbox` 同口径）
   换算成图上百分比。`/Rotate` ≠ 0 的页**降级**：标警告、关闭该页叠框点选、只留清单编辑；
   归一化**单独立票**，本轮不做。
3. **草稿一次提交**：页面只在**内存**攒草稿，点「保存」或「另存」时把全部草稿拼成**一次**
   `edit` 调用（契合 `edit` 的「任一处失败整批不写盘」）。提交成功后**源切到刚产出的文件**
   （下载场景换成返回的 `$blob`；另存场景换成 `write_root` 路径），草稿清空，重新 `inspect` +
   重新渲染。**不做** `localStorage` 持久化（源 blob 会过期），**不做**撤销栈——每条草稿可单独
   移除或原地改，那就是撤销。
4. **保存与另存语义**：**保存** = `edit` 的 `output: "blob"` + 页面 `downloadBlob`（是否覆盖
   本机原文件交给浏览器）；**另存** = `output: "file"` + `out` 填 `write_root` 相对路径并回显
   落盘路径。`write_root` 未配置时照写，但页面顶部显式提示「另存可写到任意路径」。
5. **只上传、不打开服务器路径**；图片只做「上传新图替换已有图（保持原位置与原显示尺寸）」，
   **新增图片（拖框定位置尺寸）留到下一版**。
6. **为页面补齐四条契约**：新增 `render`；`inspect` 加页尺寸与 `choice` 的
   `options: [{value, label}]`；`edit` 加 `output: "file" | "blob"` 并让 `path` 与
   `images[].path` 接受 `{"$blob": id}`；`errors[]` 结构化（`message` + `kind` + 项下标 +
   目标 id），页面按项标红。

## 考虑过的备选

- **不做渲染、纯结构化清单编辑**：否——编辑文字时看不到页面，点选靠猜 `bbox` 数字。
- **不新增能力，把 pdf.js 之类渲染器 vendor 进页面**：否——仓库的浏览器 toolkit 是「无构建
  步骤」，vendor 第三方渲染器多一份要跟着宿主反代路径维护的库；而 `pdf_oxide` 自己就能渲染。
- **逐改逐存**（每改一处立刻 `edit` 写盘再重新 `inspect`）：否——id 是位置型、每次重新编号，
  选中项会漂，而且每改一处都要等一次写盘。
- **每次保存都从最初上传的文件重放全部草稿**：否——草稿会一直累积、越改越慢，且源 blob 2 小时
  就过期。
- **「保存」也一律写成 `write_root` 文件**：否——用户拿不到文件，还得自己去服务器目录取。
- **把位置型 id 改成稳定 id**：不在本轮——要动 `inspect` / `edit` 的寻址契约，风险与收益不成
  比例；「攒草稿一次提交」已经把这个痛点绕开。

## 后果

- **ADR 0001 的「只做 tool、headerless」与「第一版不含网页 UI、页面渲染预览」不再成立**；
  其余决策（能力分工、crate 选型、写回边界、加密拒绝）仍然有效。
- 三项明确留到下一版并单独立票：**新增图片（拖框定位）**、**`/Rotate` 归一化**、**解除「重排与
  样式不能同条 `edit`」的限制**（本轮页面用预检要求用户拆成两次提交）。
- 根 `GLOSSARY.md` **不动**：「草稿」「源」是 pdf-edit 内部词，不是本仓库的领域词。
- 自动化回归只开一条新的 seam：页面走 headless 浏览器的 DOM 回归（照
  `plugins/deck/tests/ui-dom.test.mjs` 的范式，桩 `plugin-ui.mjs`）；Rust 侧新增契约走现有协议 seam。
