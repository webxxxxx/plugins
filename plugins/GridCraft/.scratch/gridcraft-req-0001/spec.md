---
title: "GridCraft"
status: closed
labels: ["ready-for-agent"]
---

# GridCraft

## 需求原始输入

- 工作台：project_id `proj-07f1dfd86473`（slug `gridcraft`），requirement_id `req-0001`，effort `gridcraft-req-0001`，工作区 `D:\learn\harmess_workspace\plugins\plugins\GridCraft`。
- 项目形态：`self_hosted_ui: true`（自带 UI）、`backend: rust`、`skip_review: true`；`wb_project_resources` 返回 `pages: []`、`tables: []`、`flows: []`（本项目不走数据表与后端 flow，也没有 WebXUI 管理的 Svelte 页面）。
- 原始需求正文（逐字保留）：

> 把GridCraft打包成标准的spk插件，提供全部的能力，方便agent调用，可以把prebuild包上传qiniu参考\skills\qiniu-prebuild，打包时从qiniu下载；把webasm做为ui入口

- 附件：无（`attachments: []`，无附件路径可引用）。需求里提到的 `\skills\qiniu-prebuild` 在插件工作区之外（父仓库 `skills/qiniu-prebuild`），实施期按该 skill 的规范落地，不把其内容复制进本仓库之外的路径。
- 用户反馈（决策）原始出处：
  - `.scratch/gridcraft/decisions/dec-bafce8174a11.json` —— 桥接形态、能力面两层、UI 入口为 WebASM、prebuild 策略。
  - `.scratch/gridcraft/decisions/dec-ef8272f88d42.json` —— 构建与 web 根、能力清单（23+batch）、不暴露 CLI 子命令面、prebuild 交付物。
  - `.scratch/gridcraft/decisions/dec-0a3046444060.json` —— 配置键与默认值、`modes: ["service","tool"]`、不建 `webxui/pages`、`GRIDCRAFT_SKIP_PREBUILD`、WebASM 与 agent 互不打通、out of scope。
  - `.scratch/gridcraft/decisions/dec-19b9568586c5.json` —— 会话生命周期、缺 CLI 的降级行为、版本号 0.1.0、摘要钉定、验收与测试范围。
  - `.scratch/gridcraft/decisions/dec-83a5d31fcccf.json` —— 环境变量命名、state 形状、首次启动建目录、batch 语义。
  - `.scratch/gridcraft/decisions/dec-052b6f68d6df.json` —— inputSchema 静态镜像、screenshot 走 blob、文档范围。
  - `.scratch/gridcraft/decisions/dec-a4956e602213.json` —— G1 闸门通过（进入后继阶段）。

## 背景

GridCraft 是上游开源电子表格（storytold/gridcraft，纯 Rust，当前 v0.20.0，MIT OR Apache-2.0），它自己就带面向 agent 的自动化面：`gridcraft-cli mcp`（stdio MCP，共 23 个工具）与 headless 旗标（`--automation-read-root` / `--automation-write-root`），官方还发布 Web build（`gridcraft-web-0.20.0.zip`，WebAssembly 站）。

本项目现在是标准 spk 模板骨架：只有 `ping` / `state` / `bootstrap`（由 `webxui-app-runtime` 提供，`src/main.rs` 只是 `serve(context, Runtime::new(&context))`），没有 GridCraft 的任何业务能力，`package/manifest.json` 也没有 `ui`、`modes` 与业务能力声明。上游的大体积产物（CLI 与 Web 站，均百 MB 级）没有进仓库，需要一套可校验、可缓存的获取与打包流程。

现状里有一处**必须改掉的自相矛盾**：模板 `build.sh` 在没有 `webxui/pages/*.svelte` 时把 `WEB_UI=0` 并 `rm -rf "$HERE/package/payload/web"`。本项目是自带 UI 项目（WebASM 站就放在 `package/payload/web`），照现状跑构建会把 UI 入口删干净——见"4. prebuild 七牛镜像与打包"中的构建脚本要求。

## 范围

把 GridCraft 作为一个标准 spk 插件交付，包含三块：

