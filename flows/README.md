# 跨插件工作流

本目录放**把多个插件串起来**的 `flow/2.0` 定义；单个插件自带的示例留在各自的
`plugins/<id>/examples/`。目前只有一条：

| 文件 | 串了谁 | 做什么 |
|---|---|---|
| `poster-from-brief.flow.json` | openai（core）+ photocraft + turso | 一句话 → AI 写动漫风脚本 → photocraft 画 → 每轮脚本存 turso |

## poster-from-brief · AI 写脚本，photocraft 画动漫图

![纯脚本](preview-anime.jpg) ![初始图](preview-cover.jpg)

（左：空白画布，AI 写脚本画的海边小镇黄昏；右：给一张初始图，AI 在图上排版。都是实跑结果。）

**没有模板，命令不设限。** openai 直接写一段 PhotoCraft 脚本——**一行一条引擎命令**：
渐变、形状、路径、文字、调色、滤镜都行。flow 把这段文本交给 `photocraft.command_batch`，
photocraft 按行执行再导出 PNG。风格默认是动漫/漫画（赛璐璐平涂、粗描边、渐变天空、剪影），
用 `style` 输入可以改口味。

### 管线

```text
setup (turso: CREATE TABLE)
catalog (photocraft.command_list → 961 条命令目录，拼成一段文本)
  └─ rounds (recursion / iterate，每轮一次)
       ask (openai.chat → 脚本)
         ├─ 给了 base_image → open → fit(等比放到高 1350) → pad(裁成 1080×1350，cover)
         └─ 没给           → blank(1080×1350 白底)
       → paint (command_batch ← 脚本) → audit (收集失败行) → export → record (turso INSERT)
  └─ done
  └─ 下一轮：脚本 + 失败原因一起回灌
```

### 脚本长什么样

模型实际写的（截取）：

```text
gradient.fill.create {"from":[0,0],"to":[1080,1350],"style":"linear","stops":[[0,"#1d4e8f"],[0.30,"#5aa7d8"],[0.58,"#a8dcef"],[0.80,"#e8f6f2"],[1,"#fff6d8"]]}
shape.create {"kind":"ellipse","rect":[520,110,560,430],"fill":"#ffffff"}
shape.create {"kind":"path","path":{"subpaths":[{"closed":true,"knots":[[0,830],[240,700],[520,790],[820,690],[1080,780],[1080,900],[0,900]]}]},"fill":"#7fb98f"}
type.create {"box":[60,1040,960,180],"text":"夏のバス停","size":120,"color":"#f4f1e6","font":"Microsoft YaHei","align":"left"}
```

- 一行一条命令，`#` 开头是注释；参数是紧凑的单行 JSON，可以省略。
- 整段 JSON 数组也收（`[{...}]` 或 `{"steps":[...]}`），两种格式一个解析器。
- **写坏不会毁掉整张图**：行式脚本按行独立解析，坏行变成结果里的失败项（`failed` 计数），
  下一轮的提示词里会带上「上一轮失败的步骤：…」，模型据此改。
- 命令目录是运行时从 `photocraft.command_list` 拉的（961 条 `id — 名称`），拼进用户消息，
  所以模型能用任何引擎命令；短参数样例只给了 6 类常见写法，防止它瞎猜。

### 输入

| 键 | 必填 | 缺省 | 说明 |
|---|---|---|---|
| `brief` | 是 | — | 画面描述，一句话即可 |
| `base_image` | 否 | — | 初始图，photocraft 读根（`read_root`）内的路径；给了就在图上改 |
| `output` | 否 | `poster.png` | photocraft 写根内的输出路径 |
| `style` | 否 | 动漫/赛璐璐 | 风格提示，例如「动漫夜间背景、冷色调」 |
| `rounds` | 否 | `2` | 生成轮次，1–4（引擎侧 `max: 5` 兜底） |
| `session` | 否 | 同 `output` | 历史行归到这个会话名下 |

画布固定 1080×1350。给了 `base_image` 时等比放到高 1350 再从中间裁成 1080×1350（cover，
不变形、不留黑边）；不给则是白底画布。

### 输出

```json
{
  "image": "anime12.png",
  "session": "anime12.png",
  "rounds": 2,
  "base_image": "",
  "history": "SELECT round, created_at, image, length(script) AS bytes FROM poster_rounds WHERE session='anime12.png' ORDER BY round;"
}
```

### 会话历史（turso）

```sql
CREATE TABLE IF NOT EXISTS poster_rounds (
  session TEXT NOT NULL, round INTEGER NOT NULL, brief TEXT NOT NULL,
  script TEXT NOT NULL, image TEXT NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now')));
CREATE UNIQUE INDEX IF NOT EXISTS poster_rounds_key ON poster_rounds(session, round);
```

