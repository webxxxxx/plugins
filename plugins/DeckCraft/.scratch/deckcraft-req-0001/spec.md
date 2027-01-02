---
title: "DeckCraft"
status: open
labels: ["ready-for-agent"]
---

# DeckCraft

## 需求原始输入

- 工作台：project_id `proj-c3013f809f1d`（slug `deckcraft`），requirement_id `req-0001`，effort `deckcraft-req-0001`，工作区 `D:\learn\harmess_workspace\plugins\plugins\DeckCraft`。
- 项目形态：`self_hosted_ui: true`（自带 UI）、`backend: rust`、`frontend: svelte`、`headless: false`、`kind: complex`、`fast_mode: true`。`webxui/current.json` 的 `pages: []`（没有 WebXUI 管理的 Svelte 页面）；`.workbench` 无数据表与 flow。
- 附件：无（`attachments: []`，无附件路径可引用）。`blocked_by: []`。
- 需求正文（逐字保留，不改需求原文）：

> 把DeckCraft打包成标准的spk插件，提供全部的能力，方便agent调用，可以把prebuild包上传qiniu参考\skills\qiniu-prebuild，打包时从qiniu下载；把webasm做为ui入口,与WordCraft类似

- 需求里提到的 `\skills\qiniu-prebuild` 在插件工作区**之外**：实际位置是父仓库的 `D:\learn\harmess_workspace\plugins\skills\qiniu-prebuild`（已查阅其 `SKILL.md`：布局 `prebuild/<project>/<version>/<资产> + SHA256SUMS + manifest.json`，凭据只进环境变量/CI secrets，版本目录不可变，工具 `scripts/qiniu_prebuild.py` 只依赖 Python 3.8+ 标准库）。实施期按该 skill 的规范落地，不把内容写到本工作区之外的路径。

## 操作员已确认的范围决策（req-0001 提问轮，5 题全部按推荐项）

| 问题 | 结论 |
|---|---|
| 是否支持连正在运行的 DeckCraft 桌面窗口 | **只做无头**（`headless-only`）：插件自带的 `deckcraft-cli` 子进程 + 自己的 automation 读写根；不读 `agents.json` / `agent-connection.json`，不用 `--connect` |
| 窗口专属工具（`screenshot` / `call_app` / `pointer` / `select_tool` / `key` / `select` / `type_text`）是否做薄封装 | **按 headless 实测决定**（`impl-volunteers`）：实施期先跑一遍无头会话，能跑通的做同名薄封装；跑不通的只留 `call`，并在 README 写明原因与正确用法 |
| 出哪些平台的 .spk | **4 个**：`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`（不出 musl） |
| 文件读写边界由谁守 | **上游守 + 插件只解相对路径**（`upstream-plus-resolve`）：插件把根解成绝对路径并显式传给上游、把相对 `path` 按根解析；**不做插件侧越界判定**，上游错误原样透传 |
| 是否在 manifest 加 `config` / `configSchema` / `configCheck` | **不加**（`no-schema`）：配置走插件配置副本 JSON，与 WordCraft / GridCraft 最终形状一致 |

## 用户与场景

| 角色 | 场景 | 需要什么 |
|---|---|---|
| Agent（主要用户） | 被要求「做一份 N 页的周报演示稿」「把这个 pptx 里的标题都改成 XX」「导出成 PDF」 | 一组稳定、低门槛、带参数文档的能力：能先看有哪些工具和命令，能直接调常用动作，也能透传任意工具；不需要知道上游 CLI 的存在与旗标 |
| 人（浏览器用户） | 想手动打开 DeckCraft 编辑/演示稿件 | 在 svcd 控制台点开插件就进入 DeckCraft 的 WebASM 版编辑器，不装任何桌面应用、不装 Node |
| 维护者 | 发版、换上游版本、排查「插件能力报错」 | 构建可复现（摘要钉死、走七牛镜像、失败不静默）、错误可读、manifest 与实现不漂移 |

典型端到端场景（验收时会逐条走）：agent 先 `tools` 看面上有什么 → `new_presentation` 建稿 → `add_slide` 加页 → `add_text_box` / `set_text` 写内容 → `insert_table` / `insert_chart` 加元素 → `save_presentation` 存进写根 → `export` 出 PDF/PNG → 再 `open_presentation` 重新打开核对 → `inspect_document` 校验结构；浏览器侧另由人打开 WebASM 站编辑同一个目录下的稿件（两条路径互不打通，只共享配置里的读写根约定）。

## 范围

把 DeckCraft 作为标准 spk 插件（id `deckcraft`，版本 `0.1.0`）交付，三块：agent 能力面（Rust 桥）、浏览器入口（自带 UI = 上游 WebASM 站）、prebuild 七牛镜像与打包流程。

### 1. 插件形态与后端接口（Rust）