1. **agent 能力面**（Rust 桥）
2. **浏览器入口**（自带 UI：WebASM 站）
3. **prebuild 七牛镜像与打包流程**

### 1. agent 能力面

- 插件进程内常驻一个 `gridcraft-cli mcp --headless --automation-read-root <dir> --automation-write-root <dir>` 子进程会话，所有能力映射到上游 MCP 工具。
- 能力清单（**共 29 项**）：模板自带的 `ping` / `state` / `bootstrap` 原样保留（3）；新增 `tools`（动态发现上游工具面）、`call`（通用透传，上游加工具不需要改插件）、**23 个与上游同名的薄封装**（execute_command、list_commands、list_windows、inspect_workbook、read_range、write_range、set_cell、get_cell、evaluate_formula、select、format_range、insert_chart、create_table、sort_range、filter、open_workbook、save_workbook、new_workbook、undo、redo、screenshot、list_functions、agent_folders）、插件侧 `batch`（一次 MCP 会话里串行转发最多 256 项，逐项返回，continueOnError 默认 true，**非原子**）。3 + 23 + 3 = 29，README 与验收的能力表都按 29 项写。
- `package/manifest.json` 同步声明：这 29 项 `capabilities`（含 `effect` 与 `inputSchema`）、`modes: ["service","tool"]`、`ui`（见第 3 节）。
- 不暴露 CLI 子命令面（info/convert/cat/eval/run/commands/functions）：避免两条入口行为漂移。
- effect 声明逐个标注：`tools` / `list_commands` / `list_windows` / `inspect_workbook` / `read_range` / `get_cell` / `evaluate_formula` / `list_functions` / `agent_folders` / `screenshot` 为 `read`；其余（含 `call` / `batch` 与 3 个模板能力按模板原样）为 `write`。
- inputSchema 按上游 23 个工具的文档写静态镜像进 manifest（agent 不用先调 `tools` 就能知道参数），运行期仍以 `tools` 的返回为准。
- 会话生命周期：启动先做 MCP `initialize` 握手（协议 2025-06-18）；会话报错/管道断即重启；**只读调用**在新子进程重试一次；**写类调用不自动重试**（可能已执行）；超时一律不重试。
- 子进程回收：插件收到宿主 stop/退出信号时必须终止 MCP 子进程（含所有平台），不留孤儿进程；子进程退出后会话状态置为"未就绪"，下次调用重新拉起。
- `batch` 语义：单项失败不中断（`continueOnError=true`，默认）；`continueOnError=false` 时首个失败项短路，返回值里带失败项的序号、能力名与上游错误；结果中标注本次 batch 非原子、已成功项不回滚。
- `screenshot` 返回 PNG 内容块，解码后写宿主 temp 的 `incoming/`，按 `$blobPath` 交回（不受 1 MiB 控制帧限制）；超过 1 MiB 的 JSON 结果同样走 blob。
- 包内 CLI 找不到时：插件照常启动、WebASM 站照常可用，MCP 类能力返回明确错误（指向 cli_path / 包内路径与配置提示），不静默失败。

### 2. 配置与文件边界

- 配置键：`cli_path`（空 = 优先包内 CLI，再退回 PATH）、`read_roots`（有序已存在绝对目录，留空 = `<插件>/data/read`）、`write_root`（留空 = `<插件>/data/write`）、`timeout_ms`（1..300000，默认 60000）、`extra_args`、`env`。
- `configCheck` 跑 `gridcraft-cli --version` 并拒绝非法根目录（相对路径、不存在且非默认建目录的路径）。具体 manifest 字段按宿主插件配置约定落地（实施期对照模板/photocraft 参考确认字段名，不臆造）。
- 根目录留空时，首次启动创建 `<插件>/data/read` 与 `<插件>/data/write`；配置里写了不存在的绝对路径即报错（不自动创建外部目录）。
- 运行期同样校验（不只 configCheck）：相对路径根、缺失的显式根、`timeout_ms` 越界（<1 或 >300000）在能力调用时返回可读错误，不静默回退默认值。
- 文件路径不做插件侧解析：插件只把根目录原样交给 GridCraft，真正的越界检查在上游。

