---
title: "GridCraft"
status: open
labels: ["ready-for-agent"]
---

# GridCraft

## 背景

GridCraft 是上游开源电子表格（storytold/gridcraft，纯 Rust，当前 v0.20.0，MIT OR Apache-2.0），它自己就带面向 agent 的自动化面：`gridcraft-cli mcp`（stdio MCP，共 23 个工具）与 headless 旗标（`--automation-read-root` / `--automation-write-root`），官方还发布 Web build（`gridcraft-web-0.20.0.zip`，WebAssembly 站）。

本项目现在是标准 spk 模板骨架：只有 `ping` / `state` / `bootstrap`（由 `webxui-app-runtime` 提供），没有 GridCraft 的任何业务能力，也没有 UI 入口。上游的大体积产物（CLI 与 Web 站，均百 MB 级）没有进仓库，需要一套可校验、可缓存的获取与打包流程。

## 范围

把 GridCraft 作为一个标准 spk 插件交付，包含三块：

1. **agent 能力面**（Rust 桥）
2. **浏览器入口**（WebASM）
3. **prebuild 七牛镜像与打包流程**

### 1. agent 能力面

- 插件进程内常驻一个 `gridcraft-cli mcp --headless --automation-read-root <dir> --automation-write-root <dir>` 子进程会话，所有能力映射到上游 MCP 工具。
- 能力清单（共 25 项）：模板自带的 `ping` / `state` / `bootstrap` 原样保留；新增 `tools`（动态发现上游工具面）、`call`（通用透传，上游加工具不需要改插件）、**23 个与上游同名的薄封装**（execute_command、list_commands、list_windows、inspect_workbook、read_range、write_range、set_cell、get_cell、evaluate_formula、select、format_range、insert_chart、create_table、sort_range、filter、open_workbook、save_workbook、new_workbook、undo、redo、screenshot、list_functions、agent_folders）、插件侧 `batch`（一次 MCP 会话里串行转发最多 256 项，逐项返回，continueOnError 默认 true，**非原子**）。
- 不暴露 CLI 子命令面（info/convert/cat/eval/run/commands/functions）：避免两条入口行为漂移。
- effect 声明逐个标注：`tools` / `list_commands` / `list_windows` / `inspect_workbook` / `read_range` / `get_cell` / `evaluate_formula` / `list_functions` / `agent_folders` / `screenshot` 为 `read`；其余（含 `call` / `batch`）为 `write`。
- inputSchema 按上游 23 个工具的文档写静态镜像进 manifest（agent 不用先调 `tools` 就能知道参数），运行期仍以 `tools` 的返回为准。
- 会话生命周期：会话报错/管道断即重启；**只读调用**在新子进程重试一次；**写类调用不自动重试**（可能已执行）；超时一律不重试。
- `screenshot` 返回 PNG 内容块，解码后写宿主 temp 的 `incoming/`，按 `$blobPath` 交回（不受 1 MiB 控制帧限制）；超过 1 MiB 的 JSON 结果同样走 blob。
- 包内 CLI 找不到时：插件照常启动、WebASM 站照常可用，MCP 类能力返回明确错误（指向 cli_path / 包内路径与配置提示），不静默失败。

### 2. 配置与文件边界

- 配置键：`cli_path`（空 = 优先包内 CLI，再退回 PATH）、`read_roots`（有序已存在绝对目录，留空 = `<插件>/data/read`）、`write_root`（留空 = `<插件>/data/write`）、`timeout_ms`（1..300000，默认 60000）、`extra_args`、`env`。
- `configCheck` 跑 `gridcraft-cli --version` 并拒绝非法根目录（相对路径、不存在且非默认建目录的路径）。
- 根目录留空时，首次启动创建 `<插件>/data/read` 与 `<插件>/data/write`；配置里写了不存在的绝对路径即报错（不自动创建外部目录）。
- 文件路径不做插件侧解析：插件只把根目录原样交给 GridCraft，真正的越界检查在上游。

### 3. 浏览器入口（WebASM）

- 上游 Web build 静态站直接作为插件 UI：摊平到 `package/payload/web` 根，`ui.entry` 指向 `index.html`（宿主注入 `<base href="/plugin-ui/<id>/<token>/">`，放子目录会全部 404）。
- WebASM 站是浏览器内纯前端（打开/保存/导出本地文件），与 agent 的无头 CLI 会话**互不打通**：不共享进程、不做 control 端口桥接；只共享同一份配置里的读写根约定。
- `webxui/` 前端工程保留现状不新建业务页面：不建 `webxui/pages`，不做 Svelte 控制台。
- 缺 WebASM 树（`GRIDCRAFT_SKIP_PREBUILD=1` 的开发构建）时，入口页给明确提示。