- 工程遵循标准 spk 架构约束：`src/` 只放 Rust 后端（入口 `src/main.rs`）；`Cargo.toml` 以 git 依赖引用 `svcd-plugin` 与 `webxui-app-runtime`；`package/manifest.json` 的 `capabilities` 与实现逐项一致（drift 测试盯着）；业务持久化走后端 `state` 能力，不使用全局状态桥；自定义能力在 `src/main.rs` 包装 Runtime 的 `Plugin` 实现。
- 通用能力 `ping` / `state` / `bootstrap` 原样保留（由 `webxui-app-runtime` 提供，`state` 支持 `load/save/delete/get/set/patch`，状态落在插件 data 的 `state/state.json`；`bootstrap` 在安装 hook 中排队调用 `turso.migrate`，本项目不建表、不新增迁移）。
- **能力面**（模板 3 + 桥 3 + 与上游同名的薄封装；薄封装集合由 headless 实测决定，实测全部可用的上限是 **32 项**）：
  - 模板能力 3 项：`ping`（read）、`state`（write）、`bootstrap`（write）。
  - 桥能力 3 项：`tools`（read，返回上游 `tools/list`：名称 / 描述 / inputSchema）、`call`（write，通用透传 `{tool, arguments?, timeout_ms?}` → 上游 `tools/call`，上游自己的 `batch` 走这里）、`batch`（write，一次会话内按顺序串行转发最多 256 步，逐项返回 `{index, tool, ok, result|error}`，**非原子**，`continueOnError` 默认 `true`，超过 256 项直接报错不静默截断）。
  - 薄封装候选 26 项（参数就是上游同名工具的参数，不再套 `{tool, arguments}`）：`list_commands`、`run_command`、`new_presentation`、`open_presentation`、`save_presentation`、`export`、`inspect_document`、`inspect_slide`、`list_presentations`、`render_slide`、`add_slide`、`go_to_slide`、`add_shape`、`add_text_box`、`set_text`、`insert_picture`、`insert_table`、`insert_chart`、`select`、`pointer`、`select_tool`、`key`、`type_text`、`screenshot`、`call_app`、`agent_folders`。（上游第 27 个工具 `batch` 与插件侧 `batch` 同名，**不**做薄封装，只能经 `call` 调用——与 WordCraft 处理同名 `batch` 的先例一致。）
  - **headless 实测是薄封装清单的唯一裁判**（操作员授权）：实施期先接通无头会话，逐个调用候选工具并记录结果。跑通的进 manifest 薄封装；跑不通的（预期是 `screenshot`、`call_app` 这类 docs 明写需要 open window 的）不做包装，保留经 `call` 的可达性（`call` 报什么就透传什么），并在 README 的能力表逐项标注「需要桌面窗口，无头不可用」及替代路径（例如用 `render_slide` 出图、用 `export` 出 PDF/PNG）。实测结论与工具清单写进验收记录。
  - `effect` 逐个标注：`tools` / `list_commands` / `inspect_document` / `inspect_slide` / `list_presentations` / `render_slide` / `screenshot` / `agent_folders` 为 `read`；`state` / `bootstrap` 按模板原样；其余（含 `call` / `batch` 与所有写类薄封装）为 `write`。
  - `inputSchema`：每个薄封装按上游实际 schema 写静态镜像进 manifest（agent 不用先调 `tools` 就能知道参数），运行期仍以 `tools` 的返回为准；上游 `run_command` 的 `params` 结构由 `list_commands` / `deckcraft-cli describe <COMMAND>` 的文档说明。
  - 不暴露 CLI 子命令面（`commands` / `describe` / `run` / `render` 都被 MCP 覆盖）：避免两条入口行为漂移。
- **上游会话**：插件进程内常驻一个 `deckcraft-cli mcp --headless --automation-read-root <dir>… --automation-write-root <dir>` 子进程（stdio JSON-RPC；每个读根一个 `--automation-read-root`，写根一个 `--automation-write-root`）。`--headless` 必须显式给（不给时上游会尝试连正在运行的桌面窗口，而本插件不连窗口——操作员已确认 `headless-only`）；`--connect` 及根旗标互斥，禁用。启动先做 MCP `initialize` 握手；协议版本以实测为准（实施期核对，不臆造）。会话报错/管道断即重启；**只读调用**在新子进程重试一次，**写类调用不自动重试**（可能已执行，错误里提示"可能已执行，先查文稿状态再决定是否重试"），超时一律不重试。插件收到宿主 stop/退出信号时必须终止子进程（含所有平台），不留孤儿 `deckcraft-cli`；被杀会话下次调用重新拉起。
- **大结果与 blob**：`render_slide` / `screenshot` 返回的图像内容块解码成 PNG 后写宿主 temp（`SVCD_TEMP_DIR`）的 `incoming/`，按 `$blobPath` 交回（不撞 1 MiB 控制帧）；超过内联上限（900 KiB）的 JSON 结果同样改写成 `<temp>/incoming/<tool>-result.json` 并用 `$blobPath` 交回。
- **state 用途**：`open_presentation` / `save_presentation` / `new_presentation` 成功后把「最近文稿」记进后端 `state` 的 `recent`：`{path, opened_at, root}`，最多 20 条、按时间倒序、同 `path` + `root` 去重置顶；只存路径与时间，不存文稿内容。`state` 写失败只打日志并在返回体里带 `stateWarning`，主能力照常成功。`state.json` 缺失或损坏时读作空列表并重建，条目字段缺失则跳过该条。

