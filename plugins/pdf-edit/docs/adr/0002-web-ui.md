# ADR: pdf-edit 网页编辑器 —— 从 headerless tool 到带插件页

第一版把 `pdf-edit` 定成「只做 tool、headerless」，理由是调用方是 agent、不需要页面，因此**不做页面渲染预览**（ADR 0001）。现在要在浏览器里上传 PDF、看得见页面、点框编辑并保存与另存，这条前提被推翻：插件加一个插件页，新增 `render` 能力出单页 PNG，改动在页面攒成草稿、一次 `edit` 提交。

> 状态：**已定稿**（`render` 能力已落地，见票 02；插件页骨架——`ui` 声明、上传、页导航、按需渲染、
> 逐页状态——由票 07 落地；叠框点选与旋转页降级由票 08 落地；文字行草稿编辑由票 09 落地；
> 保存（blob 下载）与另存（`write_root` 落盘）、提交后切源与刷新由票 11 落地；
> 提交失败按结构化的 `errors[]` 标红到草稿项由票 12 落地）
> 来源：`/grill-with-docs` 三轮 20 问 + 规格 `pdf-edit-web-ui`（`.scratch/pdf-edit-web-ui/spec.md`）
> 日期：2026-12

## 背景

需求：在浏览器里**上传**一份 PDF、**在线编辑**、**保存**与**另存**。

动手前查证到的约束（决定了后面的取舍）：

- 宿主把插件页反代到 `/plugin-ui/<id>/<token>/`，**插件进程不起 HTTP**；页面只有 `plugin-ui`
  客户端那几样手段（`invoke` / `invokeResult` / `uploadBlob` / `downloadBlob` 等，见 README §6.6）
  —— 拿 `structuredContent.$blob` 必须用 `invokeResult`，`invoke` 只返文本（README §6.7）。
- 上传来的文件在服务端**只是临时 blob（2 小时 TTL）**，没有「原文件」可覆盖。
- `inspect` / `edit` 以 id 寻址、单次调用**整批原子写盘**；但 id 是**位置型**、每次 `inspect`
  重新编号。
- `/Rotate` 未归一化：旋转页的 `bbox` 与视觉位置对不上。
- `pdf_oxide 0.3.78` 自带 `rendering::render_page`（PNG / JPEG 直出），**不需要 pdfium**；但它
  挂在 `rendering` 特性后面（默认关），打开后带进 `tiny-skia` / `fast_image_resize` / `fontdb` /
  `harfrust` / `hayro-jbig2` 等 18 个传递依赖（`image` crate 本来就已在依赖里）。

## 决策

1. **形态**：只做**插件页**（源清单加 `ui: {type: "web", entry: "index.html"}`），仍
   `modes: ["tool"]`、`protocol: 1`；不挂 Agent 侧栏 panel。页面**按需渲染当前页**（新增
   `render` 能力：入参 `path`/`{"$blob": id}` + `page` + `dpi`，默认 144，返回单页 PNG 的
   `$blob`；它与 `inspect` / `edit` 过**同一道拒绝闸门**——`[need_password]` /
   `[permissions_deny_modify]` / `[encrypted_no_writeback]`——与同一份 `read_root` /
   `max_bytes` 边界），把 `inspect` 的 `bbox` 叠成可点选的框，点框在侧栏改。
2. **渲染与坐标**：叠框靠 `inspect` 新增的 `pages[].width` / `height`（pt，与 `bbox` 同口径）
   换算成图上百分比。`/Rotate` ≠ 0 的页**降级**：标警告、关闭该页叠框点选、只留清单编辑
   （代价：这类页上用户只能从清单里选，不能点框）；归一化要动 `inspect` 的全部 bbox 输出 +
   `edit` 的 bbox 入参 + 语料测试，**本轮不做，待立票**。
3. **草稿一次提交**：页面只在**内存**攒草稿，点「保存」或「另存」时把全部草稿拼成**一次**
   `edit` 调用（契合 `edit` 的「任一处失败整批不写盘」）。提交成功后**源切到刚产出的文件**
   （下载场景换成返回的 `$blob`；另存场景换成 `write_root` 路径——**它能不能被下一次 `inspect`
   读到，取决于 `read_root` 是否覆盖 `write_root`**），草稿清空，重新 `inspect` + 重新渲染。
   **不做** `localStorage` 持久化（源 blob 会过期），**不做**撤销栈——每条草稿可单独移除或原地
   改，那就是撤销。