### 3. 浏览器入口（自带 UI / WebASM）

- 上游 Web build 静态站直接作为插件 UI：摊平到 `package/payload/web` 根，`package/manifest.json` **新增 `ui` 声明，`ui.entry` = `payload/web/index.html`**（与 `exec.path` 的 `payload/...` 前缀约定一致）；宿主注入 `<base href="/plugin-ui/<id>/<token>/">`，放子目录会全部 404。
- 入口自查：实施期核对上游 `index.html` 的资源引用是否为相对路径；若存在绝对路径（`/assets/...` 之类），需在摊平时修正或改写为相对路径，并在验收记录里给出逐条请求无 404 的证据。
- WebASM 站是浏览器内纯前端（打开/保存/导出本地文件），与 agent 的无头 CLI 会话**互不打通**：不共享进程、不做 control 端口桥接；只共享同一份配置里的读写根约定。
- `webxui/` 前端工程保留现状不新建业务页面：不建 `webxui/pages`，不跑 Svelte/Vite 构建，不做 Svelte 控制台；WebXUI 不运行 Svelte 前端构建，直接发布自带 UI。
- 缺 WebASM 树（`GRIDCRAFT_SKIP_PREBUILD=1` 的开发构建，或 prebuild 未取到时）必须仍有一个可打开的入口页：由构建脚本/prepare_payload 写出最小静态占位 `package/payload/web/index.html`（纯手写 HTML，不引入 Svelte/CSS 框架与新依赖），写明"WebASM 站未包含，请构建 prebuild"的提示，保证 `ui.entry` 不 404、不是空白页。

### 4. prebuild 七牛镜像与打包

- 仓库不 vendor 上游产物；`build.sh` 在 cargo 之前调用 `scripts/prepare_payload.py`：先清空 `package/payload/web` 与 `package/payload/bin`，再按 `prebuild.json` 取当前平台的 CLI 资产与 web zip、校验 sha256/size、只把需要的成员摊平落位。
- **`build.sh` 必须为自带 UI 项目调整**（允许修改 `build.sh`）：无 `webxui/pages/*.svelte` 时只跳过 Vite 构建，**不得 `rm -rf package/payload/web`**、不得覆写已由 `prepare_payload.py` 摊平的 WebASM 树；`build.json` 保持不变（仍是 `sh build.sh {name} {version} {platform}`）。构建顺序固定为：`prepare_payload.py` → 跳过 Vite（自带 UI）→ `cargo build --release --target <platform>` → 拷产物到 `out/`。
- 二进制命名不得冲突：插件后端二进制是 `payload/bin/gridcraft`（Windows `gridcraft.exe`，由 `build.json` 的 `artifact: out/{name}` 产出，与 `exec.path` 一致）；上游 CLI 落位 `payload/bin/gridcraft-cli`（Windows `gridcraft-cli.exe`）。`prepare_payload.py` 的清空与落位只涉及 CLI 资产，不得删掉插件后端二进制。
- `.gitignore` 必须补 `package/payload/web/` 与 `.cache/`（现只忽略 `package/payload/bin/`），保证上游大产物（CLI、Web 站、下载缓存）一律不进版本库。
- 下载源：七牛镜像优先，URL 形态 `<$GRIDCRAFT_PREBUILD_BASE>/prebuild/gridcraft/v0.20.0/<asset>`；缓存 `.cache/prebuild/v0.20.0/<asset>`；镜像缺失时**显式**回退上游 GitHub release 并在日志打印回退（不让构建静默拿到错误版本）；域名与凭据不进仓库（凭据只进 CI secrets/环境变量）。
- `scripts/qiniu_prebuild.py`（照 qiniu-prebuild skill）：`--dry-run` 只打印计划，`--out-dir` 本地落盘自检；上传目标版本目录 `prebuild/gridcraft/v0.20.0/` **不可变**——已存在则不覆盖（跳过并报错退出），上传后回读校验 size/sha256 与 `SHA256SUMS`/`manifest.json` 一致。
- 仓库内带 `prebuild.json`（固定四平台 CLI 资产 + web zip 的 name/sha256/size）、GitHub workflow（dry-run + 上传两个任务）、README 说明。
- 上游版本钉死 v0.20.0；`GRIDCRAFT_SKIP_PREBUILD=1` 只编 Rust 桥（payload 仍写出第 3 节的最小提示入口页）。
- 平台：x86_64-pc-windows-msvc、x86_64-unknown-linux-gnu、x86_64-apple-darwin、aarch64-apple-darwin。
- 许可/归属：随包 `package/NOTICE-gridcraft.md`（MIT OR Apache-2.0 归属与商标说明），并从上游取 app 图标放 `payload/icons`（取不到则省略 icons）。

