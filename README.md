# DeckCraft

把 [storytold/deckcraft](https://github.com/storytold/deckcraft) `v0.21.0` 打成标准 svcd 插件
（id `deckcraft`，版本 `0.1.0`）：给 agent 一组稳定的演示文稿能力（Rust 桥 → 包内
`deckcraft-cli` 的**无头** MCP 会话），给人在 svcd 控制台里直接进入 DeckCraft 的 WebASM 编辑器。

- 插件后端：`src/`（Rust，入口 `src/main.rs`），从插件配置副本 JSON 读配置，业务持久化走后端
  `state`（插件 data 的 `state/state.json`）
- 浏览器入口：上游 WebASM 静态站，摊平在 `package/payload/web/` 根，manifest 声明
  `ui = {"type": "web", "entry": "index.html"}`
- 上游产物**不入库**：`prebuild.json` 钉死摘要，构建时按摘要校验后落位（见「构建与 prebuild」）

## 启动与协议（`protocol: 3`）

`package/manifest.json` 声明 `protocol: 3`，所以进程必须说协议 3 的帧：二进制
`u32 len | u32 stream_id | payload`，stream 0 是 JSON-RPC（`svcd.ping` / `svcd.status` /
`tools/call` / `svcd.shutdown`），stream ≥ 1 是 raw。入口因此是
`src/main.rs` 里的 `svcd_plugin::multiplex::serve(context, DeckCraft::new(&context))`，
`DeckCraft` 除 `Plugin` 外还实现 `multiplex::RawPlugin`（本插件不开 `/raw` 订阅，收到 raw 帧
就把那条流干净关掉）。

**不要换成 `webxui_app_runtime::serve`**（那是协议 1 的两个方向按行分帧）：宿主按 manifest 的
`protocol` 切帧，协议对不上就永远读不到 `svcd.ping` 的回复，启动卡在
`start timed out waiting for ready`（票 `9`「deckcraft 安装后启动失败」就是这么来的）。
`tests/protocol_contract.rs` 直接起真二进制按协议 3 帧收发，把 manifest 的 `protocol` 与线上
字节钉成同一个事实。

## 能力表

`effect` 与 manifest 逐项一致（drift 测试盯着）；`effect: read` 的调用在会话坏掉后会在新子进程
里重试一次，`write` 的绝不自动重试。能力总数 **30**（3 模板 + 3 桥 + 24 薄封装，上限 32）。

### 模板能力（由 `webxui-app-runtime` 提供，原样保留）

| 能力 | effect | 说明 |
|---|---|---|
| `ping` | read | 回显 `message`；配置非法时仍应答 |
| `state` | write | `load`/`save`/`delete`/`get`/`set`/`patch`，落盘到插件 data 的 `state/state.json`；`recent` 是它的一段数据 |
| `bootstrap` | write | 安装 hook 里排队调用 `turso.migrate`（本项目不建表、不新增迁移） |

### 桥能力

| 能力 | effect | 说明 |
|---|---|---|
| `tools` | read | 上游 `tools/list`：名称 / 描述 / inputSchema（27 个工具）。运行期以它为准，manifest 里的 `inputSchema` 只是静态镜像 |
| `call` | write | 通用透传 `{tool, arguments?, timeout_ms?}` → 上游 `tools/call`；上游自己的 `batch` 与窗口专属工具都走这里；未知工具名先交叉校验 `tools` 并给近似候选 |
| `batch` | write | 一次会话内按顺序串行转发最多 **256** 步，逐项 `{index, tool, ok, result\|error}`；**非原子**；`continueOnError` 默认 `true`，`false` 时短路并回填 `stoppedAt`；>256 项直接报错不静默截断 |

> 上游也有一个 `batch`，语义是「遇到第一个错误就停」，与插件侧 `batch` **不同义**；上游那个只经
> `call {"tool":"batch"}` 调用（不做同名薄封装，免得遮住插件自己的能力）。

### 薄封装（参数就是上游同名工具的参数，不再套 `{tool, arguments}`）

清单由**无头实测**裁定（详见 `docs/acceptance-0.1.0.md`）：26 个候选里 24 个可用。

| 能力 | effect | 无头可用 | 说明 / 替代路径 |
|---|---|---|---|
| `list_commands` | read | 是 | 上游命令清单（`run_command` 的 `params` 结构由它给出） |
| `run_command` | write | 是 | 按命令 id 执行，如 `file.new` / `file.save` |
| `new_presentation` | write | 是 | 新建文稿；成功后记 `recent` |
| `open_presentation` | write | 是 | 打开文稿（**只能开在读根内**）；成功后记 `recent` |
| `save_presentation` | write | 是 | 保存（相对路径按写根解析）；成功后记 `recent` |
| `export` | write | 是 | 导出 PDF / PNG / pptx / txt / rtf / outline 等（`format` 见 schema） |
| `inspect_document` | read | 是 | 文稿结构（`fonts` / `layouts` / `masters` / …），不带路径，不受根约束 |
| `inspect_slide` | read | 是 | 单页结构（`background` / `shapes` / `layout` / …） |
| `list_presentations` | read | 是 | 打开中的文稿数组 |
| `render_slide` | read | 是 | 渲染单页 → PNG 图像内容块（走 `$blobPath`）；**不写写根** |
| `add_slide` | write | 是 | 加页（可带 `title` / `body` / `layout`） |
| `go_to_slide` | write | 是 | 切到第 `index` 页 |
| `add_shape` | write | 是 | 加形状；`preset` 用 `rect` / `ellipse` / `roundRect` 这类预设名（`rectangle` 会被上游拒） |
| `add_text_box` | write | 是 | 加文本框，回形状 `id` |
| `set_text` | write | 是 | 改形状文本（`id` 来自 `add_text_box` / `inspect_slide`） |
| `insert_picture` | write | 是 | 插入图片（`path` 在读根内，或 `data` base64） |
| `insert_table` | write | 是 | 插入表格（`rows`/`cols` 必填，可带 `data`） |
| `insert_chart` | write | 是 | 插入图表（`categories` + `series`） |
| `select` | write | 是 | 按形状 id 选中 |
| `pointer` | write | 是 | 指针事件序列（与 UI 走同一条路径，无头下也在文稿模型上生效） |
| `select_tool` | write | 是 | 切换工具，`{"tool":"select"}` |
| `key` | write | 是 | 按键（`ArrowRight` 等） |
| `type_text` | write | 是 | 输入文本 |
| `agent_folders` | read | 是 | 上游回报它实际收到的 automation 读/写根（与配置对得上） |

**需要桌面窗口，无头不可用**（不做薄封装，只能经 `call`；报错原样透传）：

| 上游工具 | 实测报错原文 | 替代路径 |
|---|---|---|
| `screenshot` | `screenshot: it needs the open DeckCraft window: open DeckCraft with AI agents on (ArtCraft Launcher › Settings › AI agents) and run \`deckcraft-cli mcp\` without --headless. Use render_slide to see a slide headlessly.` | 用 `render_slide` 出单页 PNG；整篇用 `export` 出 PDF / PNG |
| `call_app` | `` `app.info`: it needs the open DeckCraft window: open DeckCraft with AI agents on (ArtCraft Launcher › Settings › AI agents) and run \`deckcraft-cli mcp\` without --headless `` | 插件只做无头会话：应用级动作请用 `run_command` / `list_commands` |

插件**不连正在运行的 DeckCraft 桌面窗口**（不读 `agents.json` / `agent-connection.json`，不用
`--connect`）：会话永远带 `--headless`。

## 配置

读插件配置副本的 JSON（manifest **不声明** `config` / `configSchema` / `configCheck`，同
WordCraft / GridCraft 的最终形状）。

| 键 | 默认 | 说明 |
|---|---|---|
| `cli_path` | 空 | 空 = 优先包内 `payload/bin/deckcraft-cli(.exe)`，再退回 `PATH`；**显式填写必须是可执行文件，无效即报错不回落** |
| `read_roots` | `<插件>/data/read` | 读根数组（有序、已存在的**绝对**目录）；留空用默认目录（首次启动创建） |
| `write_root` | `<插件>/data/write` | 写根（已存在的**绝对**目录）；留空用默认目录（首次启动创建） |
| `timeout_ms` | `60000` | 单次上游调用的超时，`1..300000` |
| `extra_args` | `[]` | 追加给 `deckcraft-cli mcp` 的参数（必须是字符串数组） |
| `env` | `{}` | 传给子进程的环境变量（必须是对象） |

相对路径或不存在的绝对路径（`read_roots` / `write_root`）即报错并点出配置键，**不自动创建外部
目录**；`timeout_ms` 越界、类型不对同样报出键名。**配置非法时插件照常启动、`ping` 仍应答**，
MCP 类能力返回该配置错误。

## 文件边界：上游守边界，插件只解相对路径

操作员确认的分工（`upstream-plus-resolve`）：

- **边界判定只在上游**：插件把配置的根解成绝对路径**显式**传给上游（每个读根一个
  `--automation-read-root`，写根一个 `--automation-write-root`）。上游的根旗标约束是硬事实：
  根必须已存在；读权与写权互相独立；**不给任何根 = 完全不受限**，所以插件必须显式传根。
- **插件不做越界判定**：越界由上游拒绝，错误原样透传，形如
  `automation path rejected: outside the write root <root>: <path>`、
  `automation filesystem access is not granted: write authority is absent: <path>`。
- **插件只做路径解析**：请求里相对的 `path` 按对应的根解成绝对路径后再发给上游（读类按第一个
  读根、写类按写根），结果不依赖子进程的工作目录。
- `open_presentation` 只能开在**读根**内；`save_presentation` / `export` 只能写**写根**；
  `inspect_document` / `inspect_slide` 这类不带路径的命令读的是打开中的文稿，根约束不覆盖它们。
- 上游的系统字体扫描与 app 自己的恢复目录是固定路径，不受根约束（记录在案，不算缺陷）。

## 浏览器入口与 `payload/web`

- UI 就是上游 WebASM 静态站（`deckcraft-web-0.21.0.zip`），摊平到 `package/payload/web` **根**：
  入口文件就是 `payload/web/index.html`（即 `package/payload/web/index.html`）。
- `ui = {"type": "web", "entry": "index.html"}`：`entry` 相对 `payload/web/` 且**不带前缀**；
  `type` 必须是 `web`，用 `static` 打包器能过但宿主不认（安装后没有可点的界面）。
- 为什么要摊平：宿主打开插件界面时会注入 `<base href="/plugin-ui/<id>/<token>/">`，站放在子目录
  里会全部 404。摊平时脚本会核对 `index.html` 的资源引用，遇到根绝对路径改写成相对并记进日志
  （v0.21.0 实测全是相对路径，无需改写）。
- 缺 WebASM 树时（`DECKCRAFT_SKIP_PREBUILD=1`）`scripts/prepare_payload.py` 写出纯手写的最小
  静态提示页，`ui.entry` 不 404。
- WebASM 站是浏览器内纯前端（打开/保存本地文件），与 agent 的无头 CLI 会话**互不打通**（不共享
  进程、不做控制端口桥接），只共享同一份配置里的读写根约定。

## 构建与 prebuild

```
sh build.sh deckcraft 0.1.0 <platform>      # build.json 里的命令形状，运行时不依赖 Node/pnpm
```

`build.sh` 的顺序固定：

1. `scripts/prepare_payload.py` —— 取回并校验 `prebuild.json` 钉住的资产，清空后落位
   `package/payload/web`（摊平）与 `package/payload/bin/deckcraft-cli(.exe)`；
2. 前端步骤：**没有** `webxui/pages/*.svelte` 时只跳过 Vite，**不删** `package/payload/web`
   （模板原本的 `rm -rf` 会删掉自带 UI，已修掉）；`WEBXUI_NO_WEB_UI=1` 与 `.workbench/project.json`
   的 `headless` 判定保留；
3. `cargo build --release --target <platform>` → 拷到 `out/{name}`（`build.json` 未改）。

`scripts/prepare_payload.py`（Python 3.8+，仅标准库；`--root` / `--platform` / `--prebuild` / `--pin`）：

- 下载源顺序：`.cache/prebuild/<version>/<asset>` 命中即用 → `$DECKCRAFT_PREBUILD_BASE/prebuild/deckcraft/<version>/<asset>`
  → 缺失时**显式**回退上游 GitHub release 并在日志打印回退（不让构建静默拿到错误版本）。
  域名只经 `DECKCRAFT_PREBUILD_BASE` / `--domain` 提供，**不进仓库**。
- 校验 `sha256` 与 `size`（`size` 缺席时至少校 sha256），不符即失败、不落位、不出包，并列出不符项。
- `--pin`：逐资产核对上游 `SHA256SUMS.txt`（自身摘要也钉在 `prebuild.json`）并回写 `sha256` / `size`；
  核对不过就不写。
- `DECKCRAFT_SKIP_PREBUILD=1`：跳过下载与落位，只写最小提示页（仍然编 Rust 后端）。

### 七牛 prebuild 镜像

```
python scripts/prebuild_mirror.py manifest [--out FILE]   # 从 prebuild.json 派生上传清单（离线）
python scripts/prebuild_mirror.py plan                    # 取回 + 校验 + dry-run（无凭据、不联网到七牛）
python scripts/prebuild_mirror.py local --out-dir DIR     # 写本地镜像布局
python scripts/prebuild_mirror.py upload                  # 真上传（要凭据）；版本目录已存在即非零退出
python scripts/prebuild_mirror.py verify                  # 只回读校验
python scripts/qiniu_prebuild.py --manifest … --dry-run   # 通用工具（照 skills/qiniu-prebuild 的一个副本）
```

目标布局 `prebuild/deckcraft/v0.21.0/{<四个资产>, SHA256SUMS, manifest.json}`；**版本目录不可变**
（`manifest.json` 已存在就非零退出、一个对象都不写）；上传后逐对象回读比 `size` + `sha256`，并核对
`manifest.json` / `SHA256SUMS` 的 `version` / `prefix` / `files` 集合与本地 manifest 完全一致。

凭据边界：域名只经 `DECKCRAFT_PREBUILD_BASE` / `--domain`；密钥只经宿主 `secret` 组 `qiniu` 注入的
环境变量或 CI secrets（`QINIU_ACCESS_KEY` / `QINIU_SECRET_KEY` / `QINIU_BUCKET` / `QINIU_DOMAIN`）。
`.github/workflows/deckcraft-prebuild.yml` 的 dry-run 任务不需要凭据；**没配 `QINIU_*` secrets 时
上传任务明确跳过并打印缺哪个，不算失败**。

## 许可与体积

- 随包声明：`package/NOTICE-deckcraft.md`（上游 `v0.21.0` 的 MIT 与 Apache-2.0 正文逐字、上游
  NOTICE 的商标段原文、来源 URL 与版本号）。
- 上游产物**不 vendor**：`package/payload/web/`、`package/payload/bin/`、`.cache/` 都在 `.gitignore`
  里；构建时按 `prebuild.json` 的摘要校验后取回。所以 `.spk` 有 180 MB 级（WebASM 站 ~110 MB
  解包 + `deckcraft-cli` ~100 MB），仓库本身只有几十 KB 的桥代码与脚本。
- WebASM 站内的 `LICENSE-*` / `NOTICE` / `README.md` / `HOSTING.md` 随站一起分发，构成合规材料。

## 测试

```
cargo test                                                        # 142 个用例（含真 CLI 的端到端链路）
python -m unittest discover -s scripts/tests -p "test_*.py"       # 72 个用例（离线，不需凭据）
python scripts/headless_probe.py --cli package/payload/bin/deckcraft-cli.exe \
    --read-root .probe/read --write-root .probe/write --json probe.json   # 无头实测（重跑裁定依据）
```

`tests/e2e_real_cli.rs` 与 `tests/self_hosted_ui.rs` 需要 `scripts/prepare_payload.py` 落位过的
`package/payload/`；没落位时它们跳过并打一行说明。其余用例用 `tests/fixtures/fake_cli.rs`（stdlib
替身，`cargo test` 会把它编出来）覆盖握手 / 重试 / 超时 / 崩溃 / blob / 边界语义。

## 验收记录

- 实测记录（上游摘要与归档布局、`build.sh` 日志、`.spk` 内容清单、26 个候选的逐个无头实测结论、
  端到端链路、错误语义对照表、未验证风险）：**`docs/acceptance-0.1.0.md`**
- 决策记录：`docs/adr/0001-deckcraft-prebuild-and-ui.md`
- 术语表：`GLOSSARY.md`

## 目录

```
src/                        Rust 后端（桥、配置、会话、blob、最近文稿）
tests/                      集成测试（含假 CLI 夹具）
scripts/                    prepare_payload.py / prebuild_mirror.py / qiniu_prebuild.py / headless_probe.py
scripts/tests/              上面脚本的离线单测
package/manifest.json       插件声明（capabilities / ui / icons / exec）
package/NOTICE-deckcraft.md 归属与许可
package/payload/            构建产物（不入库）：web/（WebASM 站摊平）、bin/（后端与上游 CLI）、icons/
prebuild.json               上游资产的名字 / sha256 / size
webxui/                     标准工程自带的前端模板（本项目不用它构建页面；WebASM 站才是入口）
```