4. **保存与另存语义**：**保存** = `edit` 的 `output: "blob"` + 页面 `downloadBlob`（是否覆盖
   本机原文件交给浏览器）；**另存** = `output: "file"` + `out` 填 `write_root` 相对路径并回显
   落盘路径。`write_root` 未配置时照写，但页面顶部显式提示「另存可写到任意路径」——页面靠
   `inspect` 返回顶层回显的 `write_root`（未配置为 `null`）判断要不要显示这条提示（票 11 补的
   唯一一处契约回显）。**保存（blob）拿不到 `edits` / `fields` / `images` 计数与 `warnings`**
   （blob 结果被宿主换成 `resource_link`），页面就把计数显示限定在「另存」这条路径，并在保存
   的结果里直说这件事，不去扩 SDK。
5. **只上传、不打开服务器路径**；图片只做「上传新图替换已有图（保持原位置与原显示尺寸）」，
   **新增图片（拖框定位置尺寸）留到下一版**。
6. **为页面补齐八条契约**：① 新增 `render`；② `inspect` 每页加 `width` / `height`；
   ③ `inspect` 的 `choice` 字段加 `options: [{value, label}]`；④ `edit` 加
   `output: "file" | "blob"`；⑤ `path` 与 `images[].path` 接受 `{"$blob": id}`；
   ⑥ `errors[]` 结构化（`message` + `kind` + 项下标 + 目标 id），页面按项标红（票 12 落地：
   按**提交时**的入参顺序把错误指回草稿项，结构化但对不上草稿的列在页面顶部、不静默丢，
   整批级的纯文本原因只由结论那行小字说；表单 / 图片草稿的创建入口归票 10，三类的端到端
   DOM 回归归票 13）；
   ⑦ `inspect` 每页加 `rotate`（0 / 90 / 180 / 270，沿 `/Parent` 继承；读不到页结构时为 `null`，
   与 `width` / `height` 同一条纪律）—— 旋转页降级靠它判断，**票 08 落地时补的第七条**；
   ⑧ `inspect` 顶层回显 `write_root`（配了是路径、未配置是 `null`）—— 页面靠它判断「另存」有没有
   边界、要不要提示「另存可写到任意路径」，**票 11 落地时补的第八条**。

## 考虑过的备选

- **不做渲染、纯结构化清单编辑**：否——编辑文字时看不到页面，点选靠猜 `bbox` 数字。
- **不新增能力，把 pdf.js 之类渲染器 vendor 进页面**：否——仓库的浏览器 toolkit 是「无构建
  步骤」，vendor 第三方渲染器多一份要跟着宿主反代路径维护的库；而 `pdf_oxide` 自己就能渲染。
- **旋转页本轮一并归一化 / 或不处理接受错位**：否——归一化要改 `inspect` 的全部 bbox 输出、
  `edit` 的 bbox 入参与语料测试，会挡住页面主干；完全不处理则会让用户点到错位置。折中是
  **降级**：标警告、关掉叠框点选（代价可接受，旋转页仍能走清单编辑）。
- **逐改逐存**（每改一处立刻 `edit` 写盘再重新 `inspect`）：否——id 是位置型、每次重新编号，
  选中项会漂，而且每改一处都要等一次写盘。
- **每次保存都从最初上传的文件重放全部草稿**：否——草稿会一直累积、越改越慢，且源 blob 2 小时
  就过期。
- **「保存」也一律写成 `write_root` 文件**：否——用户拿不到文件，还得自己去服务器目录取。
- **把位置型 id 改成稳定 id**：不在本轮——要动 `inspect` / `edit` 的寻址契约，风险与收益不成
  比例；「攒草稿一次提交」已经把这个痛点绕开。

## 后果

- **ADR 0001 的「只做 tool、headerless」与「第一版不含网页 UI、页面渲染预览」不再成立**
  （`--ui headerless` 的脚手架选择同理）；其余决策（能力分工、crate 选型、写回边界、加密拒绝）
  仍然有效。
- 三项明确留到下一版、**尚未立票**：新增图片（拖框定位）、`/Rotate` 归一化、解除「重排与样式
  不能同条 `edit`」的限制（本轮页面用预检要求用户拆成两次提交）。
- 根 `GLOSSARY.md` **不动**：「草稿」「源」是 pdf-edit 内部词；仓库 glossary 收的是仓库级术语
  （如「源清单」），不因插件内部词扩张。
- 自动化回归只加一条新的测试接缝：页面走 headless 浏览器的 DOM 回归（照
  `plugins/deck/tests/ui-dom.test.mjs` 的范式，桩 `plugin-ui.mjs`）；Rust 侧新增契约走现有协议接缝。