### 5. state 持久化与数据表

- 本项目**不使用 Turso 数据表**（`wb_project_resources` 返回 `tables: []`），业务数据只走后端 `state` 能力（写插件 data 的 `state/state.json`）；`bootstrap` 能力按模板原样保留，不新增迁移、不建表、不改数据库 schema。
- `state` 记录最近工作簿 `{recent:[{path,opened_at,root}]}`：最多 20 条、按时间倒序、只存路径与时间，不存单元格数据。
- 写入时机：`open_workbook` / `save_workbook` / `new_workbook` 成功后 upsert（同 `path`+`root` 去重、更新时间并置顶）；`state` 写失败只打日志、不阻塞主能力，返回体里带 `stateWarning`。
- 读取容错：`state.json` 不存在或损坏时读作空列表并重建，不抛错；`recent` 条目字段缺失时跳过该条。

### 6. 异常处理清单

每条都返回可读错误（说明哪一层出的问题、涉及的路径/能力名、下一步怎么配），不静默失败、不抛 panic：

| 场景 | 期望行为 |
| --- | --- |
| 路径越出 read/write 根 | 上游拒绝的错误原样透传，附当前根列表 |
| 显式根目录不存在 / 是相对路径 | 能力调用报错并指出该配置键；留空则用默认目录（首次启动创建） |
| 包内 CLI 缺失 / `cli_path` 无效 | 插件照常启动、WebASM 可用；MCP 类能力报错并给出查找过的候选路径 |
| `gridcraft-cli --version` 低于下限 | 报错并给出所需最低版本 |
| MCP 握手（initialize）失败或协议不匹配 | 会话置未就绪，报错含握手阶段与上游 stderr 摘要 |
| 子进程崩溃 / 管道断 | 会话重启；只读调用重试一次，写类不重试并提示"可能已执行" |
| 调用超时 | 报错含 `timeout_ms` 与能力名，不重试 |
| `call` 传入未知工具名 | 有 `tools` 交叉校验，报错并列出近似候选 |
| 上游返回非法 JSON / 超大结果 | 非法 JSON 报错并附截断原文；>1 MiB 走 blob 不影响调用 |
| `screenshot` 无法解码 PNG 或 temp 不可写 | 报错含写入目录与失败原因 |
| `batch` 部分失败 | 逐项返回，标出失败项序号/能力/错误；`continueOnError=false` 短路 |
| 插件停止 | 终止 MCP 子进程；被杀会话下次调用重新拉起 |

### 7. 文档

- 重写 README（能力表 **29 项**、配置、文件边界、WebASM 入口、构建与七牛镜像、许可与体积说明）、`changelog.json` 加 0.1.0 条目、仓库内 `GLOSSARY.md` 与一条 ADR（为何 WebASM 占 payload/web 根、自带 UI 模式下为何跳过 Vite 构建但不删 `payload/web`）。
- 插件版本保持 0.1.0（manifest 与 Cargo.toml 一致）。

## 明确不做 / 不得要求

- **不要求 Svelte 页面、默认首页、PageCodec 组件、原型/G2 快照或页面编辑器可编辑性**；不得因为 `webxui/pages/` 为空把页面/原型记成缺失项或阻塞流程。
- 不引入新的 Svelte/CSS 框架与新依赖，不做全局状态桥，不偏离标准 spk 工程（`src/` 只放 Rust 后端）。
- **不得删掉自带 UI 交付与打包验收**：`package/payload/web/index.html` 与 `package/manifest.json` 的 `ui.entry` 是验收对象。
- 不打包桌面端 GUI；不发布 linux aarch64 / windows arm64 的 .spk；不做 macOS 公证/签名；不做上游版本自动跟随/自动更新；不实现 `--control` 回环端口、远程 MCP 连接与 `gridcraft-cli send`（只 stdio）。