### 4. prebuild 七牛镜像与打包

- 仓库不 vendor 上游产物；`build.sh` 在 cargo 之前调用 `scripts/prepare_payload.py`：先清空 payload/web 与 payload/bin，再按 `prebuild.json` 取当前平台的 CLI 资产与 web zip、校验 sha256/size、只把需要的成员摊平落位。
- 纯 WebASM 入口模式下跳过 `webxui` 的 Vite 构建（保留模板流程与 build.json 不变，不改成自定义构建脚本）。
- 下载源：七牛镜像优先（基址 `GRIDCRAFT_PREBUILD_BASE`，桶内 prefix `prebuild/gridcraft`），缓存 `.cache/prebuild/`；镜像缺失时**显式**回退上游 GitHub release 并在日志打印回退（不让构建静默拿到错误版本）；域名与凭据不进仓库（凭据只进 CI secrets/环境变量）。
- 仓库内带 `prebuild.json`（固定四平台 CLI 资产 + web zip 的 name/sha256/size）、`scripts/qiniu_prebuild.py`（照 qiniu-prebuild skill 复制）、GitHub workflow（dry-run + 上传两个任务）、README 说明。
- 上游版本钉死 v0.20.0；`GRIDCRAFT_SKIP_PREBUILD=1` 只编 Rust 桥。
- 平台：x86_64-pc-windows-msvc、x86_64-unknown-linux-gnu、x86_64-apple-darwin、aarch64-apple-darwin。
- 许可/归属：随包 `package/NOTICE-gridcraft.md`（MIT OR Apache-2.0 归属与商标说明），并从上游取 app 图标放 payload/icons（取不到则省略 icons）。

### 5. state 的用途

- 保留模板 `state` 语义（写插件 data 的 `state/state.json`），并用它记录最近工作簿 `{recent:[{path,opened_at,root}]}`：最多 20 条、按时间倒序、只存路径与时间，不存单元格数据。

### 6. 文档

- 重写 README（能力表 25 项、配置、文件边界、WebASM 入口、构建与七牛镜像、许可与体积说明）、`changelog.json` 加 0.1.0 条目、仓库内 `GLOSSARY.md` 与一条 ADR（为何 WebASM 占 payload/web 根、纯 WebASM 模式下为何跳过 Vite 构建）。
- 插件版本保持 0.1.0。

## 验收

1. **能力完整性**：`tools` 返回上游 23 个工具；23 个同名薄封装逐个可调；`call` 能透传任意工具；`batch` 能在一个会话里串行执行多步并逐项返回结果；模板 `ping`/`state`/`bootstrap` 仍可用。
2. **行为正确**：读写根内的工作簿能 `open_workbook` / `set_cell` / `read_range` / `evaluate_formula` / `save_workbook`；越界路径被上游拒绝；读写根外的写请求不会落盘。
3. **错误语义**：越界、不存在的根、缺失包内 CLI、MCP 子进程崩溃、超时，都返回可读错误；写类调用不自动重试，只读调用在新子进程重试一次。
4. **screenshot**：返回 `$blobPath`，且宿主可展示（不撞 1 MiB 控制帧限制）。
5. **UI 入口**：装好的插件打开后直接进 GridCraft WebASM 站（不是中间页）；`payload/web/index.html` 在根，资源无 404；缺 WebASM 树时有明确提示。
6. **构建与镜像（cargo test）**：配置解析/非法根拒绝、CLI 查找、`--version` 下限、能力清单与 manifest 一致（drift 测试）。
7. **构建与镜像（python 侧）**：`prepare_payload.py` 单测（成员提取、摊平、sha256/size 校验、缓存命中）；`qiniu_prebuild.py --dry-run` 与 `--out-dir` 本地落盘自检可跑。
8. **真装箱**：`plugin-tools build` + `check` 出一个平台 .spk；`payload/web/index.html` 与 `payload/bin` 齐全、`ui.entry` 可打开；`.spk` 里没有 `src/`、`target/`、`.gitkeep` 之类的多余文件。
9. **未确认摘要不写入**：任一资产 sha256/size 核对不过，则不写 prebuild.json、不构建，不以未校验的字节出包。

## 待实施期补齐的事实

- 上游 `SHA256SUMS.txt` 本次不可得：四平台 CLI 资产的 sha256/size 需在实施期逐个下载核对后钉进 `prebuild.json`（已确认的只有 web zip：`0ae1cc078775c692fcdb1f034367024d56f41cd143d9e47086f1b63796f07e4e`，13.8 MB）。
- web zip 内的成员名（已知为一个 `gridcraft-web-0.20.0/` 子目录，实施时按 zip 内目录枚举，不靠猜文件名）。