### 2. 前端页面 / 交互（浏览器入口）

- UI 就是上游 WebASM 静态站（`deckcraft-web-0.21.0.zip`）：构建期**摊平**到 `package/payload/web` **根**（剥掉 zip 的顶层目录），`package/manifest.json` 写 `ui = {"type": "web", "entry": "index.html"}`。
  - `entry` 必须相对 `payload/web/` 且不带前缀（写 `payload/web/index.html` 会被宿主再拼一次）；`type` 必须是 `web`，不能用 `static`（打包器能过但宿主不认，装好就没有可点的界面——GridCraft 0.1.0 的 bug 11）。
  - 摊平的原因：宿主打开插件界面时给每个 HTML 注入 `<base href="/plugin-ui/<id>/<token>/">`，站放子目录会全部 404。
  - 摊平时核对 `index.html` 的资源引用：发现根绝对路径（`/x.js` 之类）就改写成相对路径并记进构建日志；实施期核对上游 v0.21.0 实际是否全为相对路径，并把逐条请求结果写进验收记录。
- 入口自查（验收）：装好的插件点开后**直接进入 DeckCraft WebASM 编辑器**（不是中间页、不是空白页）；打开时逐一核对网络请求，静态资源无 404（含注入 `<base href>` 之后）。
- 缺 WebASM 树时（`DECKCRAFT_SKIP_PREBUILD=1` 的开发构建，或 prebuild 未取到）仍必须有一个可打开的入口：由 `scripts/prepare_payload.py` 写出最小静态 `package/payload/web/index.html` 提示页（纯手写 HTML，不引入 Svelte / CSS 框架 / 新依赖），写明"WebASM 站未包含，请构建 prebuild"，保证 `ui.entry` 不 404。
- 不做业务页面：不建 `webxui/pages/*.svelte`、不做 Svelte 控制台、不跑 Vite；WebASM 站是浏览器内纯前端（打开/保存本地文件），与 agent 的无头 CLI 会话**互不打通**（不共享进程、不做控制端口桥接），只共享同一份配置里的读写根约定。
- `webxui/` 工程保留现状（模板自带），不偏离标准工程目录。

### 3. 配置与文件边界

- 配置键（从插件配置副本 JSON 读，同 WordCraft；键名与语义逐条对齐）。**manifest 不声明 `config` / `configSchema` / `configCheck`**（操作员已确认，与 WordCraft / GridCraft 最终形状一致）：

| 键 | 默认 | 说明 |
|---|---|---|
| `cli_path` | 空 | 空 = 优先包内 `payload/bin/deckcraft-cli(.exe)`，再退回 `PATH`；显式填写必须是可执行文件，无效即报错不回落 |
| `read_roots` | `<插件>/data/read` | 读根数组（有序、已存在的**绝对**目录）；留空用默认目录（首次启动创建） |
| `write_root` | `<插件>/data/write` | 写根（已存在的**绝对**目录）；留空用默认目录（首次启动创建） |
| `timeout_ms` | `60000` | 单次上游调用的超时，`1..300000` |
| `extra_args` | `[]` | 追加给 `deckcraft-cli mcp` 的参数 |
| `env` | `{}` | 传给子进程的环境变量 |

- 配置里写相对路径、或不存在的绝对路径（`read_roots` / `write_root`）即报错（错误点出配置键），**不自动创建外部目录**；`timeout_ms` 越界、`extra_args` 不是字符串数组、`env` 不是对象、类型不对，都返回点出配置键的可读错误；配置非法时插件仍能应答 `ping`。
- **文件边界的分工（操作员确认 `upstream-plus-resolve`）**：
  - 边界判定**只在上游**：插件把配置的根解成绝对路径后显式传给上游（多读根重复 flag，写根一个 flag），**不做插件侧越界判定**；越界由上游拒绝，错误原样透传（形如 `automation path rejected: outside the write root <root>: <path>`、`automation filesystem access is not granted: write authority is absent: <path>`）。
  - 插件只负责**路径解析**：请求里相对的 `path` 参数按对应根（读类按第一个读根、写类按写根）解成绝对路径后再发给上游，使结果不依赖子进程工作目录。
  - 上游的根旗标约束（v0.21.0 docs 硬事实，实施期必须照做）：根必须是**已存在**的目录，缺一个会话就起不来；读权与写权互相独立（只给读根 = 一点都不能写）；**不给任何根 = 完全不受限**，所以插件**必须**显式传根。
  - 系统字体扫描与 app 自己的恢复目录是上游固定路径，不受根约束（记录在案，不算缺陷）；`inspect_document` / `inspect_slide` 等不带路径的命令读的是打开中的文稿，根约束不覆盖它们（上游明确说明）。
