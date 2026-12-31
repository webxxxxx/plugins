# GridCraft

把开源电子表格 [storytold/gridcraft](https://github.com/storytold/gridcraft) **v0.20.0** 装进
svcd 的标准 spk 插件：agent 走插件内常驻的 `gridcraft-cli mcp` 会话操作工作簿，人在浏览器里
直接用它自带的 WebASM 站。上游产物不进仓库，构建时按 `prebuild.json` 取回并校验。

- 插件 id：`gridcraft`，版本 `0.1.1`，模式 `service` + `tool`
- 后端：`src/`（Rust，`src/main.rs` 是薄入口，本体在 `src/plugin.rs`）
- 界面：自带 UI（上游 WebASM 站摊平在 `package/payload/web` 根，`ui.type = web`、`ui.entry = index.html`）

## 能力（29 项）

29 项 = 3 个模板能力 + `tools` / `call` / `batch` + **23 个与上游同名的薄封装**。
`package/manifest.json` 的 `capabilities` 与实现逐项一致（有 drift 测试盯着）。

| 能力 | effect | 说明 |
|---|---|---|
| `ping` | read | 模板能力：回显 message |
| `state` | write | 模板能力：load/save/delete/get/set/patch，写插件 data 的 `state/state.json`；`/recent` 记最近工作簿 |
| `bootstrap` | write | 模板能力：安装时排队调用 `turso.migrate`（本项目不建表） |
| `tools` | read | 动态发现上游 MCP 工具面（`tools/list`） |
| `call` | write | 通用透传：`{tool, arguments?, timeout_ms?}` → 上游 `tools/call` |
| `batch` | write | 一次会话里串行转发最多 256 步，逐项返回；**非原子**，`continueOnError` 默认 true |
| `execute_command` | write | 跑任意引擎命令（`command` + `params`） |
| `list_commands` | read | 列出命令 id、标签、参数文档 |
| `list_windows` | read | 列出打开的窗口/工作簿 |
| `inspect_workbook` | read | 工作簿概要：表、区段、表对象、图表、选区、历史 |
| `read_range` | read | 读单元格值（2-D 数组） |
| `write_range` | write | 从某格起写 2-D 数组 |
| `set_cell` | write | 写一个格子 |
| `get_cell` | read | 读一个格子（值/公式/显示文本/样式） |
| `evaluate_formula` | read | 不改表地试算一个公式 |
| `select` | write | 设置选区 |
| `format_range` | write | 批量设格式（粗体、颜色、数字格式等） |
| `insert_chart` | write | 插入图表 |
| `create_table` | write | 把区段变成表对象 |
| `sort_range` | write | 按列排序 |
| `filter` | write | 按列过滤（AutoFilter） |
| `open_workbook` | write | 从读根打开工作簿（成功记 recent） |
| `save_workbook` | write | 保存到写根（成功记 recent） |
| `new_workbook` | write | 新建工作簿（成功记一条未命名 recent） |
| `undo` | write | 撤销 |
| `redo` | write | 重做 |
| `screenshot` | read | 窗口截图：PNG 解码后走 `$blobPath`；上游 v0.20.0 仅桌面控制通道可用 |
| `list_functions` | read | 列出工作表函数与签名 |
| `agent_folders` | read | 本插件允许读写的目录（上游 v0.20.0 还没有该工具，由插件直接回答） |

薄封装的参数就是**上游同名工具的参数**（不再套 `{tool, arguments}`），`inputSchema` 是上游
参数的静态镜像；运行期仍以 `tools` 的返回为准。不暴露 CLI 子命令面（`info` / `convert` /
`cat` / `eval` / `run` / `commands` / `functions`），只走 MCP。

### batch

`batch` 在一个 MCP 会话里按顺序串行转发最多 **256** 项，逐项返回：

- 返回体带 `atomic: false`：**非原子**，已成功的项**不回滚**
- `continueOnError` 默认 `true`（单项失败不中断）；`false` 时首个失败项短路并回填
  `stoppedAt: {index, tool, error}`
- 超过 256 项直接报错（不静默截断）；项只能转发上游 MCP 工具，不能嵌套 `call` / `batch`

### 大结果与 blob

- `screenshot` 的 PNG 解码后写到宿主 temp 的 `incoming/`，按 `$blobPath` 交回
- 超过 900 KiB 的 JSON 结果同样走 blob（`<tool>-result.json`），不撞 1 MiB 控制帧
- 写目录不可写 / PNG 解码失败都返回带目录与原因的可读错误

### 最近工作簿（state 里的 `/recent`）

`open_workbook` / `save_workbook` / `new_workbook` 成功后，插件往后端 `state` 记一条
`{path, opened_at, root}`（同 `path` + `root` 去重并置顶，最多 20 条，不存单元格数据）。
`state` 写失败只打日志并在返回体里带 `stateWarning`，主能力照常成功；`state.json`
缺失或损坏时读作空列表并重建。`state` / `bootstrap` 的语义不变，本项目不用 Turso 数据表。

## 配置

配置写在插件配置副本（JSON）；没写的键用默认值。

| 键 | 默认 | 说明 |
|---|---|---|
| `cli_path` | 空 | 空 = 优先包内 `payload/bin/gridcraft-cli`，再退回 `PATH`；显式填了无效路径即报错（不回落） |
| `read_roots` | `<插件>/data/read` | 有序、已存在的**绝对**目录；留空时首次启动创建默认目录 |
| `write_root` | `<插件>/data/write` | 已存在的**绝对**目录；留空时首次启动创建默认目录 |
| `timeout_ms` | `60000` | 单次上游调用的超时，`1..300000` |
| `extra_args` | `[]` | 追加给 `gridcraft-cli mcp` 的参数 |
| `env` | `{}` | 传给 `gridcraft-cli` 子进程的环境变量 |

配置里写了**相对路径**或不存在的绝对路径会报错，插件**不会**自动创建外部目录。

### 文件边界

插件在把请求交给上游之前守住边界（上游 v0.20.0 自己不拦）：

- `open_workbook` 只能打开读根（或写根，好让刚存的书能重开）里的文件
- `save_workbook` / `screenshot` 只能写进写根
- `execute_command` 的 `file.*` 按 `params.path` 同样处理
- 相对路径按对应根解析成绝对路径再交给上游

越界请求直接拒绝（错误里带解析后的路径与配置键），不会落盘。

配置不合法的六种情形（相对根、不存在的绝对根、`timeout_ms` 越界、`extra_args` 不是数组、
`env` 不是对象、类型不对）都返回点出配置键的可读错误，插件仍能应答 `ping`。

## 自带 UI 入口与 payload/web

上游 WebASM 站直接作为插件界面：

- 静态站摊平在 `package/payload/web` **根**（不是子目录）——宿主会给页面注入
  `<base href="/plugin-ui/<id>/<token>/">`，放子目录会全部 404
- 清单里写 `ui.type = web`、`ui.entry = index.html`（**相对 `payload/web/`**，宿主拼成
  `payload/web/<entry>`）：`web` 是宿主认识的可打开页面类型，`entry` 不带
  `payload/web/` 前缀（带前缀会被再拼一次变成 `payload/web/payload/web/index.html`，
  装好的插件就找不到 UI 入口）。标准形状照 `plugin-tools template --ui web` 生成的那份清单
- `payload/web/index.html` 就是那页入口；`GRIDCRAFT_SKIP_PREBUILD=1` 的开发构建下它是
  一张提示 prebuild 缺失的最小页
- 本项目**不建** `webxui/pages/*.svelte`、不做 Svelte 控制台，构建也**不运行 Vite**：
  页面来自上游 WebASM 站（见 `docs/adr/0001-webasm-site-at-payload-web-root.md`）
- WebASM 站是浏览器内纯前端（打开/保存本地文件），与 agent 的无头 CLI 会话互不打通

## 构建

```sh
sh build.sh gridcraft 0.1.1 x86_64-pc-windows-msvc
```

`build.sh` 的顺序：

1. `python scripts/prepare_payload.py --root . --platform <triple>` —— 取回并校验
   `prebuild.json` 钉住的资产，清空后摊平到 `package/payload/web` 与
   `package/payload/bin/gridcraft-cli(.exe)`，并从 web zip 的 `.ico` 里抽出应用图标写到
   `package/payload/icons/gridcraft.png`
2. 有 `webxui/pages/*.svelte` 时才由 `webxui/build-frontend.sh` 构建前端；本项目没有页面，
   **跳过 Vite 且不删 `package/payload/web`**（那是第 1 步的产物）
3. `cargo build --release --target <triple>` → `out/gridcraft(.exe)`

`GRIDCRAFT_SKIP_PREBUILD=1`：只编 Rust 桥，只写一张最小 `package/payload/web/index.html`
提示页，不下载；此时没有 CLI、没有 WebASM、没有图标，只适合本地开发。

## prebuild 产物与七牛镜像

上游 GridCraft 的发布产物（四平台 CLI 与 WebASM 站）不进仓库：`prebuild.json` 把它们
的 name / sha256 / size 钉死，`scripts/prepare_payload.py` 在构建时取回、校验并落位
（缓存 `.cache/prebuild/v0.20.0/`）。

下载源：七牛镜像优先（`GRIDCRAFT_PREBUILD_BASE`，桶内 prefix `prebuild/gridcraft`），
镜像缺失时**显式**回退上游 GitHub release 并把回退打进日志。基址写完整 scheme，
例如 `GRIDCRAFT_PREBUILD_BASE=http://<CDN 域名>`（CDN 没绑可信证书时 https 过不了
严格校验，用 http 基址）。

同一套文件由 `scripts/prebuild_mirror.py` 镜像到七牛桶的 `prebuild/gridcraft/v0.20.0/`：

```
prebuild/gridcraft/v0.20.0/<资产文件>
prebuild/gridcraft/v0.20.0/SHA256SUMS
prebuild/gridcraft/v0.20.0/manifest.json
```

### 本地自检（不需要凭据、不需要 qiniu SDK）

```sh
# 取回并校验 prebuild.json 钉住的文件，打印上传计划（dry-run）
python3 scripts/prebuild_mirror.py plan

# 把同一套镜像布局写到本地目录，再回读校验一遍
python3 scripts/prebuild_mirror.py local --out-dir .cache/mirror-local
python3 scripts/prebuild_mirror.py verify --domain file:///.../.cache/mirror-local
```

底层的通用上传工具是 `scripts/qiniu_prebuild.py`（照 `skills/qiniu-prebuild` 复制，
只用 Python 标准库）：`--manifest <derived> --dir <assets> --dry-run` 只打印计划，
`--out-dir DIR` 只落盘，真正上传才需要 `qiniu` SDK。

### 真正上传（凭据只从环境变量 / CI secrets 来）

| 环境变量 | 用途 |
|---|---|
| `QINIU_ACCESS_KEY` | 七牛 AccessKey |
| `QINIU_SECRET_KEY` | 七牛 SecretKey |
| `QINIU_BUCKET` | 存储桶名 |
| `QINIU_DOMAIN`（或 `--domain`） | 公网 CDN 基址，用于「版本目录是否已存在」的判断与上传后回读 |

```sh
export QINIU_ACCESS_KEY=... QINIU_SECRET_KEY=... QINIU_BUCKET=...
export QINIU_DOMAIN=https://<你的 CDN 域名>
python3 -m pip install 'qiniu==7.18.0'
python3 scripts/prebuild_mirror.py upload
```

规则：

- **镜像已在七牛上**：`prebuild/gridcraft/v0.20.0/` 的 7 个对象已上传并通过回读校验
  （size / sha256 与 `manifest.json`、`SHA256SUMS`、`prebuild.json` 一致）；构建时设
  `GRIDCRAFT_PREBUILD_BASE=<CDN 基址>` 就命中七牛，不再回退 GitHub release。
- **版本目录不可变**：目标 `prebuild/gridcraft/<version>/manifest.json` 已存在就拒绝
  覆盖，非零退出、一个对象都不写；要换内容就发新版本。
- **上传后回读校验**：逐个下载回去，比对 size / sha256 与 `manifest.json`、
  `SHA256SUMS`、`prebuild.json` 是否一致。
- **域名与凭据不进仓库**：只能在环境变量或 GitHub secrets 里；仓库里不写任何七牛域名。

### CI

`.github/workflows/gridcraft-prebuild.yml`：

- `dry-run`：取回资产、校验摘要、打印计划、写一份本地镜像并检查（不需要凭据）
- `mirror`：从 secrets 取 `QINIU_*`，装 `qiniu==7.18.0`，`upload`（版本已存在会拒绝）

仓库 secrets 里配 `QINIU_ACCESS_KEY`、`QINIU_SECRET_KEY`、`QINIU_BUCKET`（可选
`QINIU_DOMAIN`），可手动触发 `workflow_dispatch` 或由 `prebuild.json` / 脚本变动触发。

### 测试

```sh
cargo test                                   # Rust 侧：配置、CLI 查找、桥、batch、blob、state、manifest 契约
python3 -m unittest discover -s scripts/tests -p "test_*.py"   # python 侧：prebuild / 镜像 / 文档契约
```

## 许可与体积

- 上游 GridCraft 以 **MIT License 或 Apache License 2.0**（任选其一）双许可发布；本插件只
  分发其**未修改**发布产物，归属与商标说明随包在 `package/NOTICE-gridcraft.md`
- 上游许可全文与第三方材料清单随 WebASM 站一起在 `payload/web/`（`LICENSE-MIT`、
  `LICENSE-APACHE`、`NOTICE`、`ATTRIBUTION.md`）
- GridCraft / ArtCraft 的名称与徽标是 ArtCraft Team 的商标，不在开源许可内
- **体积**：上游产物不进版本库，`.spk` 约 67 MB，主要是 WebASM 站（wasm 约 39 MB）与
  `gridcraft-cli`（约 24–27 MB）；缓存 `.cache/prebuild/` 约 143 MB
- 本插件侧代码与脚本由本仓库作者提供
