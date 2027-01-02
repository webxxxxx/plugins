# DeckCraft 插件术语表

本仓（以及它的 README / 验收记录 / 测试名）里反复出现的词，统一按下面的说法理解。

- **模板能力**：`webxui-app-runtime` 原样提供的三项 —— `ping` / `state` / `bootstrap`。插件不自造
  同名替代品，只把它们委托给 `Runtime`。
- **桥能力**：插件自己实现、把调用转给上游 MCP 会话的三项 —— `tools`（发现面）、`call`（通用透传）、
  `batch`（插件侧批量）。
- **薄封装**：与上游某个 MCP 工具**同名同参**的能力，参数就是那个工具的参数（不再套
  `{tool, arguments}`）。清单由无头实测裁定，当前 24 个。
- **窗口专属工具**：需要「打开的 DeckCraft 桌面窗口」才能工作的上游工具（实测为 `screenshot` 与
  `call_app`）。插件只做无头会话，所以它们不做薄封装，只能经 `call` 触达，报错原样透传。
- **无头会话（`headless`）**：插件进程内常驻的 `deckcraft-cli mcp --headless --automation-read-root …
  --automation-write-root …` 子进程会话（stdio JSON-RPC 2.0）。插件**只**做这种会话，不连桌面窗口，
  不读 `agents.json` / `agent-connection.json`，不用 `--connect`。
- **automation 根 / 读根 / 写根**：上游的 `--automation-read-root` 与 `--automation-write-root`。
  读根可以有多个（每个一个 flag），写根一个。**边界判定只在上游**；不给任何根 = 上游完全不限，
  所以插件必须显式传根。配置项里对应 `read_roots` 与 `write_root`。
- **`upstream-plus-resolve`**：操作员确认的分工 —— 插件不做越界判定，只把相对的 `path` 按根解成
  绝对路径（读类按第一个读根、写类按写根）；越界由上游拒绝，错误原样透传。
- **`headless-only`**：操作员确认的范围决定 —— 只支持无头会话，不支持驱动正在运行的桌面窗口。
- **`impl-volunteers`**：操作员确认的裁定方式 —— 薄封装清单由无头实测逐个决定，不预设。
- **`no-schema`**：操作员确认的配置口径 —— manifest 不声明 `config` / `configSchema` / `configCheck`
  （也不声明 `modes`），配置走插件配置副本 JSON。
- **prebuild**：上游 `v0.21.0` 的发布产物（WebASM 站 zip、三个平台的 CLI 归档、`SHA256SUMS.txt`）。
  本仓不 vendor 它们，只在 `prebuild.json` 里钉住名字与摘要。
- **镜像版本目录**：七牛上 `prebuild/deckcraft/<version>/` 这一层。**不可变**：`manifest.json` 已
  存在就非零退出、一个对象都不写。
- **摘要钉死**：`prebuild.json` 里的 `sha256`（必需）与 `size`（可选，由 `--pin` 实测回写）。
  任一不符即失败、不落位、不出包。
- **摊平（flatten）**：把 web zip 的顶层目录剥掉，让 `index.html` 落在 `package/payload/web` **根**。
  宿主注入 `<base href="/plugin-ui/<id>/<token>/">`，站放子目录会全部 404。
- **`ui.entry`**：manifest 里相对 `payload/web/` 的入口文件名（`index.html`，**不带前缀**）；
  `ui.type` 必须是 `web`（用 `static` 打包器能过但宿主不认）。
- **最小提示页**：`DECKCRAFT_SKIP_PREBUILD=1` 时写出的纯手写 `payload/web/index.html`，写明 WebASM
  站未包含、请构建 prebuild —— 只为让 `ui.entry` 不 404。
- **blob 交回（`$blobPath`）**：宿主只收 `<temp>/incoming/` 下的文件。图像内容块（PNG）与超过
  **900 KiB** 的 JSON 结果都写进 `<SVCD_TEMP_DIR>/incoming/` 再按 `$blobPath` 交回，避免撞 1 MiB
  的控制帧上限。
- **`recent`**：后端 `state` 里的一段数据 —— 最近文稿 `{path, opened_at, root}`，最多 20 条、按时间
  倒序、同 `path` + `root` 去重置顶；只存路径与时间，不存文稿内容。
- **`stateWarning`**：state 写失败时主能力返回体里带的一句警告 —— 主能力照常成功，只是 `recent`
  没更新。
- **只读重试语义**：会话报错或管道断时，`effect: read` 的调用在新子进程里重试**一次**；
  `effect: write` 的不自动重试（错误里说明「可能已执行」）；超时一律不重试。
- **drift 测试**：把 `package/manifest.json` 的 `capabilities`（名字集合、`effect`、`inputSchema`）与
  实现里的能力清单逐项对照的测试 —— 增删任一能力而不改 manifest 时它必须红。
- **假 CLI（`deckcraft-fake-cli`）**：`tests/fixtures/fake_cli.rs` 编出来的测试替身，用环境变量摆出
  握手失败、版本不匹配、崩溃、超时、非法 JSON、超大结果、图像内容块等行为，不联网、不依赖上游。