- 缺 `cli_path` / 包内 CLI 缺失时：插件照常启动、WebASM 站照常可用，MCP 类能力返回明确错误（列出查找过的候选路径与配置提示），不静默失败。

### 4. prebuild 七牛镜像与打包流程

- 仓库**不 vendor** 上游产物；`.gitignore` 必须补 `package/payload/web/` 与 `.cache/`（现只忽略 `package/payload/bin/`），另补 `__pycache__/`（脚本单测字节码，照 WordCraft）。
- 仓库根 `prebuild.json` 钉死 v0.21.0 的资产清单（`name` / `sha256` / 可选 `size`），摘要来自 release 资产页（`SHA256SUMS.txt` 自身的摘要也钉进去，这样没下载过资产也能先把摘要钉对）；`scripts/prepare_payload.py --pin` 补全 `size`。已核实的摘要：
  - `deckcraft-0.21.0-windows-x64-portable.zip` → `9944088af847e7a94fba365bc5665849037db074f34556d161e3612ceb1a1661`（131 MB）
  - `deckcraft-0.21.0-linux-x86_64.tar.gz` → `d2a1687892d614aa22e727b9b90d459ce563fc2709c7a3f47462cf70e164a65e`（131 MB）
  - `deckcraft-cli-0.21.0-macos-universal.zip` → `a757ee8e2c6abbe29ceff53d4b2945511dd8a2bb27c3772d4602fab63fb082a3`（93.7 MB）
  - `deckcraft-web-0.21.0.zip` → `d23f0dc62b087b09fbed2c8cecd2428117efda5f81abfc7efac32fb8e168ef62`（25.1 MB）
  - `SHA256SUMS.txt` → `6e0088a2005db2dd2f00e949de6aa89651b433e1a4901b32e6e00ac934fe9788`
- **平台 4 个（已确认）**：`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`（macOS 两个平台共用一份 universal CLI zip）。
- 落位映射：`package/payload/web/` ← web zip 摊平；`package/payload/bin/deckcraft-cli(.exe)` ← Windows 取 portable zip、Linux 取 tar.gz、macOS 取 CLI-only zip（**确切成员名实施期按归档枚举**，不靠猜）。插件后端二进制是 `payload/bin/deckcraft(.exe)`（`exec.path = payload/bin/deckcraft`，由 `build.json` 的 `artifact: out/{name}` 产出）；`prepare_payload.py` 的清空与落位只涉上游资产，**不得删掉插件后端二进制**。
- 下载源：缓存 `.cache/prebuild/v0.21.0/<asset>` 命中即用 → 七牛镜像 `$DECKCRAFT_PREBUILD_BASE/prebuild/deckcraft/v0.21.0/<asset>` → 缺失时**显式**回退上游 GitHub release 并在日志打印回退（不让构建静默拿到错误版本）。sha256 与 size 都要校，不符即失败、不出包。域名只经 `DECKCRAFT_PREBUILD_BASE` / `--domain` 提供，不进仓库；凭据只进宿主 `secret` 组 `qiniu` 注入的进程环境或 CI secrets。
- 构建顺序（`build.sh` 必须改，允许修改）：`scripts/prepare_payload.py` → 前端步骤（无 `webxui/pages/*.svelte` 时只跳过 Vite，**不得 `rm -rf package/payload/web`**、不得覆写已摊平的树；`WEBXUI_NO_WEB_UI=1` / headless 判定保留）→ `cargo build --release --target <platform>` → 拷产物到 `out/`。`build.json` 保持不变（`sh build.sh {name} {version} {platform}`），运行时不依赖 Node/pnpm。`DECKCRAFT_SKIP_PREBUILD=1` 只编 Rust 桥 + 写出最小提示页。
- 镜像上传：`scripts/qiniu_prebuild.py`（照 `skills/qiniu-prebuild` 的通用工具，一个副本，只依赖 Python 3.8+ 标准库）+ `scripts/prebuild_mirror.py`（`manifest` / `plan` / `local` / `upload` / `verify` 五个子命令，形状照 WordCraft）：目标 `prebuild/deckcraft/v0.21.0/{<资产>, SHA256SUMS, manifest.json}`；**版本目录不可变**（`manifest.json` 已存在就非零退出、一个对象都不写）；`--dry-run` / `--out-dir` 不需要凭据与 SDK、不联网；上传后逐对象回读比 `size` + `sha256`，并核对 `manifest.json` / `SHA256SUMS` 的 `version` / `prefix` / `files` 集合与本地 manifest 完全一致。
- GitHub workflow（`<plugin>/.github/workflows/`）：dry-run 任务 + 上传任务；**没配 `QINIU_*` secrets 时上传任务明确跳过并打印缺哪个，不算失败**（dry-run 照跑）。
- 许可与归属：随包 `package/NOTICE-deckcraft.md`（MIT OR Apache-2.0 归属与商标说明）；从上游取 app 图标放 `payload/icons` 并在 manifest 声明 `icons`（取不到就省略 `icons` 字段，不编造）。