`session + round` 唯一，写入走 `INSERT OR REPLACE ... SELECT COALESCE(MAX(round),0)+1`，
轮次由 SQLite 自己算。脚本里的单引号在 flow 里用 `$join($split(x,"'"), "''")` 转义。

```sh
# 每轮索引
curl -s -X POST http://127.0.0.1:8787/api/v1/call -H 'Content-Type: application/json' \
  -d '{"name":"turso.sql","arguments":{"sql":"SELECT session, round, length(script) AS bytes, created_at FROM poster_rounds ORDER BY session, round"}}'

# 某一轮的完整脚本（单列是 JSON 文本，接口会解析成数组返回）
curl -s -X POST http://127.0.0.1:8787/api/v1/call -H 'Content-Type: application/json' \
  -d '{"name":"turso.sql","arguments":{"sql":"SELECT script FROM poster_rounds WHERE session='"'"'anime12.png'"'"' AND round=2"}}'
```

数据库文件默认在 `<data>/plugins/turso/data/main.db`。

### 装进去 / 跑起来

```sh
flow upsert flows/poster-from-brief.flow.json

flow run poster-from-brief \
  --binding openai.chat@0=openai \
  --binding photocraft.command_list@0=photocraft \
  --binding photocraft.doc_open@0=photocraft \
  --binding photocraft.command_run@0=photocraft \
  --binding photocraft.doc_new@0=photocraft \
  --binding photocraft.command_batch@0=photocraft \
  --binding photocraft.doc_export@0=photocraft \
  --binding turso.sql@0=turso \
  --input '{"brief":"夏日午后的乡下巴士站，蝉鸣，积雨云","style":"动漫背景美术、清新","rounds":2,"output":"bus.png"}'
```

前置条件：

- `photocraft` ≥ **0.1.5**：`command_batch` 收脚本文本（数组 / JSON / 一行一条命令都行）；
- `photocraft` 服务在跑（`svc start photocraft`）——`doc_open` / `doc_new` / `doc_export`
  没有 hook，停着会报 `plugin photocraft is not running`；
- `turso` 服务在跑（`svc start turso`），缺省库 `main.db`；
- `openai` core 已配置（`api_key` / `base_url` / `default_model`）。

### 控制台「查看完整输入/输出」404

跑多轮时点「查看完整输入」会报 `HTTP 404` / `no such output blob`。原因是**宿主的轮次保留策略**：
`flow_retention_loop_items` 默认 `failed`——成功的轮次在轮次边界就把节点输出 blob 删了，
run 视图里只剩 500 字符的 preview，控制台的完整输入/输出按钮就去读一个已经不存在的 blob。

修法是让宿主保留每一轮的输出（`d:\svcd\config\svcd.conf`）：

```ini
# 每轮/每帧的输入输出保留下来，运行详情里才能看到完整输入/输出
flow_retention_loop_items = all
```

改完要**重启 daemon**（配置只读在启动时）。重启会停掉所有插件服务，记得把用到的再 `svc start`。
代价是每轮输入（约 46 KB）都留在 `<data>/run/flow/<run>/blobs/`，按 `flow_runs_max` 叠加磁盘占用；
不想留就改回 `failed`。

已经跑完、blob 被删掉的 run 找不回来——但**脚本还在 turso**（`poster_rounds`），那是更稳的留档。

### 已知坑

- **`transparency` 名字反直觉**：值是不透明度百分比，`0` = 全透明、`100` = 完全不透明。
  铺底渐变不要写 `transparency`，或者写 `[[0,100],[1,100]]`；写成 `[[0,0],[1,0]]` 整层会看不见
  （这个坑把早期几版都画成了白底）。
- **模型不一定听话**：偶尔会漏掉文字、标题贴边被裁、形状越界。提示词里写了硬规则，但
  没有视觉反馈，它看不到结果；多跑一轮或者把 `rounds` 加到 2–3 更稳。
- **人物特写很难看**：只有矢量图元，剪影/风景（天空、云、山、街道、电线杆）明显好于人物；
  提示词也引导它优先画风景。
- **一轮一次 LLM 调用**：`rounds` 线性涨成本；脚本 ~1–2 KB，用户消息里带 961 条命令目录
  （约 38 KB）。
- **导出是拍平的**：`doc_export` 压成一张图，PSD 图层不保留；要工程文件把 `export` 换成
  `doc_save` + `.pcraft`。

### 换成 MCP 出图

这条流里没有 mcp：留档交给 turso 了。要接外部图像生成 MCP server（nano-banana、fal、ComfyUI
之类）出底图，在 `paint` 之前插一个 `mcp.call` 节点，把结果 `doc_place` 成智能对象，再让 AI
脚本在上面加字——脚本目录和导出节点都不用动。
