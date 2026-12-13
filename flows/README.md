# 跨插件工作流

本目录放**把多个插件串起来**的 `flow/2.0` 定义；单个插件自带的示例留在各自的
`plugins/<id>/examples/`。目前只有一条：

| 文件 | 串了谁 | 做什么 |
|---|---|---|
| `poster-from-brief.flow.json` | openai（core）+ mcp（core）+ photocraft | 一句描述 → 文案 → 竖版海报 PNG → 设计稿留档 |

## poster-from-brief · 按描述生成海报图

![深色主题](preview-dark.jpg) ![浅色主题](preview-light.jpg)

（左：`theme=dark`；右：`theme=light`；4:5。9:16 见 [preview-9x16.jpg](preview-9x16.jpg)。）

输入一句话，输出一张 1080×1350 的宣传海报：主标题、副标题、英文 tagline 由 openai
按描述现写，画面由 photocraft 用渐变、光斑、细环和排版实时画出来，最后把这一版的
设计稿（描述 + 文案 + 配色）写成 Markdown 留档。

**它不是 AI 出图。** 这条流里没有任何扩散模型或图像生成服务：画面是矢量图形和文字，
所以风格稳定、可复现，但没有照片级细节。要真出图，见文末「换成 MCP 出图」。

### 管线

| 节点 | 能力 | 做什么 |
|---|---|---|
| `prompt` | `openai.chat@0` | 系统提示词把描述压成一行 `主标题｜副标题｜英文 tagline` |
| `fields` | `value` | 取 `choices[0].message.content`，按竖线切成三段 |
| `copy` | `value` | 删首尾空格、合并连续空格（模型常在分隔符两侧加空格） |
| `mode` | `value` | 主题输入缺省 `dark` |
| `palette` | `value` | 主题 → 背景 / 文字 / 弱化 / 强调 / 光斑五个颜色 |
| `layout` | `value` | 画布宽高（缺省 1080×1350）与页边距 |
| `new` | `photocraft.doc_new@0` | 按主题底色建画布 |
| `draw` | `photocraft.command_batch@0` | 一次跑 10 条引擎命令：渐变 → 两团光斑 → 细环 → 顶线 → 品牌行 → tagline → 主标题 → 强调条 → 副标题 |
| `export` | `photocraft.doc_export@0` | 导出 PNG 到写根 |
| `archive` | `mcp.call@0` → `local` / `file.write` | 设计稿写成 `<output>.plan.md` |
| `done` | `value` | 回图片路径、文案、主题、尺寸 |

一次 run 只调一次 LLM，其余都是本地渲染。

### 输入

| 键 | 必填 | 缺省 | 说明 |
|---|---|---|---|
| `brief` | 是 | — | 画面描述，一句话即可，例如「深夜便利店，暖光和冷雨」 |
| `output` | 否 | `poster.png` | photocraft 写根内的路径；扩展名决定格式（`png`/`jpg`/`webp`…） |
| `width` | 否 | `1080` | 画布宽，≥200 |
| `height` | 否 | `1350` | 画布高，≥200 |
| `theme` | 否 | `dark` | `dark` / `light` / `vivid` |
| `plan_path` | 否 | `<output>.plan.md` | 设计稿留档路径，相对内置 file 根 |

版式按宽高比例定位，所以 4:5、3:4、9:16 都能用；**横版不保证好看**（文字块固定在下方三分之一）。

### 输出

```json
{
  "image": "poster.png",
  "plan": "poster.png.plan.md",
  "title": "深夜便利店",
  "subtitle": "加班到很晚的人在这里歇脚",
  "tagline": "LATE NIGHT WARM LIGHT",
  "theme": "dark",
  "width": 1080,
  "height": 1350
}
```

### 装进去

```sh
flow upsert flows/poster-from-brief.flow.json
# 已存在时加 --if-match "$(flow show poster-from-brief | ... 里的 revision)"
```

也可以走控制台「编排」页面粘贴同一份 JSON，或者 `PUT /api/v1/flows/poster-from-brief/definition`
（已存在的定义要带 `If-Match: <revision>`，否则 409）。

### 跑起来

`bindings` 必填：`uses → provider` 一一对应，不猜默认 provider。