### 5. 异常处理清单

每条都返回可读错误（说明哪一层出的问题、涉及的路径/能力名、下一步怎么配），不静默失败、不 panic：

| 场景 | 期望行为 |
|---|---|
| 路径越出读/写根 | 上游拒绝的错误原样透传（附当前根列表由上游给出） |
| 显式根不存在 / 是相对路径 | 能力调用报错并指出该配置键（`read_roots` / `write_root`）；留空用默认目录（首次启动创建） |
| 包内 CLI 缺失 / `cli_path` 无效 | 插件照常启动、WebASM 可用；MCP 类能力报错并给出查找过的候选路径 |
| MCP 握手（initialize）失败或版本不匹配 | 会话置未就绪，报错含握手阶段与上游 stderr 摘要 |
| 子进程崩溃 / 管道断 | 会话重启；只读调用重试一次，写类不重试并提示"可能已执行" |
| 调用超时 | 报错含 `timeout_ms` 与能力名，不重试 |
| `call` 传未知工具名 | 交叉校验 `tools`，报错并列出近似候选 |
| 上游返回非法 JSON / 超大结果 | 非法 JSON 报错并附截断原文；>900 KiB 的 JSON 走 blob，不影响调用 |
| 薄封装参数不在上游 schema 里 | 上游拒绝的错误原样透传（形如 `insert_chart: unknown argument "data" (expected: …)`） |
| 调用了无头不可用的窗口专属工具 | 上游的报错原样透传，并（在 README 与该能力说明里）指出需要桌面窗口与替代路径（`render_slide` / `export`） |
| `render_slide` / `screenshot` 图像解码失败或 temp 不可写 | 报错含写入目录与失败原因 |
| `batch` 部分失败 | 逐项返回并标出失败项序号/能力/错误；`continueOnError=false` 时短路并回填 `stoppedAt` |
| `state.json` 损坏 / `state` 写失败 | 读作空列表并重建；写失败只在返回体带 `stateWarning`，不阻塞主能力 |
| 插件停止 | 终止 MCP 子进程；被杀会话下次调用重新拉起 |
| 上游资产摘要不符 / 镜像缺失 | 构建失败并列出不符项；镜像缺失时显式回退并在日志打印 |

### 6. 文档

- 重写 `README.md`（能力表含「哪些工具无头不可用」的标注、配置、文件边界分工、WebASM 入口与 `payload/web`、构建与七牛镜像、许可与体积说明、测试命令）、`changelog.json` 加 0.1.0 条目、仓库内 `GLOSSARY.md`、一条 ADR（为什么 WebASM 站占 `payload/web` 根、自带 UI 模式下为什么跳过 Vite 构建但不删 `payload/web`、为什么只做无头会话且边界交给上游 automation 根）。
- 插件版本保持 `0.1.0`（manifest 与 `Cargo.toml` 一致）。

### 7. 与先例对齐的实现细节（G1 前复核补充）

- `prebuild.json` 顶层形状照 WordCraft（`plugins/WordCraft/prebuild.json`）：`version`（`v0.21.0`）、`release_base`（上游 release 下载基址）、`sums_asset`（`SHA256SUMS.txt`）、`sums_sha256`、`cli[]`（每项 `name` / `platforms` / `sha256` / `size`；macOS 一份 universal zip 的 `platforms` 同时列 `x86_64-apple-darwin` 与 `aarch64-apple-darwin`）、`web`（`name` / `sha256` / `size`）。`size` 先缺省，由 `--pin` 实测回写。
- `scripts/prepare_payload.py` 参数照 WordCraft：`--root` / `--platform` / `--prebuild` / `--pin`；`--pin` 逐资产核对上游 `SHA256SUMS.txt` 与实测 `size` 后回写 `prebuild.json`（核对不过不写、不构建）。环境变量 `DECKCRAFT_PREBUILD_BASE` / `DECKCRAFT_SKIP_PREBUILD`。
- `scripts/prebuild_mirror.py` 子命令照 WordCraft 的 5 个模式：`manifest`（打印派生上传清单，可 `--out` 落盘）、`plan`（取回 + 校验 + dry-run，无凭据）、`local`（写出本地镜像布局到 `--out-dir`）、`upload`（版本目录已存在即非零退出；上传后逐对象回读校 `size` + `sha256` 并核对 `manifest.json` / `SHA256SUMS` 的 `version` / `prefix` / `files`）、`verify`（只回读校验）。
- 插件元数据沿用本项目模板现值：`protocol: 3`、`schema: 1`、`minSvcd: 0.2.13`、`exec = {"path": "payload/bin/deckcraft", "ready": "notify"}`；**不要照抄 WordCraft 的 `protocol: 1`**（会倒退）。
- `.plugin.json` 的 `platforms` 从模板的 7 个三元组收缩为已确认的 4 个（删 `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf`），避免构建器/CI 尝试没有上游产物的平台。
- 上传凭据是操作员侧依赖：域名给 `DECKCRAFT_PREBUILD_BASE` / `--domain`，密钥给宿主 `secret` 组 `qiniu` 或 CI secrets；凭据未就位时只跑离线子命令（`manifest` / `plan` / `local` / `verify`），不影响构建与 .spk 验收。
- 本轮复核证据（工作区现状、上游 v0.21.0 资产页 5 个摘要、WordCraft 先例、`skills/qiniu-prebuild` 硬约束）逐条记在 map 的「复核记录（G1 前，本轮）」一节，未发现与本文冲突之处。

