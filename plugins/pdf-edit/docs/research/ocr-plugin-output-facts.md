# ocr 插件输出事实：坐标、版面与置信度

> 调研时间：2026-12-21（UTC 2026-12-20 16:34 实测）。来源：插件 manifest / config schema、插件源码 `plugins/ocr/src/`、引擎源码 `oar-ocr 0.11.2`（`indra` 模块）、当天实测输出；未核实的写「未核实」，不猜。
> 目的：给 wayfinder 地图 `pdf-image-ocr` 的票「『保持原来的布局』的验收口径」（`.scratch/pdf-image-ocr/issues/08-issue.md`）当事实依据。不含实现方案。

## 结论速览

| 问题 | 答案 |
|---|---|
| bbox 坐标系 | `[x0, y0, x1, y1]`，**左上原点、y 向下**，单位 = 页面 / 图片**像素** |
| PDF 光栅化 | `pdf_dpi` 默认 **200**，`scale = pdf_dpi / 72`；`pt = px × 72 / dpi` |
| `blocks[].label` | 10 个：`Text` / `Section-Header` / `Page-Header` / `Page-Footer` / `List-Group` / `Table` / `Caption` / `Footnote` / `Table-Of-Contents` / `Form` |
| 顺序 | `lines` 与 `blocks` 都是**reading order**（`order.onnx`）；少于 2 行时 `blocks` 为空 |
| `confidence` | 行内 CTC 峰值概率均值（0–1）；**< 0.5 的行文本为空**；< 0.9 由语言模型重读 |
| `rotation` / `skew` / `vertical` | 逆时针转过 90° 的倍数 / 摆正倾斜角（度）/ 竖排页 |
| `pages` | `"1-3,5"` 或 `[1,3,5]`，1 起；超过 `pdf_max_pages`（默认 40）拒绝 |

## 1. 坐标系与 bbox 格式

- `lines[].bbox` 与 `blocks[].bbox` 都是 `[x0, y0, x1, y1]`，单位**像素**，原点**左上**、y 向下。
  - 源码：`oar-ocr-0.11.2/src/indra/mod.rs` → `IndraLine.bbox`：「`[x0, y0, x1, y1]` in pixels of the upright page」；`IndraBlock.bbox` 同。
  - 实测（600×400 PNG，把字画在 (60,40) 与 (60,330)）：返回 `width=600, height=400`；两行 bbox 是 `[64.9, 45.4, 339.4, 73.6]` 与 `[67.0, 334.9, 419.3, 364.5]` —— 第二行 y 在下（334.9），y 是「上边 → 下边」。
  - 不是 `[x, y, w, h]`：第一行高 73.6 − 45.4 = 28.2 px（28pt Arial 的行高，合理）；若第二个数是高度它对不上。
- 输出里的 `width` / `height` 就是 bbox 所在页面 / 图片的尺寸（像素）。
- 页面被旋转 / 摆正时 bbox 落在哪个坐标系，见 §5。

## 2. PDF 光栅化与换算

- 配置 `pdf_dpi`：默认 **200**，范围 72–600（`plugins/ocr/package/config.schema.json`、`src/config.rs`）。光栅化 `scale = pdf_dpi as f32 / 72.0`（`src/main.rs` `run_pdf`）。
- 实测：`plugins/sshfs/out/build/zlib-1.3.1/zlib.3.pdf` 第 1 页 `/MediaBox [0 0 612 792]`（pt）→ 返回 `width=1699, height=2200`。
  792 × 200 / 72 = 2200 精确；612 × 200 / 72 = 1700，得到 1699（取整差 1 px）。
- 换算（`rotation=0` 且 `skew=0`）：
  - `x_pt = x_px × 72 / pdf_dpi`
  - `y_pt_from_top = y_px × 72 / pdf_dpi`；PDF 用户空间（原点左下）`y_pdf = page_height_pt − y_pt_from_top`
  - 200 dpi 下 1 px = 0.36 pt。
  - 例：该页 header `ZLIB(3)` 的 bbox y 112.5–139.2 px → 自页顶 40.5–50.1 pt → PDF y ≈ 741.9–751.5（页高 792）。
- 光栅化走 `hayro`（`src/main.rs` `render_page`）；是否应用页面 `/Rotate` 未核实。

