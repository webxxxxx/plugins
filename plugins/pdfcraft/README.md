# PdfCraft

把上游开源 PDF 阅读/编辑器 **PdfCraft**（[storytold/pdfcraft](https://github.com/storytold/pdfcraft)，纯 Rust，钉 `v0.23.2`）包装成的标准 `.spk` 插件：**agent 走无头 MCP 桥**，**人走随包自带的 WebASM 站**，两边共用同一套读/写根约定。

- 后端：`src/`（纯 Rust，协议 3 `svcd_plugin::multiplex::serve`，入口 `src/main.rs`）
- 声明：`package/manifest.json`（19 项能力 / `ui` / `icons` / `config` / `configCheck`）、`.plugin.json`（4 个平台）
- 自带 UI：上游 WebASM 静态站摊平在 `package/payload/web/`，入口 `index.html`
- 构建期取件：`scripts/prepare_payload.py` + `prebuild.json`，资产由七牛镜像提供（见「构建与镜像」）

## 能力表

共 **19 项** = 3（模板）+ 3（桥）+ 13（薄封装），上限 32（`cargo test` 有 drift 断言盯着「README 项数 == manifest 项数 == 实现项数 ≤ 32」）。

### 模板能力（3）

| 能力 | 层 | effect | 说明 |
| --- | --- | --- | --- |
| `ping` | 模板 | read | 存活探测；配置不合法时也照常应答 |
| `state` | 模板 | write | 插件 data 的 `state/state.json`，支持 `load` / `save` / `delete` / `get` / `set` / `patch` |
| `bootstrap` | 模板 | write | 安装 hook 里排队调用 `turso.migrate`（不建表，`[[tables]]` 为空） |

### 桥能力（3）

| 能力 | 层 | effect | 说明 |
| --- | --- | --- | --- |
| `tools` | 桥 | read | 动态发现上游工具表（名称 / 描述 / inputSchema，自动翻页）。上游 v0.23.2 实测 **217 个工具、1 页** |
| `call` | 桥 | write | 通用透传 `{tool, arguments?, timeout_ms?}` → 上游 `tools/call`；**上游全部工具都经它可达**，未知工具名与 `tools` 交叉校验并给出近似候选 |
| `batch` | 桥 | write | 一次会话内串行最多 **256** 步，逐项 `{index, tool, ok, result｜error}`；非原子；`continueOnError` 默认 `true`，`false` 时短路并回填 `stoppedAt` |

### 薄封装（13）

参数即上游**同名工具**的参数（不再套 `{tool, arguments}`）。清单以无头实测为准：候选里 `search_text` 的真名是 `text_find`；`agent_folders` / `page_list` / `doc_export` 上游不存在，只经 `call` 可达。

| 能力 | 层 | effect | 说明 |
| --- | --- | --- | --- |
| `command_list` | 薄封装 | read | 上游命令目录（实测 237 条，其中 77 条带无头工具） |
| `command_run` | 薄封装 | write | 跑一条上游命令 |
| `command_batch` | 薄封装 | write | 上游自带的多步命令（与插件侧 `batch` 不同名、不混用） |
| `render_preview` | 薄封装 | read | 出页面图像（走 blob 交回 `$blobPath`） |
| `doc_open` | 薄封装 | write | 打开文档，建立会话内文档句柄 |
| `doc_inspect` | 薄封装 | read | 查页数 / 元数据 / 结构 |
| `doc_save` | 薄封装 | write | 保存到写根 |
| `doc_close` | 薄封装 | write | 关闭文档 |
| `text_extract` | 薄封装 | read | 抽取文本 |
| `text_find` | 薄封装 | read | 在文档里搜文本（上游真名，候选名 `search_text`） |
| `doc_combine` | 薄封装 | write | 合并多个 PDF |
| `doc_split` | 薄封装 | write | 拆分 PDF |
| `doc_optimize` | 薄封装 | write | 压缩 / 优化 |

### 会话与调用语义

- **会话形态**：插件进程内常驻一个 `pdfcraft-cli mcp` 子进程（stdio、换行分隔 JSON-RPC 2.0），**首次业务调用时拉起**，启动先做 MCP `initialize` 握手。
- **`--headless` 是「能力感知」的**：解析 CLI 时先问一次 `mcp --help`，帮助文本里出现 `--headless` 才传。**实测 v0.23.2 的 `mcp` 不认 `--headless`**（`mcp --headless …` → `unknown option --headless`，exit 1），所以钉住的 v0.23.2 不传；将来认它的版本仍会显式带上。
- **不传 `--compact`**：`--compact` 会把 `tools/list` 缩到约十个核心工具 + `tool_search` / `tool_call`，与「全部能力可见」冲突。
- **重试口径**：只读调用（`tools` / `command_list` / `render_preview` / `doc_inspect` / `text_extract` / `text_find`）在会话坏掉后于新子进程重试一次；**写类不自动重试**并在错误里注明「可能已执行」；超时一律不重试。
- **大结果**：图像内容块与 >1 MiB 的 JSON 结果写到宿主 temp 的 `incoming/`，按 `$blobPath` 交回，不撞 1 MiB 控制帧。
- **`state.recent`**：打开/保存/导出成功后 upsert `{recent:[{path, opened_at, root}]}`，同 `path`+`root` 去重置顶，**最多 20 条**、倒序；`state` 写失败只打日志、不阻塞主能力（返回体带 `stateWarning`）。
- **包内 CLI 缺失**：插件照常启动、WebASM 站照常可用，MCP 类能力返回可读错误（列出找过的候选路径与 `cli_path` 键）。

## 配置键与默认值

`package/config.schema.json` 是 schema，默认值见 `package/config/config.json`：

| 键 | 默认 | 规则 |
| --- | --- | --- |
| `cli_path` | `""` | 空 = 先用包内 `payload/bin/pdfcraft-cli`（Windows `pdfcraft-cli.exe`），再退回 `PATH`；显式填写必须是可用可执行文件，无效即报错、不回落 |
| `read_roots` | `[]` | 有序、**已存在**的绝对目录数组，每个对应一个 `--automation-read-root`；留空 = `<插件>/data/read`（首次启动创建） |
| `write_root` | `""` | **已存在**的绝对目录，对应一个 `--automation-write-root`；留空 = `<插件>/data/write`（首次启动创建） |
| `timeout_ms` | `60000` | 单次上游调用超时，`1..=300000`；`call` 的逐次 `timeout_ms` 可覆盖 |
| `extra_args` | `[]` | 追加给 `mcp` 会话的参数；`mcp` / `--headless` / `--compact` / `--root` / `--automation-*` 由插件管理，不允许放进来 |
| `env` | `{}` | 传给子进程的环境变量 |

- 相对路径、不存在的绝对路径（`read_roots` / `write_root`）、越界 `timeout_ms`、类型不对，都**报错并点出配置键**，运行期同样校验，不静默回退默认值，也不替你创建外部目录。
- **`configCheck`** = `payload/bin/pdfcraft --check-config`：只解析上面的配置语义（不建目录、不写 `data/`、不碰网络）并跑一次 `pdfcraft-cli --version`（**下限 `v0.23.2`**），**不启动 MCP**。配置本身不合法、显式 `cli_path` 不可用、或 CLI 版本低于下限 → 非 0 退出；**`cli_path` 留空且包内 / `PATH` 都没有 CLI 不算配置错**（只提示、退出 0），否则没跑过 prebuild 的机器连配置都存不下来。
- 配置不合法时插件照常启动、`ping` 仍应答，MCP 类能力返回该配置错误。

## 文件边界

- **越界判定只在上游**：插件把配置的根解成绝对路径显式传给上游（不给根等于不受限，所以插件必须显式给根）；插件**不做越界判定**，上游拒绝的错误原样透传，形如 `automation path rejected: outside the write root <root>: <path>`。
- 插件只做**路径解析**：请求里相对的 `path` 按对应根解成绝对路径后再发给上游，结果不依赖子进程工作目录。
- **写根不授予读，读根不授予写**：两者互相独立，缺哪个就没有哪项权限；两个都留空则用 `<插件>/data/read` 与 `<插件>/data/write`（不是「不受限」）。
- 上游的**系统字体扫描**之类固定路径不受读/写根约束（记录在案，不算缺陷）。

## UI 入口（WebASM）

- 上游 WebASM 静态站（`pdfcraft-web-0.23.2.zip`）**摊平到 `package/payload/web` 根**，入口就是 `package/payload/web/index.html`；manifest 声明 `ui = {"type": "web", "entry": "index.html"}`（`entry` 相对 `payload/web/`、不带 `payload/` 前缀）。
- 宿主打开插件界面时会注入 `<base href="/plugin-ui/<id>/<token>/">`，所以**站必须落在 `payload/web` 根**、站内引用必须是相对路径（`./xxx`）：放子目录或用根绝对路径（`/assets/...`）都会 404。`prepare_payload.py` 摊平时遇到根绝对引用会改写为相对并记进构建日志。
- 打开后**直接进 PdfCraft WebASM 站**（不是中间页、不是空白页）：在浏览器里本地打开/保存/导出 PDF，文件不上传。实测（注入上面那个 `base href` 后）index.html 的 8 条静态请求全部 200，无 404。
- 缺 WebASM 树（`PDFCRAFT_SKIP_PREBUILD=1` 或 prebuild 没取到）时 `prepare_payload.py` 写出一个纯手写的最小提示页到 `package/payload/web/index.html`（写明「WebASM 站未包含，请按 prebuild 构建」），`ui.entry` 仍可打开、不 404。
- WebASM 站是浏览器内纯前端，与 agent 的无头 CLI 会话**互不打通**：不共享进程、不做控制端口桥接；只共享同一份配置里的读写根约定。
- 本项目是自带 UI 项目：**不建 `webxui/pages/*.svelte`、不跑 Vite/Svelte 构建、不做 Svelte 控制台**，`webxui/` 前端工程保持模板原样。

## 构建与镜像（prebuild）

`build.json` 保持模板形状（`sh build.sh {name} {version} {platform}`）；`build.sh` 是自定义脚本，顺序固定：

1. `scripts/prepare_payload.py --platform <triple>`：按 `prebuild.json` 取件、校 `sha256` 与 `size`、摊平 WebASM 站到 `package/payload/web`、把上游 CLI 落到 `package/payload/bin/pdfcraft-cli(.exe)`（**只清上游 CLI，绝不动插件后端 `payload/bin/pdfcraft(.exe)`**）。缺 Python 3.8+ 直接报错退出，不静默跳过。
2. 前端步骤：没有 `webxui/pages/*.svelte` 时**只跳过 Vite**，`package/payload/web` 原样保留（模板旧行为会把它 `rm -rf` 掉，已改）。
3. `cargo build --release --target <platform>` → 拷到 `out/{name}`。

```sh
# 常规打包（本机平台）
plugin-tools build --platform x86_64-pc-windows-msvc
# 产物：dist/pdfcraft-0.1.0-<platform>.spk；再自检
plugin-tools check dist/pdfcraft-0.1.0-x86_64-pc-windows-msvc.spk
```

### 取件来源顺序

1. `.cache/prebuild/<version>/<asset>` 命中即用（本地缓存，仍会复核摘要）；
2. `$PDFCRAFT_PREBUILD_BASE/prebuild/pdfcraft/<version>/<asset>`（**七牛镜像，主来源**）；
3. 镜像缺对象时**显式**回退上游 GitHub release 并在日志里打回退行（不静默换源）。

基址只经环境变量 `PDFCRAFT_PREBUILD_BASE`（或镜像工具的 `--domain`）提供，**仓库里只写 `<基址>` 占位**：

```sh
export PDFCRAFT_PREBUILD_BASE="https://<基址>"
plugin-tools build --platform x86_64-unknown-linux-gnu
```

- **读是公开匿名只读**：取件与回读只做普通匿名 `GET`/`HEAD`，**构建期不需要任何七牛凭据**，环境里也不注入 `QINIU_*`；匿名取件拿不到对象按「镜像缺失」处理并说明，不自行改签名取件。
- 未设置 `PDFCRAFT_PREBUILD_BASE` 时（例如 Flow 发布构建），`scripts/prepare_payload.py` 会向本机 `http://127.0.0.1:8787/api/v1/call` 的 `secret.get` 读取宿主 `qiniu` 组里的 `domain`，只用该域名拼出公开基址；不会读取或输出 `ak`/`sk`，也不会把签名凭据交给构建子进程。该查询只允许 loopback 地址，失败时仍按原逻辑回退 GitHub release。
- 凭据（`QINIU_ACCESS_KEY` / `QINIU_SECRET_KEY` / `QINIU_BUCKET` / `QINIU_DOMAIN`）只用于**上传**与列桶，只经宿主 `secret` 组 `qiniu` 或 CI secrets 注入子进程环境，不落仓库、不进日志、不进票面。

### 镜像工具

- `scripts/prebuild_mirror.py`：从 `prebuild.json` 派生上传清单。`manifest`（打印/写清单）、`plan`（无凭据 dry-run，列对象与键）、`local`（落本地镜像目录自检）、`upload`（真上传 + 逐对象回读）、`verify`（无凭据回读校验）、`--pin`（逐资产核对上游 `SHA256SUMS.txt` 后回写 `sha256` / `size`，核对不过就不写）。
- `scripts/qiniu_prebuild.py`：通用七牛工具（skill 副本，只用标准库），`--dry-run` 只打印计划，`--out-dir` 本地落盘自检。
- 目标布局 `prebuild/pdfcraft/v0.23.2/{<资产…>, SHA256SUMS, manifest.json}`；**版本目录不可变**——`manifest.json` 已存在即非零退出、一个对象都不写。
- CI：`.github/workflows/pdfcraft-prebuild.yml`（`workflow_dispatch`），dry-run 任务不需要凭据；上传任务缺 secrets 时明确跳过并打印缺哪个变量。

### 其他开关

- `PDFCRAFT_SKIP_PREBUILD=1`：跳过下载与落位，只写最小提示页，仍编 Rust 后端（`sh build.sh pdfcraft 0.1.0 x86_64-pc-windows-msvc` 实测 exit 0，占位页 634 字符、无外部引用）。
- `WEBXUI_NO_WEB_UI=1`：与模板一致，只关掉 Vite 步骤（本项目本来就不跑）。

## 许可、归属与体积

- 上游是 **MIT / Apache-2.0 双许可**。随包 `package/NOTICE-pdfcraft.md` 是上游 `LICENSE-MIT` / `LICENSE-APACHE` / `NOTICE` 的逐字副本，另加来源 URL、版本号与商标段（上游名称与标识归上游作者所有，本插件只做打包与桥接）。
- `payload/third-party/pdfcraft/` 放上游归档里解出来的 LICENSE / NOTICE 原件；WebASM 站自带的 `LICENSE-MIT` / `LICENSE-APACHE` / `NOTICE` / `ATTRIBUTION.md` 与 `licenses/**`（含模型归属）**随站一起分发**。
- 图标取上游仓库的 app 图标（`assets/app-icon/pdfcraft.ico`，86993 字节，未改），落 `payload/icons/pdfcraft.ico`，与 manifest `icons.ico` 一致。
- **体积**：`.spk` 是**数百 MB 级**——主要来自随站分发的 WebASM `_bg.wasm`（约 116 MB）与 OCR worker（约 3.4 MB wasm）、以及上游 `pdfcraft-cli`（100–116 MB）与上游模型文件。实测：`x86_64-pc-windows-msvc` 250442752 B（≈239 MiB），`x86_64-unknown-linux-gnu` 240792576 B（≈230 MiB）。

## 已知限制

- **Linux 只发布 glibc 靶子**（`x86_64-unknown-linux-gnu`）：上游 CLI 是 glibc 构建，Alpine 之类纯 musl 宿主跑不起来。不发布 linux aarch64 / linux musl / windows arm64 / armv7。
- **浏览器能力照上游**：WebASM 站依赖浏览器的 WebGPU / WebGL2 等能力，宿主环境不支持时的降级行为就是上游的行为，本插件不改。
- **受限/加密 PDF**：上游自 0.20.0 起 `render` / `text` 需要文档「允许复制」或提供 owner password，否则报错；这类错误原样透传，插件不做绕过。
- **上游固定路径不受根约束**：系统字体扫描之类按上游自己的口径走，不算本插件的缺陷。
- **WebASM 站与无头 CLI 互不打通**：不共享进程、不做 `pdfcraft-cli ui --control` 控制面、不做远程/网络 MCP（只 stdio）。
- **不打包桌面 GUI**：Windows 便携包里的 `pdfcraft.exe`（GUI）与 `portable.txt` 不落进 payload，只提取 `pdfcraft-cli.exe`。
- **macOS 两个平台需在 macOS 主机上打包**：本交付机是 Windows，缺 Apple SDK / libSystem（`cargo build` 停在 `xcrun … program not found` + `linker cc not found`）。资产侧已就位（`pdfcraft-cli-0.23.2-macos-universal.zip` 一条覆盖 x86_64 与 aarch64），在 macOS 主机重跑 `plugin-tools build --platform <triple>` 即可补齐。
- **不跟随上游版本**：钉 `v0.23.2`，升级另开票；不做额外签名/公证流程。

## 开发与验证

```sh
cargo test                                   # 后端 + 契约测试（含能力项数 drift 断言）
cargo build                                  # 后端
python -B -m unittest discover tests/prebuild # prebuild / 镜像工具的离线单测（不需要凭据）
```

发布留给发布阶段的 `webxui.publish_workspace`；本插件不带任何 Svelte 页面产物。

## 文档

- `GLOSSARY.md`：术语表（桥、薄封装、读/写根、能力面、prebuild 镜像…）
- `docs/adr/0001-webasm-ui-on-the-payload-web-root.md`：本项目 ADR（为何 WebASM 站占 `payload/web` 根、自带 UI 下为何跳过 Vite 但不删 `payload/web`、为何不传 `--compact`、为何只做精选薄封装）
- `package/NOTICE-pdfcraft.md`：上游许可与归属