## 明确不做 / 不得要求

- **不要求 Svelte 页面、默认首页、PageCodec 组件、原型 / G2 快照或页面编辑器可编辑性**；不得因为 `webxui/pages/` 为空把页面/原型记成缺失项或阻塞流程。
- 不引入新的 Svelte / CSS 框架与新依赖，不做全局状态桥，不偏离标准 spk 工程（`src/` 只放 Rust 后端）。
- **不得删掉自带 UI 交付与打包验收**：`package/payload/web/index.html` 与 manifest 的 `ui.entry` 是验收对象。
- **不连桌面窗口**（操作员确认 `headless-only`）：不读 `agents.json` / `agent-connection.json`、不用 `--connect`、不做回环控制端口 / 远程 MCP / 非 stdio 传输；不要求用户安装桌面版。
- **不做插件侧越界判定**（操作员确认 `upstream-plus-resolve`）：不重复实现上游已有的路径根校验，只解相对路径。
- **不加 manifest 配置表单**（操作员确认 `no-schema`）：不声明 `config` / `configSchema` / `configCheck`；不声明 `modes`（默认 `["service"]`）。
- 不打包桌面 GUI 安装包（msi / dmg / AppImage / deb / rpm / flatpak / pkg.tar.zst / freebsd pkg）；不出 musl 平台 .spk；不做 macOS 公证/签名；不做上游版本自动跟随 / 自动更新。
- 不建 `webxui/pages`、不做 Svelte 控制台、不做 WebASM 与 `state` 的桥接。

## 验收标准

1. **能力完整性**：`tools` 返回上游 27 个工具；经 headless 实测成立的薄封装逐个可调（上限 26 个，实测结论与清单写进验收记录与 README）；`call` 能透传任意工具（含上游自己的 `batch` 与无头不可用的窗口专属工具）；插件侧 `batch` 能在一个会话里串行执行多步并逐项返回（含 `continueOnError=false` 短路与 >256 项报错）；模板 `ping` / `state` / `bootstrap` 仍可用；manifest 的 `capabilities` 与实现逐项一致（drift 测试）。
2. **行为正确**：读写根内能跑通端到端（`new_presentation` → `add_slide` → `add_text_box` / `set_text` → `insert_table` / `insert_chart` → `save_presentation` → `export` PDF/PNG → `open_presentation` → `inspect_document`）；越界路径被上游拒绝且错误可读；读根外的写请求不会落盘；相对 `path` 参数被解成绝对路径后生效（不依赖子进程 cwd）；`state` 的 `recent` 在上述调用后更新且不超过 20 条、去重置顶生效。
3. **错误语义**：第 5 节清单逐条可复现——越界、不存在的根 / 相对路径、缺失包内 CLI、握手失败、子进程崩溃、超时、未知工具名、窗口专属工具、破坏的 `state.json`，都返回可读错误；写类调用不自动重试、只读调用在新子进程重试一次；插件停止后无残留 `deckcraft-cli` 进程。
4. **screenshot / render_slide / 大结果**：图像与 >900 KiB 的 JSON 走 `$blobPath`，宿主可展示（不撞 1 MiB 控制帧限制）。
5. **自带 UI 入口**：manifest 有 `ui` 且 `ui.entry == "index.html"`、`ui.type == "web"`；`package/payload/web/index.html` 位于 `payload/web` 根（不在子目录）；装好的插件打开后**直接进 DeckCraft WebASM 编辑器**；注入 `<base href>` 后逐一核对静态资源请求无 404；`DECKCRAFT_SKIP_PREBUILD=1` 下 `ui.entry` 仍可打开并显示最小提示页。
6. **构建脚本回归**：在没有 `webxui/pages/*.svelte` 的前提下跑一遍 `build.sh`，`package/payload/web/index.html` 与摊平后的资源仍在（未被执行 `rm -rf`），`payload/bin/deckcraft(.exe)`（插件后端）与 `payload/bin/deckcraft-cli(.exe)`（上游 CLI）共存且互不覆盖；构建顺序为 `prepare_payload.py` → 跳过 Vite → `cargo build`；`build.json` 未改。
7. **配置与 Rust 侧测试**（`cargo test` / `cargo build`）：配置解析、非法根拒绝、`timeout_ms` 越界、`cli_path` 查找、相对路径按根解析、能力清单与 manifest 一致（drift）、MCP 会话生命周期与只读重试语义、state/recent 语义、blob 写出。
8. **python 侧**（`python -m unittest discover -s scripts/tests -p "test_*.py"`，不联网、不需凭据）：`prepare_payload.py` 单测（成员提取、摊平、根绝对引用改写、sha256/size 校验、缓存命中、清空只限上游资产、`--pin`）；`prebuild_mirror.py` 单测（版本目录不可变、回读逐对象校验）；`qiniu_prebuild.py --dry-run` 与 `--out-dir` 本地落盘自检可跑。
9. **真装箱（spk）**：`plugin-tools build` + `check` 出一个平台 `.spk`（4 个平台的三元组都要能构建）；`.spk` 内含 `payload/web/index.html` 与整棵 WebASM 资源、`payload/bin/deckcraft-cli(.exe)`、`payload/bin/deckcraft(.exe)`、`package/manifest.json`（`ui` + capabilities）与 `package/NOTICE-deckcraft.md`；`.spk` 里没有 `src/`、`target/`、`out/`、`.cache/`、`webxui/`、`node_modules/`、`.gitkeep` 之类多余文件。
10. **未确认摘要不写入**：任一资产 sha256/size 核对不过，则不写 `prebuild.json`、不构建，不以未校验的字节出包；上游 release 页没给出确切字节数时不猜测、由 `--pin` 实测补全。
11. **发布**：开发期用 `cargo test` / `cargo build` 验证，发布走 `webxui.publish_workspace`；发布产物即第 9 条的 payload + manifest，且不带任何 Svelte 页面产物。