## 3. blocks 标签与阅读顺序

- `blocks[].label` 取值来自 `oar-ocr/src/indra/order.rs` 的 `BLOCK_CLASSES`（10 个）：
  `Text`、`Section-Header`、`Page-Header`、`Page-Footer`、`List-Group`、`Table`、`Caption`、`Footnote`、`Table-Of-Contents`、`Form`。
  本机实测见到 5 种：`Text`、`Section-Header`、`Page-Header`、`Page-Footer`、`List-Group`。
- 顺序：`IndraPage.lines` = “Lines in reading order”；`IndraPage.blocks` = “Layout blocks in reading order (empty for a page with fewer than two lines)”。
  阅读顺序来自 `order.onnx`（配对 logits 解码，`indra/order.rs`）；块内回退 XY-cut / top-down；`Table` / `Table-Of-Contents` / `Form` 三类按行读（`GRID_CLASSES = [5, 8, 9]`）。
- 块切分：连续行之间 same-block logit 变负就断块（`indra/layout.rs`）。
- 实测（900×500 两栏图，左栏 3 行、右栏 3 行）：`lines` 顺序是「左 1、左 2、左 3、右 1、右 2、右 3」，`blocks` 同样先左栏后右栏 —— **按栏读，不是按行横跨**。同一次输出里 `LEFT ONE` + `LEFT TWO` 并成一个 `Text` 块，`LEFT THREE` 单独成块。
- `blocks[].text` 是块内多行拼接；`lines[].text` 是单行。
- 默认 `keep_furniture=false`：页眉页脚不进 `markdown`（但仍在 `lines` / `blocks` 里）。
  `table_heads`（默认 false）用阅读顺序模型重建表格头；`math`（默认 true）把公式写成行内 LaTeX。

## 4. confidence

- 含义：`IndraLine.confidence` = “Mean CTC peak probability (1.0 for a math reading)”（`indra/mod.rs`、`recognize.rs`）→ 该行各字符 softmax 峰值概率的均值，范围 0–1。
- 引擎常量（`indra/mod.rs`）：
  - `MIN_CONF = 0.5` —— “A recognized line under this mean CTC peak probability gets no text”：行仍在 `lines` 里，`text` 为空；
  - `LM_GATE = 0.9` —— 低于 0.9 的行用 beam search + n-gram 语言模型重读（`LM_BEAM = 8`），高于则贪心解码。
- 插件配置里**没有**置信度阈值项（`config.schema.json` 只有 8 个字段：models_dir / math / keep_furniture / table_heads / workers / read_root / pdf_dpi / pdf_max_pages）。阈值只存在于引擎内部。
- 实测值：清晰合成图 0.9653–0.9997；小灰字 0.985；旋转 90° 未转正的图 → 一条 `confidence: 0.0`、`text: ""` 的空行（行存在、文本为空）。
- 对调用方的含义：0.0 基本等于「这行没读出来」；0.5 以下引擎自己就放弃；0.9 是内部重读门槛，对调用方无语义 —— 想设阈值只能自己按 `confidence` 过滤。

## 5. rotation / skew / vertical

- `rotation`（u32）：输入被**逆时针**转过的度数（0 / 90 / 180 / 270），先转正再读；`page.rotation = if vertical { 0 } else { 90 * turns }`。由 `orient.onnx`（5 类，第 4 类 = 竖排）判断，**概率 > `ORIENT_MIN = 0.95` 才真转**。bbox 在「转正后的页面」坐标系，`width` / `height` 也是。
- `skew`（f32）：读之前摆正的倾斜角（度）。`DESKEW_MAX = 45`（搜索范围）、`DESKEW_MIN = 0.3`（小于 0.3° 视作 0；`skew` 四舍五入到 0.01）。bbox 会映射回摆正之前的页面（`unrotate_box`）。实测一直 `0.0`。
- `vertical`（bool）：页面是竖排（中日文）；读时逆时针转 90°、每列当一行；**bbox 在页面原状上**，且 `rotation` 保持 0。
- 实测注意点：把一张 24pt 横排英文图整体转 90° 后 OCR，返回 `rotation: 0`、text 为空 —— 这个输入上方向模型没有判成要转（没到 0.95 门槛）。输入不保证横排时不能指望它自动转正。