## 验收

1. **能力完整性**：`tools` 返回上游 23 个工具；23 个同名薄封装逐个可调；`call` 能透传任意工具；`batch` 能在一个会话里串行执行多步并逐项返回结果（含 `continueOnError=false` 短路）；模板 `ping`/`state`/`bootstrap` 仍可用；manifest 的 capabilities 与实现一致（共 29 项，drift 测试）。
2. **行为正确**：读写根内的工作簿能 `open_workbook` / `set_cell` / `read_range` / `evaluate_formula` / `save_workbook`；越界路径被上游拒绝；读写根外的写请求不会落盘；`state` 的 `recent` 在上述调用后更新且不超 20 条。
3. **错误语义**：第 6 节清单逐条可复现——越界、不存在的根/相对路径、缺失包内 CLI、握手失败、MCP 子进程崩溃、超时、未知工具名、破坏的 `state.json`，都返回可读错误；写类调用不自动重试，只读调用在新子进程重试一次；插件停止后无残留 `gridcraft-cli` 进程。
4. **screenshot / 大结果**：返回 `$blobPath`，且宿主可展示（不撞 1 MiB 控制帧限制）；>1 MiB 的 JSON 结果同样落 blob。
5. **自带 UI 入口**：`package/manifest.json` 有 `ui` 字段且 `ui.entry` == `payload/web/index.html`；`payload/web/index.html` 位于 payload/web 根（不在子目录）；装好的插件打开后**直接进 GridCraft WebASM 站**（不是中间页、不是空白页）；打开页面时逐一核对网络请求，静态资源无 404（含宿主注入 `<base href>` 后）；`GRIDCRAFT_SKIP_PREBUILD=1` 构建下 `ui.entry` 仍可打开并显示最小提示页。
6. **构建脚本回归**：在**没有** `webxui/pages/*.svelte` 的前提下跑一遍 `build.sh`，`package/payload/web/index.html` 与摊平后的资源仍在（未被执行 `rm -rf`）；构建顺序为 `prepare_payload.py` → 跳过 Vite → `cargo build`；`build.json` 未改。
7. **配置与 Rust 侧测试（`cargo test` / `cargo build`）**：配置解析/非法根拒绝、CLI 查找、`--version` 下限、能力清单与 manifest 一致（drift）、MCP 会话生命周期与只读重试语义。
8. **python 侧**：`prepare_payload.py` 单测（成员提取、摊平、sha256/size 校验、缓存命中、清空仅限 CLI 资产）；`qiniu_prebuild.py --dry-run` 与 `--out-dir` 本地落盘自检可跑；版本目录已存在时拒绝覆盖。
9. **真装箱（spk）**：`plugin-tools build` + `check` 出一个平台 `.spk`；`.spk` 内含 `payload/web/index.html` 与整棵 WebASM 资源、`payload/bin/gridcraft-cli(.exe)`、`payload/bin/gridcraft(.exe)`、`package/manifest.json`（`ui.entry` / `modes` / 29 capabilities）与 `NOTICE-gridcraft.md`；`.spk` 里没有 `src/`、`target/`、`out/`、`.cache/`、`webxui/`、`node_modules/`、`.gitkeep` 之类的多余文件。
10. **未确认摘要不写入**：任一资产 sha256/size 核对不过，则不写 `prebuild.json`、不构建，不以未校验的字节出包。
11. **发布**：开发期用 `cargo test` / `cargo build` 验证，发布走 `webxui.publish_workspace`；发布产物即第 9 条的 payload + manifest，且不带任何 Svelte 页面产物。

## 待实施期补齐的事实