## 待实施期补齐的事实（不得在实现里臆造）

- 四个资产的**精确字节数**：release 资产页只给四舍五入的 MB 数，实施期用 `--pin` 实测补进 `prebuild.json`（sha256 已从资产页取得）。
- Windows portable zip / Linux tar.gz 里 CLI 的**确切成员路径名**（是根上 `deckcraft-cli(.exe)` 还是子目录下），实施期按归档目录枚举。
- 上游 web zip 的**顶层目录名**与 `index.html` 的资源引用是否全为相对路径（摊平时核对）。
- 上游 MCP 的**协议版本字符串**与各工具的**实际参数 schema**（以 `tools` 输出与 `deckcraft-cli describe <COMMAND>` 为准，再写进 manifest 静态镜像）。
- **headless 实测结论**：窗口专属工具（`screenshot` / `call_app` / `pointer` / `select_tool` / `key` / `select` / `type_text`）在无头会话下能否使用（实际报错文本）——决定它们进薄封装清单还是只留 `call`，是操作员授权由实测裁定的事项。
- 真上传七牛所需的桶/前缀与凭据（操作员侧宿主 `secret` 组 `qiniu` 或 CI secrets）；凭据到位前只跑离线子命令。

## Comments

### comment 1
<!-- deck:at_ms=1798860560962 -->

按操作员回答修订（5 题全部按推荐项）：

1. **window-connection = headless-only**：§1 明确 `--headless` 是唯一形态（不给时上游会尝试连桌面窗口）；「明确不做」新增「不连桌面窗口」；ADR 需记录该决策。
2. **window-only-tools = impl-volunteers**：薄封装由「26 个固定清单」改为「候选 26 项，headless 实测裁定」。跑通的进 manifest；跑不通的（预期 `screenshot` / `call_app`）不做包装、保留经 `call` 可达，README 能力表逐项标注「需要桌面窗口、无头不可用」+ 替代路径（`render_slide` / `export`）。能力总数由实测决定，上限 32 项。异常表新增「调用了无头不可用的窗口专属工具」一行；验收 1 与「待补齐事实」同步改写。
3. **platform-matrix = four**：§4 明确 4 个三元组（windows x64 / linux x86_64 / macos x86_64 + aarch64，macOS 共用 universal CLI zip）；验收 9 要求 4 个平台都能构建。
4. **file-boundary-layer = upstream-plus-resolve**：§3 改为「边界判定只在上游 + 插件只做路径解析」两条明确分工，并列出上游根旗标的三条硬约束（根必须存在、读写权独立、不给根=不受限）；「明确不做」新增「不做插件侧越界判定」；验收 2 增加「相对 path 被解成绝对路径后生效（不依赖子进程 cwd）」；验收 7 增加相对路径解析用例。
5. **config-schema = no-schema**：§3 配置段落与「明确不做」明确不声明 `config`/`configSchema`/`configCheck`。

另外新增「操作员已确认的范围决策」表放在「需求原始输入」之后，作为后续拆票与实现的范围依据；§5 异常表补充窗口专属工具一行；§6 文档要求补充能力表标注无头可用性。

### comment 2
<!-- deck:at_ms=1798861349011 -->

G1 前复核修订（本轮，无新提问，范围不变）：