## 6. pages 参数、上限与输出形状

- `pages`：字符串 `"1-3,5"`（允许空格、忽略空段）或整数数组 `[1,3,5]`；**1 起**（0 → 报错「页码从 1 开始」）；越界 → 报错「页码 N 超出总页数 M」。（`src/main.rs` `parse_pages` / `check_page`）
- 不写 `pages` → 读全部页；选中页数 > `pdf_max_pages`（默认 40，范围 1–2000）→ 报错「要读 N 页，超过 pdf_max_pages=40；用 pages 缩小范围或调高配置」。
- PDF 输入输出形状（`format=json`）：顶层 `text` / `markdown` / `pageCount`（PDF 总页数） / `pages[]`；每页 `page`（1 起）/ `width` / `height` / `rotation` / `skew` / `vertical` / `lines[]` / `blocks[]` / `text` / `markdown`。
- 图片输入：没有 `pages` 数组与 `pageCount`，同名字段直接在顶层。
- `format`：`json`（默认）/ `text` / `markdown`；后两者只回字符串。
- 契约见 `plugins/ocr/package/manifest.json` 的 `inputSchema` / `outputSchema`。
- `read_root`：非空时相对 `image` 从该目录解析，绝对路径越界拒绝；blob 形式（`{"$blob": …}`）由宿主解析成 temp 路径，不受 `read_root` 约束（`src/main.rs` `image_argument`）。
- PDF 按文件头 `%PDF-` 识别，不看扩展名（`is_pdf`）。

## 7. 性能（实测观察，都是上界）

- hook 形态下每次调用起一个新进程，**每次都重新加载 Indra 模型**：`D:\svcd\logs\ocr-hooks.log` 里每次 `ocr start` 之后 3.0–4.9 s 才打印 `loading Indra OCR models` —— 固定开销。
- 当天六次调用（同机、workers=1）：
  - 600×400 图 2 行文字：≤ 10.2 s
  - 612×792 pt 的 PDF 单页（200 dpi → 1699×2200 px，约 50 行）：≤ 16.8 s
  - 900×500 两栏图：≤ 7.8 s
  - 400–500 px 小图：4.7–7.8 s
  这些是相邻两次调用起点之差（含调用方自己的时间），**只是上界**；日志只记 start 与模型加载，不记结束时刻。manifest / schema 里没有公开的耗时数字。

## 8. 未核实 / 存疑

- **日志里的 `math=false` 与配置里的 `math: true` 不一致**：仓库 `package/config/config.json`、部署 `0.2.0/config/config.json`、部署根 `config` 三份都是 `math: true`，但 `ocr-hooks.log` 打印 `math=false`。源码里 `Config::default()` 的 `math` 是 false，配置路径来自 `Context::from_env()` 的 `SVCD_CONFIG` —— 推断 hook 进程可能没拿到 `SVCD_CONFIG`（读了默认配置），**未核实**。若成立，`pdf_dpi` / `pdf_max_pages` 等在 hook 调用下也走默认值（恰好与当前配置相同，实测分不出来）。要用这些开关前先验证。
- PDF 光栅化是否应用页面 `/Rotate`：未核实（见 §2）。
- PNG 以外的图片格式、多页 TIFF 等未测。
- `blocks` 的 10 个 label 是否都会出现：只实测到 5 种。

## 实测样本

| 样本 | 输入 | 结果要点 |
|---|---|---|
| `ocr-probe.png` | 600×400 PNG，2 行 28pt 字 | bbox 见 §1；`blocks` 的 label 为 `Section-Header` / `Text`；`markdown` 第一行变成 `## HELLO WORLD` |
| `ocr-probe-2col.png` | 900×500 PNG，两栏各 3 行 | `lines` / `blocks` 按栏排序（§3） |
| `zlib.3.pdf` 第 1 页 | 612×792 pt，`pdf_dpi=200` | `width=1699, height=2200`；`pageCount=2`；`pages` 只含第 1 页（§2、§6） |
| `ocr-probe-rot90.png` | 横排图整体转 90° | `rotation: 0`、text 空、一行 `confidence: 0.0`（§5、§4） |
| `ocr-probe-faint.png` | 9pt 灰字 | 置信度 0.985（§4） |
