# 跨插件工作流

本目录放**把多个插件串起来**的 `flow/2.0` 定义；单个插件自带的示例留在各自的
`plugins/<id>/examples/`。目前只有一条：

| 文件 | 串了谁 | 做什么 |
|---|---|---|
| `poster-from-brief.flow.json` | openai（core）+ photocraft + turso | 一句话 → AI 写 PS 脚本 → photocraft 画 → 每轮脚本存 turso |

## poster-from-brief · AI 写脚本，photocraft 画

![有原图](preview-cover.jpg) ![纯脚本](preview-jazz.jpg)

（左：给一张初始图，AI 在图上排杂志封面；右：空白画布，3 轮脚本迭代出来的爵士海报。）

**没有固定模板。** openai 直接写一段 PhotoCraft 脚本——一个 JSON 步骤数组（渐变 / 形状 /
文字 / 调色），flow 把这串文本原样交给 `photocraft.command_batch` 执行，photocraft 按脚本
一步步画出来再导出 PNG。版式、配色、字号、坐标全在脚本里，改版式就是改提示词里的命令目录。

### 管线

```text
setup (turso: CREATE TABLE)
  └─ rounds (recursion / iterate，每轮一次)
       ask (openai.chat → 脚本 JSON 文本)
        ├─ 给了 base_image ─→ open (doc_open) → fit (等比放到高 1350) → pad (canvasSize 裁成 1080×1350)
        └─ 没给 ───────────→ blank (doc_new 1080×1350)
       → paint (command_batch ← 脚本字符串) → export (doc_export) → record (turso INSERT)
  └─ done
```

轮次可配：`rounds` 默认 2。**第一轮**写初稿；**第二轮起**把上一轮脚本塞回提示词，让模型逐条
自查（越界 / 文字被压 / 字号层级 / 配色太杂）再输出完整新版。每轮都覆盖同一个输出文件，
最后一轮就是成品；每一轮的脚本都留在 turso 里，随时能翻和复用。

### 输入

| 键 | 必填 | 缺省 | 说明 |
|---|---|---|---|
| `brief` | 是 | — | 画面描述，一句话即可 |
| `base_image` | 否 | — | 初始图，photocraft 读根（`read_root`）内的路径；给了就在图上改 |
| `output` | 否 | `poster.png` | photocraft 写根内的输出路径 |
| `style` | 否 | — | 风格提示，例如「极简、大字、留白多」 |
| `rounds` | 否 | `2` | 生成轮次，1–4（引擎侧还有 `max: 5` 兜底） |
| `session` | 否 | 同 `output` | 历史行归到这个会话名下 |

画布固定 1080×1350。给了 `base_image` 时先等比放到高 1350，再用 `image.canvasSize` 从中间
裁成 1080×1350——也就是 **cover**：长边被裁掉一点，不会变形、也不会留黑边。

### 输出

```json
{
  "image": "cover2.png",
  "session": "cover2.png",
  "rounds": 2,
  "base_image": "mountain.jpg",
  "history": "SELECT round, created_at, image, length(script) AS bytes FROM poster_rounds WHERE session='cover2.png' ORDER BY round;"
}
```

`history` 是现成的查询语句，直接丢给 `turso.sql` 就能看这个会话的每一轮。

### 脚本长什么样

模型实际生成的第一轮脚本（节选，图见左）：

```json
[
  {"id": "image.adjustments.brightnessContrast", "params": {"brightness": -12, "contrast": 8}},
  {"id": "shape.create", "params": {"kind": "rect", "rect": [80, 80, 920, 1350], "fill": null, "stroke": {"width": 2, "color": "#f8fafc"}}},
  {"id": "shape.create", "params": {"kind": "rect", "rect": [80, 880, 920, 390], "fill": [0.04, 0.05, 0.07, 0.55]}},
  {"id": "shape.create", "params": {"kind": "line", "from": [80, 860], "to": [300, 860], "fill": null, "stroke": {"width": 3, "color": "#f8fafc"}}},
  {"id": "type.create", "params": {"box": [110, 900, 860, 220], "text": "山间民宿的清晨", "size": 88, "color": "#f8fafc", "font": "Microsoft YaHei", "align": "left"}},
  {"id": "type.create", "params": {"box": [110, 1120, 860, 100], "text": "薄雾漫过屋檐，木头香还留在枕边", "size": 30, "color": "#e6e9ee", "font": "Microsoft YaHei", "align": "left"}}
]
```