1. 新增 **§7 与先例对齐的实现细节**：`prebuild.json` 顶层形状照 WordCraft（`version`/`release_base`/`sums_asset`/`sums_sha256`/`cli[]`（`name`/`platforms`/`sha256`/`size`）/`web`）；`prepare_payload.py` 参数 `--root`/`--platform`/`--prebuild`/`--pin`；`prebuild_mirror.py` 5 个子命令（`manifest`/`plan`/`local`/`upload`/`verify`）；插件元数据沿用模板现值 `protocol: 3`/`schema: 1`/`minSvcd: 0.2.13`（不照抄 WordCraft 的 `protocol: 1`）；`.plugin.json` 的 `platforms` 收缩为已确认的 4 个三元组；上传凭据为操作员侧依赖。
2. **更正**：§4 镜像上传原来写「四个子命令」→ 实测 WordCraft 是 5 个模式（含 `manifest`），已改。
3. §4 `.gitignore` 补 `__pycache__/`（同 WordCraft）。
4. 「待实施期补齐的事实」补一条：七牛桶/前缀与凭据由操作员侧提供，凭据到位前只跑离线子命令，不阻塞构建与 spk 验收（对应验收 8 的"不联网、不需凭据"）。

复核证据：上游 v0.21.0 资产页 5 个 sha256 与 §4 记录逐位一致（且确认无 musl 产物、Windows/Linux 无 CLI-only 归档）；工作区现状（build.sh 会删 payload/web、manifest 无 ui、.gitignore 缺项、webxui/pages 空、.plugin.json 列 7 平台）逐条复核通过。证据汇总见 map 的「复核记录（G1 前，本轮逐条重查）」。

### comment 3
<!-- deck:at_ms=1798861725329 -->

拆票阶段记录（不改范围，spec 正文未改）：

**spec 与工作区现状核对结果：无冲突，不需要修正 spec 正文。** 逐条复核证据（本工作区实读）：`build.sh` 在无 `webxui/pages/*.svelte` 时确实 `WEB_UI=0` 并 `rm -rf "$HERE/package/payload/web"`；`package/manifest.json` 只有 `ping`/`state`/`bootstrap`，无 `ui` / `icons`，`protocol: 3`、`schema: 1`、`minSvcd: 0.2.13`、`exec.path = payload/bin/deckcraft`；`.gitignore` 只有 `package/payload/bin/`（缺 `package/payload/web/`、`.cache/`、`__pycache__/`）；`.plugin.json` 的 `platforms` 仍列 7 个（含 3 个 musl/arm 目标）；`Cargo.toml` 以 git 依赖引用 `svcd-plugin` 与 `webxui-app-runtime`（rev `ab9b07e4efa04ed3ce40acef851b29ef9c9c879d`）、`[[bin]] name = "deckcraft"`、version `0.1.0`；`changelog.json` 的 `releases` 为空；`webxui/pages/` 为空（原型阶段按 flow 记录为 skipped，本项目 `self_hosted_ui: true` / `headless: false`，无页面原型需要与 spec 对齐）；工作区尚无 `scripts/` 与 `package/payload/`。

**两处实施期澄清（写入 `2`/`3` 两张票的验收，不新增范围）：**

1. `prebuild.json` 的 `release_base` 取上游 release 资产下载基址，实施期以 release 页实际链接核对后填入（不臆造 URL）；`size` 一律先缺省、由 `--pin` 实测回写。
2. manifest `icons`：能从上游取到 app 图标就按 WordCraft 先例形状声明，**取不到就省略该字段，不编造**。

**实施票拆分（8 张，`blocked_by` 已落盘）：**

| 票 | 标题 | 依赖 |
|---|---|---|
| `1` | 工程元数据与仓库卫生（4 平台收缩 / ignore 补项 / NOTICE / 版本一致性） | 无 |
| `2` | prebuild 摘要钉死与 payload 准备脚本（`prebuild.json` + `prepare_payload.py` + 离线单测） | `1` |
| `3` | `build.sh` 回归 + manifest `ui` 入口 + 真装箱 `.spk` 全链路验证 | `1`, `2` |
| `4` | Rust 桥地基：配置解析 + 无头上游 MCP 会话 + 错误语义 + blob | `1`, `2` |
| `5` | 七牛 prebuild 镜像脚本与 workflow（`qiniu_prebuild.py` + `prebuild_mirror.py` 5 子命令 + 离线单测） | `2` |
| `6` | 能力面：`tools` / `call` / 插件侧 `batch` + `state` recent + manifest capabilities 与 drift 测试 | `4` |
| `7` | headless 实测裁定薄封装清单 + 能力落地 manifest/README + 端到端链路与验收记录 | `6` |
| `8` | 文档与发布前一致性收尾（README / changelog 0.1.0 / GLOSSARY / ADR / 产物核对） | `3`, `5`, `7` |

拆分逻辑：先打通「打包链路（`1`→`2`→`3`）」与「Rust 桥 + 能力面（`4`→`6`→`7`）」两条主干，镜像侧（`5`）只依赖清单钉死（`2`）可与两条主干并行，文档收尾（`8`）等构建、镜像与实测结论都定稿。薄封装清单**不预先固定**，由 `7` 的 headless 实测裁定（操作员授权），能力上限 32 项不变。发布不在票里：`8` 只做发布前核对，发布动作留给后续 flow 的发布阶段（不创建发布记录、不调用发布工具）。


