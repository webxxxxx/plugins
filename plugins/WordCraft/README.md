# WordCraft

把开源文字处理器 [storytold/wordcraft](https://github.com/storytold/wordcraft) **v0.22.0** 装进
svcd 标准的 `.spk` 插件（id `wordcraft`）：上游的 WebASM 站当自带 UI 入口，上游的
`wordcraft-cli mcp` 工具面当 agent 能力面（与同系列 GridCraft 插件同一套形状）。

- 后端：Rust（`src/`），包装 `webxui-app-runtime` 的 `Runtime`，通用能力 `ping` / `state` / `bootstrap`
  由 SDK 提供，业务持久化走 `state`（写插件 data 的 `state/state.json`）。
- 宿主协议：manifest 声明 `"protocol": 3`，入口调用 `svcd_plugin::multiplex::serve`（分帧传输，
  stream 0 仍是 JSON-RPC）；`WordCraft` 不消费 `/raw` 流，`RawPlugin::raw` 为空实现。
  manifest 与实际入口协议必须一致，否则宿主发 `svcd.ping` 后等不到 ready，启动超时。
- UI：上游 WebASM 静态站，构建期取回后摊平到 `package/payload/web/`，入口文件是
  `package/payload/web/index.html`；manifest 声明 `ui.type = web`、`ui.entry = index.html`，
  所以宿主拼出的入口就是 `payload/web/index.html`。
- 运行时不需要 Node。

## 能力（24 项）

24 项 = 3 个模板能力 + `tools` / `call` / `batch` + **18 个与上游同名的薄封装**。

| 能力 | effect | 说明 |
|---|---|---|
| `ping` | read | 模板能力：回显 `message` |
| `state` | write | 模板能力：`load/save/delete/get/set/patch`；WordCraft 额外在 `/recent` 记最近文档 |
| `bootstrap` | write | 模板能力：安装时排队调 `turso.migrate` |
| `tools` | read | 上游 `tools/list` 的动态工具面（含名称/描述/inputSchema） |
| `call` | write | 通用透传：`{tool, arguments?, timeout_ms?}` → 上游 `tools/call`（上游自己的 `batch` 也走这里） |
| `batch` | write | 一次会话里串行转发最多 256 步，逐项返回，**非原子** |
| `list_commands` | read | 薄封装：列出上游命令 id |
| `execute` | write | 薄封装：按命令 id 执行（`file.*` / `insert.*` 受读写根限制） |
| `insert_table` | write | 薄封装：一次调用填一张表 |
| `new_document` | write | 薄封装：新建文档 |
| `open_document` | write | 薄封装：打开读根（或写根）里的文档 |
| `save_document` | write | 薄封装：存进写根 |
| `type_text` | write | 薄封装：打字 / 替换选区 |
| `select_text` | write | 薄封装：选中一段文字 |
| `get_text` | read | 薄封装：读文档文本 |
| `inspect_document` | read | 薄封装：读文档结构 |
| `render_page` | read | 薄封装：渲染某一页 |
| `list_documents` | read | 薄封装：列出会话里的文档 |
| `parity` | read | 薄封装：命令目录覆盖与 headless 可达性报告 |
| `agent_folders` | read | 本插件允许读写的目录（与上游同名工具同一个答案，由插件直接回答） |
| `screenshot` | read | 薄封装：窗口截图，PNG 解码后走 `$blobPath` |
| `click` | write | 薄封装：窗口里点击（需要会话连着开着窗口的 WordCraft） |
| `key` | write | 薄封装：给窗口发按键 |
| `ui_inspect` | read | 薄封装：读窗口 / 对话框 / 文档状态 |

薄封装的参数就是上游同名工具的参数（不用再套 `{tool, arguments}`）；每个工具的准确
`inputSchema` 用 `tools` 能力看。

上游 v0.22.0 的 MCP 工具面是 19 个：`batch` 与插件自己的多步 `batch` 能力同名，所以它
没做薄封装（否则会遮掉插件的能力面）；要调上游那个 `batch`，用
`call {"tool": "batch", "arguments": {...}}`。

### batch

`batch` 在一次 MCP 会话里按顺序串行转发，逐项返回 `{index, tool, ok, result|error}`：

- 上限 256 项，超过直接报错，**不静默截断**；请求本身不合法（缺 `calls`、项形状不对、
  项指向插件侧能力）时开跑前就报错；
- `continueOnError` 默认 `true`；`false` 时首个失败项短路并回填 `stoppedAt`；
- **非原子**：已成功的项不回滚。

### 大结果与 blob

结果超过内联上限（900 KiB）时改写成 `<temp>/incoming/<tool>-result.json` 并用 `$blobPath` 交回；
`screenshot` / `render_page` 的图像内容块同样解码成 PNG 走 `$blobPath`。

### 最近文档（state 里的 `/recent`）

`open_document` / `save_document` / `new_document` 调用后，把「最近文档」记进后端 `state`
的 `recent`：`{path, opened_at, root}`，最多 20 条，按时间倒序，同 `path` + `root` 去重置顶。
写不进去也不让主能力失败：只打日志并在返回体里带 `stateWarning`。

## 配置

| 键 | 默认 | 说明 |
|---|---|---|
| `cli_path` | 空 | 空 = 包内 `wordcraft-cli` 优先，再退回 PATH；显式填写必须是可执行文件，无效即报错不回落 |
| `read_roots` | `<插件>/data/read` | 读根数组；留空 = 默认目录（首次启动创建）；显式填写的必须是已存在的绝对目录 |
| `write_root` | `<插件>/data/write` | 写根；留空 = 默认目录；显式填写的必须是已存在的绝对目录 |
| `timeout_ms` | `60000` | 单次上游调用的超时（1..300000） |
| `extra_args` | `[]` | 追加给 `wordcraft-cli mcp` 的参数 |
| `env` | `{}` | 传给子进程的环境变量 |

## 文件边界

插件在把请求交给 `wordcraft-cli` 之前就守住读写根（上游只收得住自己那两个 automation 根，
用户还可能配多个读根）：

- `open_document` 只能开读根（或写根，好让刚存的文档能被重新打开）里的文件；
- `save_document` / `screenshot` 只能写进写根；
- `execute` 的 `file.*` 命令按 `params.path` 同样处理（`file.open` 是读，其余是写）；
- `insert.textFromFile` / `insert.picture` 带 `params.path` 时是读。

相对路径按对应根解成绝对路径再发给上游，所以结果不依赖子进程的工作目录。

会话永远是 `wordcraft-cli mcp --headless --automation-read-root <第一个读根> --automation-write-root <写根>`：
上游 v0.22.0 的 `mcp` 必须拿到那两个根（不给就 exits 2），`--headless` 让会话无窗口。

## 自带 UI 入口与 payload/web

manifest 里 `ui.type = web`、`ui.entry = index.html`，对应 `package/payload/web/index.html`。
这块目录是构建产物（`package/payload/web/` 不入版本库）：`build.sh` 先跑
`scripts/prepare_payload.py` 把上游 `wordcraft-web-0.22.0.zip` 摊平到 `package/payload/web/`，
再把 `package/payload/web/index.html` 里的根绝对资源引用改成相对引用（宿主会注入 `<base href>`）。

`build.sh` 不删这块目录：它是自带 UI（self-hosted UI）项目，没有 `webxui/pages/*.svelte`，
前端模板的 Vite 构建被跳过，`package/payload/web` 保持第 1 步的产物。

## 构建

```sh
# 完整构建：取回并校验 prebuild 资产 → cargo build → out/wordcraft(.exe)
sh build.sh wordcraft 0.1.0 x86_64-pc-windows-msvc

# 不下载任何东西（写一份 index.html 提示页，只编 Rust 桥）：
WORDCRAFT_SKIP_PREBUILD=1 sh build.sh wordcraft 0.1.0 x86_64-pc-windows-msvc
```

`build.sh` 需要 `python3`（或 `python`）跑 `scripts/prepare_payload.py`；没有 `webxui/pages/*.svelte`
时不需要 Node/pnpm。

## prebuild 产物与七牛镜像

上游资产很大（WebASM 站与平台归档各几十 MB），不入版本库：仓库根 `prebuild.json` 把
每个资产的 name / sha256（可选 size）钉死，`scripts/prepare_payload.py` 在构建时取回、
校验并落位（缓存 `.cache/prebuild/v0.22.0/`）：

| 随包路径 | 来源 |
|---|---|
| `package/payload/web/` | `wordcraft-web-0.22.0.zip`（摊平到 payload/web 根、修根绝对引用） |
| `package/payload/bin/wordcraft-cli(.exe)` | Windows 取自 `wordcraft-0.22.0-windows-x64-portable.zip`、Linux 取自 `wordcraft-0.22.0-linux-x86_64.tar.gz`、macOS 取自 `wordcraft-cli-0.22.0-macos-universal.zip` |

`sha256` 来自上游发布的 `SHA256SUMS.txt`（该文件自身的摘要钉在 `prebuild.json` 的
`sums_sha256`），所以**没下载过资产也能先把摘要钉对**；`size` 已由一次 `--pin` 补全
（4 个资产都钉了字节数，构建时 sha256 与 size 都校）。上游换版本时照旧：

```sh
python3 scripts/prepare_payload.py --root . --pin
```

取回顺序：缓存命中 → 七牛镜像（`WORDCRAFT_PREBUILD_BASE`，等于桶的域名，例如
`https://<七牛域名>`）→ 显式打印回退到上游 GitHub release。本机未设置 `WORDCRAFT_PREBUILD_BASE`
时，`prepare_payload.py` 会经回环宿主 API 从 `secret` 核心组 `qiniu` 读取 `domain`（只使用
域名，不打印/落盘凭据）；CI 里没有宿主 API 时仍按原样回退到 GitHub release。镜像缺失时
构建不会静默拿到错误版本：回退会在日志里写清楚。

### 镜像上传（七牛）

同一套文件由 `scripts/prebuild_mirror.py` 镜像到七牛桶的 `prebuild/wordcraft/v0.22.0/`：

凭据（`ak`/`sk`/`bucket`/`domain`）本机从宿主 `secret` 核心组件取（组 `qiniu`，只注入进程环境，
用完即删的 runner）；CI 从 `QINIU_*` secrets 取。两者都不进仓库、不进日志。

```
prebuild/wordcraft/v0.22.0/<资产文件>
prebuild/wordcraft/v0.22.0/SHA256SUMS
prebuild/wordcraft/v0.22.0/manifest.json
```

```sh
# 1) 计划 + 校验（不需要凭据、不需要 qiniu SDK）
python3 scripts/prebuild_mirror.py plan --root .

# 2) 本地镜像布局自检
python3 scripts/prebuild_mirror.py local --root . --out-dir /tmp/mirror

# 3) 真上传 + 回读校验（凭据只从环境变量 / CI secrets 来）
QINIU_ACCESS_KEY=... QINIU_SECRET_KEY=... QINIU_BUCKET=... QINIU_DOMAIN=https://<七牛域名> \
  python3 scripts/prebuild_mirror.py upload --root .

# 4) 只回读校验
QINIU_DOMAIN=https://<七牛域名> python3 scripts/prebuild_mirror.py verify --root .
```

版本目录不可变：`<prefix>/<version>/manifest.json` 已存在时上传会被拒绝，要换内容就发新版本。
工具本身是 `skills/qiniu-prebuild` 的通用 `scripts/qiniu_prebuild.py`（本仓 `scripts/qiniu_prebuild.py`
是它的副本）。CI 由 `.github/workflows/wordcraft-prebuild.yml` 跑 dry-run + 上传；**没配
`QINIU_*` secrets 时上传任务明确跳过并打印缺哪个，不算失败**（dry-run 任务照常跑）。

### 测试

```sh
cargo test                                                    # Rust：桥、薄封装、batch、state、文件边界
python3 -m unittest discover -s scripts/tests -p "test_*.py"  # 构建/镜像脚本（不联网、不需凭据）
```

## 许可与体积

- 上游 WordCraft 的许可与归属见 `package/NOTICE-wordcraft.md`（随包声明）；本插件只分发上游
  未修改的发布产物，不含上游源码。
- 上游许可全文与第三方材料清单随 WebASM 站一起分发在 `payload/web/` 里；拿到产物后以
  `payload/web/` 内的许可文件为准。
- 体积：`.spk` 主要由上游 WebASM 站（几十 MB）与 `wordcraft-cli`（平台归档中抽出，几十 MB）
  构成，两者都在构建期取回，不占版本库。