- 上游 `SHA256SUMS.txt` 本次不可得：四平台 CLI 资产的 sha256/size 需在实施期逐个下载核对后钉进 `prebuild.json`（已确认的只有 web zip：`0ae1cc078775c692fcdb1f034367024d56f41cd143d9e47086f1b63796f07e4e`，13.8 MB）。
- web zip 内的成员名（已知为一个 `gridcraft-web-0.20.0/` 子目录，实施时按 zip 内目录枚举，不靠猜文件名）；摊平时同步核对 `index.html` 的资源引用是否为相对路径。
- manifest 的 `ui` / `configCheck` / `modes` 具体字段形状按宿主插件约定落实（实施期对照模板与 photocraft 参考确认，不臆造字段名）。

## Comments

### comment 1
<!-- deck:at_ms=1798731281510 -->

规格复核修订（spec 复核阶段）：

1. 新增「需求原始输入」节：保留 project/requirement/effort 标识、需求正文原文、附件情况（attachments 为空，无附件路径）、以及 7 条用户决策记录的原始出处路径（.scratch/gridcraft/decisions/*.json）。
2. 修正能力数量自相矛盾：正文原写「共 25 项」，与列出的清单不符（3 模板 + 23 薄封装 + tools + call + batch = 29），统一改为 29 项（正文、README 能力表、验收 1/9 一致）。
3. 修复自带 UI 与模板构建脚本的冲突：现状 build.sh 在无 webxui/pages/*.svelte 时设 WEB_UI=0 并 rm -rf package/payload/web，会把 WebASM 入口删掉。明确 build.sh 必须调整（允许修改），无页面时只跳过 Vite 而不删 payload/web，并固定构建顺序 prepare_payload → 跳过 Vite → cargo build，build.json 不变；新增验收 6 做脚本回归。
4. 补齐 manifest 缺项：明确新增 ui 字段且 ui.entry == payload/web/index.html（与 exec.path 的 payload/ 前缀一致），并声明 modes: ["service","tool"]（用户决议，原 spec 未落）。
5. 补齐命名/落位冲突：插件后端二进制 payload/bin/gridcraft(.exe) 与上游 CLI payload/bin/gridcraft-cli(.exe) 分开，prepare_payload 清空只涉 CLI 资产。
6. 补齐缺 WebASM 树时的落地物：SKIP_PREBUILD=1 时须写出最小静态 payload/web/index.html 提示页（纯手写 HTML，不引入 Svelte/CSS 框架/新依赖），保证 ui.entry 不 404。
7. 补齐 .gitignore 要求：现只忽略 package/payload/bin/，需补 package/payload/web/ 与 .cache/，才算「不 vendor 上游产物」。
8. 新增「6. 异常处理清单」表：握手失败/协议不匹配、--version 低于下限、未知工具名、非法 JSON、batch 部分失败语义、temp incoming 不可写、state.json 损坏、插件停止回收子进程（原 spec 只覆盖 4 类）。
9. 补齐 state 持久化与数据表边界：明确不使用 Turso 表（wb_project_resources tables 为空）、不改 schema、bootstrap 不新增迁移；写入时机（open/save/new_workbook）、去重、写失败不阻塞并带 stateWarning、损坏文件容错；配置非法在运行期同样拒绝。
10. 补齐七牛镜像细节：URL 形态与缓存路径、版本目录不可变（已存在拒绝覆盖）、上传后回读校验、--out-dir 自检；并注明 skills/qiniu-prebuild 在插件工作区之外。
11. 新增「明确不做 / 不得要求」节：不要求 Svelte 页面、默认首页、PageCodec、原型/G2 快照与页面编辑器可编辑性，不新增 Svelte/CSS 框架与依赖、不做全局状态桥；同时锁定不得删除自带 UI 交付与打包验收。
12. 验收项从 9 条扩到 11 条：拆出自带 UI 入口验收（含 base href 注入后逐条请求无 404、SKIP_PREBUILD 占位页）、构建脚本回归、发布走 webxui.publish_workspace，并在真装箱验收里加入 gridcraft-cli 与插件后端的共存检查及 .cache/ out/ webxui/ 不得进包。

### comment 2
<!-- deck:at_ms=1798739334675 -->

项目已勾选“跳过完成核对与 code review”，流程直接关闭 spec。

### comment 3
<!-- deck:at_ms=1798739334675 -->

verified