```sh
flow run poster-from-brief \
  --binding openai.chat@0=openai \
  --binding photocraft.doc_new@0=photocraft \
  --binding photocraft.command_batch@0=photocraft \
  --binding photocraft.doc_export@0=photocraft \
  --binding mcp.call@0=mcp \
  --input '{"brief":"雨后老城区的书店窗口，暖黄灯和湿石板","theme":"dark","output":"shop.png"}'
# → run-1797146130331-25
flow show-run run-1797146130331-25
```

前置条件：

- `photocraft` 插件已安装，**服务在跑**（`svc start photocraft`）。`doc_new` /
  `doc_export` 这类能力没有 hook，服务停着时直接报 `plugin photocraft is not running`，
  run 会在 `new` 节点失败。想让「停着也能跑」，把三个节点换成一条 `photocraft.batch@0`，
  见 `plugins/photocraft/examples/photocraft-tool-text.flow.json`；
- `openai` 与 `mcp` 两个 core 包在（设置 → 系统组件），且 `openai` 配了
  `api_key` / `base_url` / `default_model`；
- `mcp` 的配置里至少要有一个 server 能用 `file.write`：当前模板里是 `local`，指向宿主自己的 MCP 面。

### 文件落在哪

- **图片**：photocraft 的 `write_root`，缺省 `<data>/plugins/photocraft/data/write/<output>`。
- **设计稿**：`mcp.call` 走宿主内置的 `file` 能力，只能写它自己的根。当前环境是
  `<data>/temp`，宿主按 `temp_retention_secs`（缺省 2 小时）清理。要长期保留，把
  `svcd.conf` 的 `file_roots` 指到持久目录，或者把这个 `.md` 和 PNG 一起拷走。
  这一步失败不影响出图（`on_error: continue`），此时输出里的 `plan` 是 `-`。

### 主题

| 主题 | 背景 | 文字 | 弱化 | 强调 | 光斑 |
|---|---|---|---|---|---|
| `dark` | `#0b0f19` | `#f8fafc` | `#94a3b8` | `#22d3ee` | 青，10% |
| `light` | `#f4f1ea` | `#111827` | `#6b7280` | `#e4572e` | 珊瑚，8% |
| `vivid` | `#12002b` | `#ffffff` | `#c4b5fd` | `#f0abfc` | 品红，12% |

改配色只动 `palette` 节点；改版式只动 `draw` 节点里的 10 条命令——都是
`photocraft.command_list` 里公开的引擎命令，参数见 `photocraft.command_list`。

### 边界

- **文案靠格式约定**：系统提示词要求模型只输出 `A｜B｜C` 一行，`fields` 按 `|` 切。
  模型跑偏时：说多了（前缀、解释）会混进主标题，画面上看得见；少一段则副标题或
  tagline 变空字符串，`type.create` 会建一个空文字层（不报错，就是那两行没了）；
  真正会失败的是主标题整段缺失。修法是收紧提示词或换 `model`。
- **中文字体走系统字体**：`Microsoft YaHei`，英文 `Arial`。目标机器缺字体时
  PhotoCraft 会回退并在 `photocraft` 日志里打警告。
- **photocraft 的导出是拍平的**：`doc_export` 会把图层压成一张图，PSD 图层不保留；
  要可编辑的工程文件，把 `draw` 之后的 `doc_export` 换成 `doc_save` + `.pcraft`。
- **一次 run 一张图**：批量出图在外面循环调 run，别在流里塞循环。

### 换成 MCP 出图

这条流里 `mcp` 那一步只用了相邻的 `file.write`，为的是把链路跑通、留档可查。
要接真正的图像生成 MCP server（nano-banana、fal、ComfyUI 之类）：

1. 在 **设置 → 系统组件 → mcp** 的配置里加一个 `servers` 条目（`http` 或 `stdio`）；
2. 把 `archive` 节点换成那个 server 的生成工具（`server`/`tool`/`arguments` 三个参数原样改），
   把返回的图片路径交给 `new`/`place`（`photocraft.doc_place` 可以把外部图片放成智能对象）；
3. 文字层和导出节点不用动——photocraft 依旧负责排版、加字和压平导出。
