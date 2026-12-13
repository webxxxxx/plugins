# photocraft · PhotoCraft 无头 MCP 桥

把 [PhotoCraft](https://github.com/storytold/photocraft)（Rust 写的开源 Photoshop 重实现）的
无头 MCP 会话包成 svcd 插件：文档打开/保存/导出、引擎命令、后台任务和预览都变成宿主能力，
flow 里可以像调普通能力一样调用。

插件本身是一个**桥**，不重实现图像引擎：它启动

```sh
photocraft-cli mcp --headless \
  --automation-read-root <read root> \
  --automation-read-root <read root> \
  --automation-write-root <write root>
```

然后通过子进程的 stdin/stdout 说 MCP（换行分隔的 JSON-RPC）。子进程的 stderr 直接继承，
所以 PhotoCraft 的警告（缺字体、内存上限、任务进度）会出现在插件日志里。

## 包内自带的两个东西

构建时 `scripts/prepare_payload.py` 会把下面两件放进 `payload/`，安装后不需要另装 PhotoCraft：

- `payload/bin/photocraft-cli[.exe]`：PhotoCraft v0.24.6 的 CLI；`cli_path` 留空时优先用它。
- `payload/web/`：WebASM 静态站（约 34 MB，`index.html` 在根）；插件入口直接打开它。

CLI 的查找顺序是：配置里的 `cli_path` → `PHOTOCRAFT_CLI` 环境变量 → **包内 CLI** → `PATH`
→ 各平台桌面安装目录。要覆盖版本或调试外部安装时，把 `cli_path` 指过去即可。

需要单独装 CLI 时（例如不想重新打包）：

```sh
cargo install --path apps/photocraft-cli --locked
photocraft-cli --version
```

`--headless` 与 `agent_folders` 需要 PhotoCraft v0.24.0+；包内固定 v0.24.6，`--check-config`
会跑一次 `--version` 确认。

## WebASM 直接入口

插件的 `ui.entry` 就是 WASM 站的 `index.html`：打开插件窗口直接进入 PhotoCraft，不再经过中间页。

WASM 站放在 `payload/web/` 根，而不是子目录，是因为宿主会给每个 HTML 注入
`<base href="/plugin-ui/<id>/<token>/">`；放在根上，`./app/...`、boot wasm 和 snippets 才会
解析到插件资源。放子目录会全部 404，表现为一直停在「Loading PhotoCraft…」。

WebASM 版在浏览器里完成打开/保存/导出，图片不上传；需要 WebGPU 或 WebGL2，
`localhost`/HTTPS 才有 WebGPU。

## 配置

活动配置是 `<插件安装目录>/config`，模板在 `package/config/config.json`：

```json
{
  "cli_path": "",
  "read_roots": [],
  "write_root": "",
  "timeout_ms": 60000,
  "gpu": "auto",
  "extra_args": [],
  "env": "{}"
}
```

| 键 | 规则 |
| --- | --- |
| `cli_path` | 空 = 优先用包内 CLI，再退回 `PATH`/桌面安装目录。非空时可以是绝对路径，也可以是 `PATH` 里的名字。 |
| `read_roots` | 有序的**已存在绝对目录**列表，每个对应一个 `--automation-read-root`。留空 = `<插件>/data/read`（首次启动创建）。 |
| `write_root` | **已存在的绝对目录**，保存/导出只能落在这里。留空 = `<插件>/data/write`（首次启动创建）。 |
| `timeout_ms` | 单次 MCP 调用上限，1..=300000，默认 60000。`call` 能力的 `timeout_ms` 可逐次覆盖。 |
| `gpu` | `auto`（不加参数）/ `on`（`--gpu`）/ `off`（`--no-gpu`）。 |
| `extra_args` | 追加到 `mcp --headless` 之后。不能放 `mcp`、`--headless`、`--bridge`、`--automation-*`、`--control*`，这些由插件管理。 |
| `env` | 字符串对象，或 JSON 对象字符串（表单按 text 编辑）；追加/覆盖子进程环境。 |

`--check-config`（宿主保存配置时调用）会做这些事，**不启动 MCP**：

- 解析配置、拒绝未知键和相对根目录；
- 找到 CLI；
- 跑 `photocraft-cli --version`，要求 ≥ 0.24.0。

根目录是不是已存在由 PhotoCraft 自己再校验一次：它启动时会 canonicalize 每个根，缺失、
不是目录、不是绝对路径都会启动失败，不会悄悄丢掉。

## 能力

所有能力都直接映射到 PhotoCraft 的 MCP 工具；参数名与 MCP schema 一致。

| 能力 | MCP 工具 | 说明 |
| --- | --- | --- |
| `tools` | `tools/list` | 列出当前工具清单（自动翻页）。 |
| `call` | 任意 | `{tool, arguments, timeout_ms?}`，给没有单独封装的新工具用。 |
| `command_list` | `command_list` | 发现命令、参数文档、当前是否可执行。 |
| `command_run` | `command_run` | 执行一个命令；`wait: false` 返回 job id。 |
| `command_batch` | `command_batch` | 顺序执行最多 256 步；`steps` 可以是数组，也可以是一段 JSON 脚本文本（或 `script`）；不是原子事务。 |
| `doc_new` | `doc_new` | 新建文档（默认 1920×1080 RGB 8-bit 白）。 |
| `doc_open` | `doc_open` | 从读根打开文件。 |
| `doc_inspect` | `doc_inspect` | 图层树、历史、选区、活动图层。 |
| `doc_save` | `doc_save` | 保存；省略 `path` 只适用于 PSD/PSB/`.pcraft` 原格式。 |
| `doc_export` | `doc_export` | 导出为另一种格式。 |
| `doc_close` | `doc_close` | 关闭文档。 |
| `doc_place` | `doc_place` | 把读根里的文件作为嵌入智能对象放入。 |
| `render_preview` | `render_preview` | 展平 PNG 预览，返回 `$blob`（见下）。 |
| `session_list` | `session_list` | 已打开文档和活动索引。 |
| `agent_folders` | `agent_folders` | 本次会话的读/写根。 |
| `jobs_list` | `jobs_list` | 后台任务进度。 |
| `jobs_cancel` | `jobs_cancel` | 取消一个或全部后台任务。 |

### 预览是 `$blob`，不是 data URL

`render_preview` 的 MCP 结果是一个 PNG 内容块。插件把它解码后写进宿主 temp 的 `incoming/`，
按 `$blobPath` 交回宿主物化——这样不受 1 MiB 控制帧限制，预览图也能被控制台的
`$blob` 查看器直接显示。超过 1 MiB 的 JSON 结果同样走 blob。

## 文件访问边界

- 读：`read_roots`，按顺序找；相对路径用正斜杠。只有“文件不存在”才尝试下一个根，
  权限、路径逃逸、解码错误会直接失败。
- 写：只有 `write_root`；`doc_save`/`doc_export`/多文件导出都只能落在这里。
- 写根不授予读权限，读根也不授予写权限。
- 插件不解析文档路径，只把根目录原样传给 CLI；真正的路径检查在 PhotoCraft 里。

这是有意的：一个 flow 能读的目录，应该在插件配置里写清楚，而不是让桥自己去推断。

## flow 示例

```text
doc_new {width: 1920, height: 1080, background: "#ffffff"}
  → command_batch {steps: [
      {id: "layer.new.layer", params: {name: "Ink"}},
      {id: "filter.blur.gaussianBlur", params: {radius: 4}}
    ]}
  → doc_export {path: "out/cover.png", format: "png"}
  → render_preview {max_side: 1600}
```

长任务（滤镜、Content-Aware Fill、Photomerge）用 `command_run {wait: false}` 拿 job id，
再 `jobs_list` / `jobs_cancel`；不要用一个大 `timeout_ms` 死等。

### 脚本字符串

`command_batch` 的 `steps` 除了数组，还接受**一段脚本文本**——`script` 是同义参数，
两者给一个即可：

```json
{"script": "```json\n[{\"id\":\"type.create\",\"params\":{\"text\":\"hi\"}}]\n```"}
```

插件会先剥掉 markdown 围栏、按 JSON 解析，再交给 PhotoCraft 执行；也接受
`{"steps": [...]}` / `{"commands": [...]}` / `{"actions": [...]}` 这层包装。解析在插件侧做，
所以模型写的脚本不合法时，报错是 `command_batch.script 不是合法 JSON：…`，而不是子进程的
`steps must be an array`。

更省事的写法是**一行一条命令**（模型更喜欢，也不容易把整段写坏）：

```json
{"script": "gradient.fill.create {\"from\":[0,0],\"to\":[1080,1350],\"stops\":[[0,\"#1b3a7a\"],[1,\"#ffe6b0\"]]}\ntype.create {\"box\":[80,900,900,200],\"text\":\"夏日\",\"size\":120,\"color\":\"#ffffff\",\"font\":\"Microsoft YaHei\"}"}
```

- 每行 `命令 id` + 可选的一行 JSON 参数；`#` / `//` 开头是注释，空行忽略。
- 按行独立解析：写坏的行被跳过，并在结果里追加一条 `{"ok":false,"error":"第 N 行..."}`，
  `failed` 计数一并加上——调用方（flow）可以拿这个去修下一轮。
- 只修两种最常见的手滑：**末尾多余逗号**、以及 **```json 围栏**；其它语法错误照旧报错。

这条是给「AI 直接写脚本」用的：模型只能返回字符串，flow 里没有 JSON.parse 算子，把解析放在
桥里，flow 就能一步 `command_batch {script: <模型输出>}` 把图渲出来。参考实现见仓库根
`flows/poster-from-brief.flow.json`。

顺带记一笔引擎的坑：`gradient.fill.create` 的 `transparency` 数值其实是**不透明度**百分比
（`0` 全透明、`100` 完全不透明），写反了整层会看不见。

## 构建与验收

```sh
cd plugins/photocraft
cargo test                     # 配置、MCP 握手/超时/图片 blob/check-config
plugin-tools build --platform x86_64-pc-windows-msvc
plugin-tools check dist/photocraft-0.1.2-x86_64-pc-windows-msvc.spk
```

`build.sh` 在编完桥之后调用 `scripts/prepare_payload.py`：按 `prebuild.json` 选当前平台的
PhotoCraft 包，校验 SHA-256，只把 CLI 和 WebASM 站放进 `package/payload/`。默认从 GitHub
release 下载：

```text
https://github.com/storytold/photocraft/releases/download/v0.24.6/<asset>
```

国内或 CI 想走七牛镜像，把目录指到 `prebuild/photocraft/<version>`：

```sh
PHOTOCRAFT_PREBUILD_BASE=https://<七牛域名>/prebuild/photocraft/0.24.6 \
  plugin-tools build --platform x86_64-pc-windows-msvc
```

- 需要 Python 3.8+；下载缓存在 `.cache/prebuild/`，重复构建不会重下。
- `PHOTOCRAFT_SKIP_PREBUILD=1` 只编桥、不打包 CLI/WebASM（开发用；入口页会提示缺 WebASM）。
- 交叉编仍复用 `tools/cross-env.sh`；`SVCD_DOCKER=1` 时 prepare 也在容器里跑，容器没有 Python
  就先在宿主准备好缓存，或设 `PHOTOCRAFT_SKIP_PREBUILD=1`。
- Windows 包约 178 MB（CLI 144 MB + WebASM 34 MB + 桥），Linux/macOS 相近；`.spk` 不压缩，
  安装前确认 `/data` 余量。

## 七牛镜像（可选）

`scripts/upload_prebuild.py` 把同一批包上传到 `prebuild/photocraft/<version>/`，并写
`SHA256SUMS` 与 `manifest.json`。仓库的 `photocraft prebuild mirror` workflow 用现有
`QINIU_*` secrets 做这件事，也可以本机跑：

```sh
QINIU_ACCESS_KEY=... QINIU_SECRET_KEY=... QINIU_BUCKET=... \
  python3 scripts/upload_prebuild.py --dir .cache/prebuild
```

镜像不是构建的硬依赖：`PHOTOCRAFT_PREBUILD_BASE` 没设时仍从官方 release 下载。

GitHub Actions 入口是 `photocraft prebuild mirror`（workflow_dispatch，默认 0.24.6 / v0.24.6）。
默认只传构建需要的四件（Windows x64、Linux x86_64、macOS CLI、web）；
`all=true` 时上传该 release 的全部资产（含安装器和 symbols，体积大、耗时久）。

## 一次性调用与 batch

包清单声明 `modes: ["service", "tool"]`：它仍是可以启停的服务，但下面这些能力额外声明了
`hook`，可以由一次短命进程（一次 `photocraft-cli mcp` 会话）作答：

| 能力 | 一次性调用 |
|---|---|
| `tools` / `call` / `command_list` / `command_run` / `command_batch` | 支持 |
| `batch` | 支持（推荐：一次进程跑多个能力） |
| `doc_*` / `session_list` / `jobs_*` / `render_preview` | 只走服务：它们依赖常驻会话或返回 `$blob` |

调用规则：

- **普通名字**（`photocraft.call`）：服务停着时走一次性 hook，跑着时走服务通道。停着的包也会
  在 `tools/list` 里列出这些有 hook 的能力。
- **严格一次性**（`photocraft.tool.call`）：服务不处于 `Stopped` 时拒绝执行，不会起第二个进程
  与运行中的服务抢数据。它不进 `tools/list`。
- **批量**：`photocraft.batch` 接受 `{"calls": [{"capability": "...", "arguments": {...}}]}`，
  最多 256 项；`continueOnError` 默认 `true`。所有项共用一个 PhotoCraft 会话，返回逐项
  `{ok, text|error}`。服务停着时 `photocraft.tool.batch` 是严格一次性版本。

工具型模式不需要启服务；控制台把这种包显示为「已启用 / 已禁用」，`svc.enable` / `svc.disable`
就是它的开关。

## flow 示例

服务模式和工具模式各有一份：前者要求 `photocraft` 正在运行，后者要求它已停止。
跨插件的完整例子在仓库根 `flows/poster-from-brief.flow.json`：openai 写文案 → photocraft
排版导出 → mcp 留档（见 `flows/README.md`）。

`examples/photocraft-text.flow.json` 是一份可直接 `flow upsert` 的 `flow/2.0` 定义：打开读根里的
图片，用 `command_run` 执行 `type.create` 加一层文字，再 `doc_export` 到写根。输入 `image`
（读根内相对路径）、`text` 和 `output`（写根内相对路径）；可选 `x`、`y`、`size`、`color`。
bindings 必须逐条给，不猜默认 provider：

```sh
flow upsert examples/photocraft-text.flow.json
flow run photocraft-text \
  --binding photocraft.doc_open@0=photocraft \
  --binding photocraft.command_run@0=photocraft \
  --binding photocraft.doc_export@0=photocraft \
  --input '{"image":"sample.png","text":"Hello PhotoCraft","output":"text-out.png"}'
```

### 工具模式（服务停着）

`doc_*` 没有 hook，不能拆成三个节点分别调用：每个节点都是一个新进程，打开的文档不跨进程
保留。工具模式用一条 `photocraft.batch@0` 把三步装进同一个一次性进程；服务停着时普通名字
走 hook：

```sh
svc stop photocraft
flow upsert examples/photocraft-tool-text.flow.json
flow run photocraft-tool-text \
  --binding photocraft.batch@0=photocraft \
  --input '{"image":"sample.png","text":"Tool Mode","output":"tool-out.png"}'
svc start photocraft   # 恢复服务模式；工具模式 flow 只应在停着时跑
```

`batch` 的逐项结果在 run 输出的 `results` 里；`continueOnError: false` 只停止后续步骤，
batch 本身仍返回逐项文本，所以节点绿色不代表三步都成功——看 `results[].ok`。

## 说明与限制

- **只做无头模式**。`ui_inspect` / `ui_screenshot` / `ui_pointer` 这些桥接模式工具不在能力表里；
  真要用可以走 `call`，但无头会话会拒绝它们。
- 插件进程是常驻的 MCP 客户端；子进程在**第一次能力调用时**启动，之后复用。读类能力在管道断开时
  会在新子进程上重试一次；写类能力不自动重试（命令可能已经执行），下一次调用再重启。超时一律
  不重试。
- 插件不开任何网络端口：MCP 走 stdio，和 PhotoCraft 的 `--headless` 一样。
- 包内自带 CLI 和 WebASM 站，安装体积约 178 MB；小 `/data` 的设备会装不下。
- `--check-config` 会跑一次 `--version` 子进程；如果 CLI 是一个会卡住的包装脚本，5 秒后判失败。
- 能力入参受宿主 1 MiB 控制帧限制；图片/PSD 这类大对象用读根里的文件路径，不要塞进 `params`。
- Linux 只发布 `x86_64-unknown-linux-gnu`：桥包本身能静态链接，但 PhotoCraft CLI 是 glibc
  构建，在 Alpine 这类纯 musl 宿主上跑不起来，所以不提供 musl 靶子的包；请用 glibc 发行版。
- MCP stdio 客户端改编自本仓库的 [`plugins/mcp`](../mcp)，按单服务器场景裁剪；改协议行为时
  两边要一起看。

## 许可

本插件（桥代码）Apache-2.0。PhotoCraft 是 MIT / Apache-2.0 双许可，包内的 CLI 与 WebASM 站
按同一许可分发；WebASM 站自带 LICENSE/NOTICE，归属说明见 `package/NOTICE-photocraft.md`。