可用的四类命令都写在工作流的系统提示词里（`flows/poster-from-brief.flow.json` 的
`rounds.body.nodes[ask].in.messages[0].content`）：`gradient.fill.create`、`shape.create`、
`type.create`、`image.adjustments.*`。要解锁别的引擎命令，改那段目录即可——
`photocraft.command_list` 里有 961 条。

### 会话历史（turso）

```sql
CREATE TABLE IF NOT EXISTS poster_rounds (
  session TEXT NOT NULL, round INTEGER NOT NULL, brief TEXT NOT NULL,
  script TEXT NOT NULL, image TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now')));
CREATE UNIQUE INDEX IF NOT EXISTS poster_rounds_key ON poster_rounds(session, round);
```

`session + round` 唯一，写入用 `INSERT OR REPLACE ... SELECT COALESCE(MAX(round),0)+1`，
所以重跑同一会话不会插重复行，轮次由 SQLite 自己算（flow 表达式没有数字转字符串，交给 SQL
反而干净）。脚本里的单引号在 flow 里用 `$join($split(x,"'"), "''")` 转义，不会被 JSON 文本
里的引号噎住。

```sh
# 看每一轮的索引（history 字段里就是这句）
curl -s -X POST http://127.0.0.1:8787/api/v1/call -H 'Content-Type: application/json' \
  -d '{"name":"turso.sql","arguments":{"sql":"SELECT session, round, length(script) AS bytes, created_at FROM poster_rounds ORDER BY session, round"}}'

# 取某一轮的完整脚本（单列是 JSON 文本，接口会解析成数组返回）
curl -s -X POST http://127.0.0.1:8787/api/v1/call -H 'Content-Type: application/json' \
  -d '{"name":"turso.sql","arguments":{"sql":"SELECT script FROM poster_rounds WHERE session='"'"'cover2.png'"'"' AND round=1"}}'
```

数据库文件默认在 `<data>/plugins/turso/data/main.db`。

### 装进去 / 跑起来

```sh
flow upsert flows/poster-from-brief.flow.json

flow run poster-from-brief \
  --binding openai.chat@0=openai \
  --binding photocraft.doc_open@0=photocraft \
  --binding photocraft.command_run@0=photocraft \
  --binding photocraft.doc_new@0=photocraft \
  --binding photocraft.command_batch@0=photocraft \
  --binding photocraft.doc_export@0=photocraft \
  --binding turso.sql@0=turso \
  --input '{"brief":"山间民宿的清晨，薄雾和木头香","style":"杂志封面、安静、大字","base_image":"mountain.jpg","rounds":2,"output":"cover.png"}'
```

前置条件：

- `photocraft` ≥ **0.1.5**：`command_batch` 收脚本字符串（`script` / `steps` 都行）；
- `photocraft` 服务在跑（`svc start photocraft`）——`doc_open` / `doc_new` / `doc_export`
  没有 hook，停着会报 `plugin photocraft is not running`；
- `turso` 服务在跑（`svc start turso`），缺省库 `main.db`；
- `openai` core 已配置（`api_key` / `base_url` / `default_model`）。

### 边界

- **一轮一次 LLM 调用**，脚本 1–2 KB，`max_tokens 1600`；轮次是重复调用，代价随 `rounds` 线性涨。
- **没有视觉反馈**：模型看不到渲染结果，第二轮的"改稿"是读自己的脚本做结构化自查。要真按图
  改，得换带视觉的模型并把 `render_preview` 的 blob 喂进消息里——现在这条路走不通（`openai.chat`
  只发文本，flow 也没有把 blob 塞进 messages 的算子）。
- **脚本只有 4 类命令**：故意收窄，模型不容易写出跑不通的步骤。要画得更花就扩目录，代价是出错率。
- **失败策略**：脚本 JSON 不合法 → `paint` 节点失败、run failed（一眼能看出来）；单条命令失败 →
  `stop_on_error: false`，后面继续画，只是少一笔。
- **同一会话重跑会覆盖历史**：`session + round` 唯一 + `INSERT OR REPLACE`，想保留旧版本就换
  `session`。
- **`base_image` 只认 photocraft 读根里的路径**，写根不授予读权限（插件本身的边界）。
- **导出是拍平的**：`doc_export` 压成一张图，PSD 图层不保留；要工程文件把 `export` 换成
  `doc_save` + `.pcraft`。

### 换成 MCP 出图

这条流里没有 mcp：留档交给 turso 了。要接外部图像生成 MCP server（nano-banana、fal、ComfyUI
之类）出底图，在 `paint` 之前插一个 `mcp.call` 节点，把结果 `doc_place` 成智能对象，再让 AI
脚本在上面加字——脚本目录和导出节点都不用动。
