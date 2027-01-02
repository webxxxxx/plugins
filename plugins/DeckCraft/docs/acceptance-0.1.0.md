# DeckCraft 0.1.0 验收记录

本文件是需求 `deckcraft-req-0001`（effort 同名）的实测记录：上游版本锚点、build 与装箱产物、
无头实测裁定、端到端链路、错误语义与配置边界的可复现证据。所有命令都在仓库根执行。

- 插件版本：`0.1.0`（`package/manifest.json` / `Cargo.toml` / `changelog.json` 一致）
- 上游版本：`v0.21.0`（`storytold/deckcraft`），摘要钉死在本仓 `prebuild.json`
- 平台：`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`

## 1. 上游资产与摘要（票 2）

`prebuild.json` 最终内容：

| 资产 | sha256 | size（字节） | 来源 |
|---|---|---|---|
| `deckcraft-web-0.21.0.zip` | `d23f0dc62b087b09fbed2c8cecd2428117efda5f81abfc7efac32fb8e168ef62` | 26288979 | 本地下载并 `certutil -hashfile` 核对，字节数与 size 一致 |
| `deckcraft-0.21.0-windows-x64-portable.zip` | `9944088af847e7a94fba365bc5665849037db074f34556d161e3612ceb1a1661` | 137621570 | 本地下载并核对（sha256 与 `SHA256SUMS.txt` 一致） |
| `deckcraft-0.21.0-linux-x86_64.tar.gz` | `d2a1687892d614aa22e727b9b90d459ce563fc2709c7a3f47462cf70e164a65e` | 137773799 | size 取自 release 资产的 `Content-Length`（精确字节）；sha256 与 `SHA256SUMS.txt` 一致（该文件本地已下载并核对） |
| `deckcraft-cli-0.21.0-macos-universal.zip` | `a757ee8e2c6abbe29ceff53d4b2945511dd8a2bb27c3772d4602fab63fb082a3` | 98293888 | 同上 |
| `SHA256SUMS.txt` | `6e0088a2005db2dd2f00e949de6aa89651b433e1a4901b32e6e00ac934fe9788` | — | 本地下载并核对，`sums_sha256` 与上表四个摘要逐条吻合 |

`release_base` = `https://github.com/storytold/deckcraft/releases/download/v0.21.0`（取自 release 资产链接）。

> 说明：Linux / macOS 归档在本机网络条件下没能下完（单个 130 MB 级），它们的 `size` 用 release
> 资产的 `Content-Length`（精确字节数，非 MB 四舍五入）确定，`sha256` 与本地已下载的
> `SHA256SUMS.txt` 逐条对齐。在有带宽的机器上跑 `python scripts/prepare_payload.py --pin`
> 会把这三份重新下载、二次核对并回写同一组数值（逻辑已被离线夹具单测覆盖）。

### web zip 的目录与引用核对

- 顶层目录名：`deckcraft-web-0.21.0/`（`scripts/prepare_payload.py` 摊平时剥掉它）
- `index.html` 的资源引用（全部相对，**无需改写**，因此构建日志里没有改写记录）：

  | 引用 | 落到 `payload/web/` 下 |
  |---|---|
  | `./deckcraft-b8fcbb36ecec0385.ico` | `deckcraft-b8fcbb36ecec0385.ico` |
  | `./deckcraft-web-198cfe667568c801.js` | `deckcraft-web-198cfe667568c801.js` |
  | `./snippets/eframe-d31a8450ea12dfc1/inline0.js` | `snippets/eframe-d31a8450ea12dfc1/inline0.js` |
  | `./deckcraft-web-198cfe667568c801_bg.wasm` | `deckcraft-web-198cfe667568c801_bg.wasm` |

- 摊平后成员 12 个，`package/payload/web/index.html` 就在 `payload/web` 根上。
- 上游 app 图标：`deckcraft-web-0.21.0/deckcraft-b8fcbb36ecec0385.ico`，未修改地放在
  `package/payload/icons/deckcraft.ico`，manifest 声明 `icons.ico`。

### CLI 成员路径（按归档枚举确定）

- Windows（`zip`）：`deckcraft-0.21.0-windows-x64-portable/deckcraft-cli.exe`（99966320 字节）
  → 落位成 `package/payload/bin/deckcraft-cli.exe`
- Linux（`tar.gz`）/ macOS（`zip`）：`prepare_payload.py` 按 **basename 精确匹配** `deckcraft-cli`
  枚举归档成员（不猜目录层级）；这两份归档未在本机下完，其成员名以归档枚举结果为准。
- 插件自己的后端二进制 `payload/bin/deckcraft(.exe)` 不在清空范围内，与上游 CLI 共存。

## 2. 构建与装箱（票 3）

`sh build.sh deckcraft 0.1.0 x86_64-pc-windows-msvc` 的实际顺序（`tests/build_script.rs` 逐条断言）：

1. `[prepare_payload] prebuild cache hit: .cache/prebuild/v0.21.0/deckcraft-web-0.21.0.zip`
2. `[prepare_payload] prebuild verified deckcraft-web-0.21.0.zip (26288979 bytes, sha256 d23f0dc62b08…)`
3. `[prepare_payload] prebuild verified deckcraft-0.21.0-windows-x64-portable.zip (137621570 bytes, sha256 9944088af847…)`
4. `[prepare_payload] prebuild flattened 12 web member(s) from deckcraft-web-0.21.0.zip to package/payload/web`
5. `[prepare_payload] prebuild placed package/payload/bin/deckcraft-cli.exe <- deckcraft-0.21.0-windows-x64-portable.zip:deckcraft-0.21.0-windows-x64-portable/deckcraft-cli.exe`
6. `WebXUI headless/no-page project: skipping frontend build (Node/pnpm not required); keeping package/payload/web as prepared`
7. `cargo build --release --target x86_64-pc-windows-msvc` → `cp target/x86_64-pc-windows-msvc/release/deckcraft.exe out/deckcraft.exe`

`build.json` 未改（`["sh","build.sh","{name}","{version}","{platform}"]` + `artifact: out/{name}`）。

### `.spk` 内容清单

`plugin-tools build --dir . --platform x86_64-pc-windows-msvc --out out/deckcraft-0.1.0.spk`：

```
manifest.json
NOTICE-deckcraft.md
payload/bin/deckcraft-cli.exe
payload/bin/deckcraft.exe
payload/icons/deckcraft.ico
payload/web/.htaccess
payload/web/HOSTING.md
payload/web/LICENSE-APACHE
payload/web/LICENSE-MIT
payload/web/NOTICE
payload/web/README.md
payload/web/_headers
payload/web/deckcraft-b8fcbb36ecec0385.ico
payload/web/deckcraft-web-198cfe667568c801.js
payload/web/deckcraft-web-198cfe667568c801_bg.wasm
payload/web/index.html
payload/web/snippets/eframe-d31a8450ea12dfc1/inline0.js
```

- 必含项逐条核对：`payload/web/index.html` ✔、整棵 WebASM 资源 ✔、`payload/bin/deckcraft-cli.exe` ✔、
  `payload/bin/deckcraft.exe` ✔、`manifest.json`（含 `ui` 与 `capabilities`）✔、`NOTICE-deckcraft.md` ✔
- 必不含项逐条核对：`src/`、`target/`、`out/`、`.cache/`、`webxui/`、`node_modules/`、`.gitkeep` —— 均不在包里 ✔
- `plugin-tools check out/deckcraft-0.1.0.spk`：`DeckCraft 0.1.0` / `id: deckcraft` /
  `platform: x86_64-pc-windows-msvc (host match: yes)` / `files: 16` / `signature: missing`（未签名）
- 包的 `manifest.json` 里 `ui = {"type":"web","entry":"index.html"}`、`capabilities` 30 项

### 自带 UI 入口

- `ui.type = web`（不是 `static`）、`ui.entry = index.html`（相对 `payload/web/`，不带路径前缀）
- 入口页在 `payload/web` **根**（`payload/web/deckcraft-web-0.21.0/index.html` 不存在）
- 入口页所有 `src`/`href` 都是相对路径，且引用的文件都在 `payload/web` 下存在 ——
  宿主注入 `<base href="/plugin-ui/deckcraft/<token>/">` 后逐个请求都落在同一目录树里，无 404
  （`tests/self_hosted_ui.rs` 逐个引用核对）
- `DECKCRAFT_SKIP_PREBUILD=1` 时写出纯手写最小提示页 `payload/web/index.html`
  （`<html>` + 「`DECKCRAFT_SKIP_PREBUILD=1` / WebASM 站未包含，请构建 prebuild」），
  `ui.entry` 仍可打开（`tests/self_hosted_ui.rs` 的占位页断言）

## 3. 无头实测（票 7，薄封装清单的裁定依据）

会话形态：`deckcraft-cli.exe mcp --headless --automation-read-root <read> --automation-write-root <write>`
（可复现：`python scripts/headless_probe.py --cli package/payload/bin/deckcraft-cli.exe --read-root .probe/read --write-root .probe/write --json probe.json`）

- MCP `initialize` 协商到的 **协议版本：`2025-06-18`**（插件请求同版本，上游应答同版本）
- `tools/list` 报 **27** 个工具；`tools` 能力返回的数量与上游一致
- `run_command` 的 `params` 结构由 `list_commands` 给出（每个命令带 `id` / `label` / `menu` / `params`
  摘要），例如 `file.new` 的 `params` 为 `{theme?: name, template?: …}`

### 26 个候选的逐个实测结论

| 候选 | 结论 | 实测返回 / 报错原文（截断处用 …） |
|---|---|---|
| `list_commands` | 可用 | 回命令清单（`file.new` / `file.open` / … 每项带 `id`/`label`/`params`） |
| `run_command` | 可用 | `{"document": 0, "slides": 1}`（`command: "file.new"`）；无效 id 时回 ``unknown command `probe` `` |
| `new_presentation` | 可用 | `{"document": 1, "slides": 1}` |
| `open_presentation` | 可用 | `{"damagedMedia": [], "document": 2, "slides": 2, …}`（只能开在读根内的文件；越界回 `automation path rejected: outside the read roots <root>: <path>`） |
| `save_presentation` | 可用 | `{"bytes": 24270, "path": "<写根>/probe.pptx"}` |
| `export` | 可用 | PDF `{"bytes": 83147, "path": "<写根>/probe.pdf"}`；PNG `{"files": ["<写根>/probe.png"]}` |
| `inspect_document` | 可用 | 回 `dirty`/`fonts`/`layouts`/`masters`/… 结构 |
| `inspect_slide` | 可用 | 回单页结构（`background`/`shapes`/`layout`/…） |
| `list_presentations` | 可用 | 回打开中的文稿数组（含 `index`/`path`/`title`/`active`） |
| `render_slide` | 可用 | 图像内容块 `<image image/png 15128 base64 chars>` + `{"height":540,"slide":0,"width":960}`；**不写写根**（只回内容块），故 `effect: read` 成立 |
| `add_slide` | 可用 | `{"id": 260, "index": 1}` |
| `go_to_slide` | 可用 | `{"index": 0}` |
| `add_shape` | 可用 | `{"id": 264}`（`preset: "rect"` / `"ellipse"` / `"roundRect"` 均可；`preset: "rectangle"` 回 `invalid parameters for \`shape.insert\`: unknown preset \`rectangle\``） |
| `add_text_box` | 可用 | `{"id": 263}` |
| `set_text` | 可用 | `null`（成功）；无效 id 回 `invalid parameters for \`text.set\`: no such shape` |
| `insert_picture` | 可用 | `{"id": 270}`（`path` 指向读根内的 PNG）；缺参数回 `invalid parameters for \`insert.picture\`: missing \`path\` or \`data\`` |
| `insert_table` | 可用 | `{"id": 267}` |
| `insert_chart` | 可用 | `{"id": 268}` |
| `select` | 可用 | `{"selected": []}`（`ids` 给已存在的形状 id 时回选中集合） |
| `pointer` | 可用 | `{"result": null, "selection": {…}}` |
| `select_tool` | 可用 | `{"tool": "select"}`；无效名回 ``unknown tool `probe` `` |
| `key` | 可用 | `{"handled": true}` |
| `type_text` | 可用 | `{"handled": false}` |
| `screenshot` | **无头不可用** | `screenshot: it needs the open DeckCraft window: open DeckCraft with AI agents on (ArtCraft Launcher › Settings › AI agents) and run \`deckcraft-cli mcp\` without --headless. Use render_slide to see a slide headlessly.` |
| `call_app` | **无头不可用** | `` `app.info`: it needs the open DeckCraft window: open DeckCraft with AI agents on (ArtCraft Launcher › Settings › AI agents) and run \`deckcraft-cli mcp\` without --headless `` |
| `agent_folders` | 可用 | `{"read_folder": "<read>", "write_folder": "<write>"}` —— 与配置里的根对得上 |

结论：**薄封装 24 个**（26 个候选减去 `screenshot` 与 `call_app`，下面统一写「24 个薄封装」）；
两个窗口专属工具只保留经 `call` 的可达性（`call` 报什么就透传什么），README 能力表逐项标注「需要桌面窗口，无头不可用」与替代路径
（`render_slide` 出图、`export` 出 PDF/PNG）。上游第 27 个工具 `batch` 与插件侧 `batch` 同名，
不做薄封装，只能经 `call` 调用。

能力总数：3 模板 + 3 桥 + 24 薄封装 = **30**（上限 32）。

### 端到端链路（`tests/e2e_real_cli.rs`，真实无头会话）

`tools`（27）→ `new_presentation` → `add_slide` → `add_text_box` → `set_text` →
`insert_table` → `insert_chart` → `save_presentation {"path":"e2e.pptx"}`（相对路径按写根解成绝对）→
`export` PDF（`%PDF` 开头）/ PNG（PNG 魔数）→ 把 pptx 复制进读根后 `open_presentation`（回 `slides >= 2`）→
`inspect_document`（回 `layouts` 等结构）→ `list_presentations` / `agent_folders`（回配置的读写根）。

`state` 的 `recent`：`new_presentation` / `save_presentation` / `open_presentation` 后写入，
最多 20 条、按时间倒序、同 `path` + `root` 去重置顶（`tests/state_contract.rs` +
`tests/e2e_real_cli.rs` 的 `the_recent_list_follows_new_open_save_and_stays_within_twenty`）。

## 4. 错误语义（票 4 / 票 5 / 票 6）

| 场景 | 可复现证据 |
|---|---|
| 越出读/写根 | 上游拒绝原样透传：`automation path rejected: outside the read roots <root>: <path>`；越界写请求不落盘、也不建外部目录（`tests/e2e_real_cli.rs::an_out_of_root_write_is_refused_by_the_upstream_with_a_readable_error`） |
| 根不存在 / 相对路径 | 报错点出配置键（`read_roots` / `write_root`），不自动创建外部目录（`tests/config_contract.rs`） |
| 包内 CLI 缺失 / `cli_path` 无效 | 插件照常启动、WebASM 可用；MCP 能力报错并列出查过的候选路径与 `DECKCRAFT_SKIP_PREBUILD` 指路（`tests/cli_lookup.rs`、`tests/mcp_bridge.rs::a_missing_cli_names_the_config_key_the_bundled_path_and_how_to_restore_it`） |
| 握手失败 / 版本不匹配 | 报错含握手阶段与上游 stderr 摘要（`tests/mcp_bridge.rs`：`handshake-fail` / `bad-protocol` / `exit-on-initialize`） |
| 子进程崩溃 / 管道断 | 只读调用在新子进程重试一次；写类不重试并提示「未自动重试 … 可能已执行」（`tests/mcp_bridge.rs`：`retry-read` / `retry-write` / `restart`） |
| 调用超时 | 不重试，报错含 `timeout_ms` 与能力名（`tests/mcp_bridge.rs::a_timeout_names_the_capability_and_timeout_ms_and_is_never_retried`） |
| `call` 传未知工具名 | 交叉校验 `tools`，报错列出近似候选（`tests/capabilities_contract.rs`、`tests/mcp_bridge.rs`） |
| 上游非法 JSON | 报错并附截断原文（`tests/mcp_bridge.rs::invalid_json_from_upstream_is_an_error_with_the_offending_text`） |
| 结果 > 900 KiB | 改写成 `<temp>/incoming/<tool>-result.json` 走 `$blobPath`（`tests/blob_contract.rs`） |
| 图像解码失败 / temp 不可写 | 报错含写入目录与原因（`tests/blob_contract.rs`） |
| `batch` 部分失败 | `continueOnError` 默认 `true`：逐项返回并标出失败项序号/工具/错误；`false`：短路并回填 `stoppedAt`；>256 项直接报错不静默截断（`tests/capabilities_contract.rs`） |
| `state.json` 损坏 / state 写失败 | 读作空列表并重建；写失败只在返回体带 `stateWarning`，主能力照常成功（`tests/state_contract.rs`） |
| 插件停止 | 会话 Drop 会 kill + wait，不留孤儿 `deckcraft-cli`（`tests/mcp_bridge.rs::the_bridge_never_leaves_a_child_process_behind_when_dropped`，Windows 上用 `tasklist` 复查 pid） |
| 上游资产摘要不符 / 镜像缺失 | 构建失败并列不符项；镜像缺失时显式回退上游 release 并在日志打印（`scripts/tests/test_prepare_payload.py`） |

## 5. 测试命令与结果

```
cargo test
  lib 单元测试           12 passed   （state / roots）
  blob_contract         13 passed
  build_script           4 passed
  capabilities_contract 20 passed
  cli_lookup             8 passed
  config_contract       10 passed
  e2e_real_cli           6 passed   （本次跑在「包内 CLI 未落位」的跳过分支上，见 §7）
  manifest_contract     10 passed
  mcp_bridge            22 passed
  self_hosted_ui         5 passed   （本次 payload/web 是 SKIP_PREBUILD 提示页，见 §7）
  state_contract        19 passed
  wrappers_contract     13 passed
  （合计 142 passed / 0 failed）

python -m unittest discover -s scripts/tests -p "test_*.py"
  Ran 72 tests … OK
    test_prepare_payload  21  test_prebuild_mirror  17
    test_qiniu_prebuild    8  test_docs_contract    26
```

`e2e_real_cli` 与 `self_hosted_ui` 需要包内 CLI / `payload/web`（`scripts/prepare_payload.py`
落位过）；没落位时它们跳过并打一行说明，其余用例不依赖网络与上游资产。

装箱与镜像的可重跑命令（本机实跑过的前两条）：

```
sh build.sh deckcraft 0.1.0 x86_64-pc-windows-msvc          # 真实构建（走缓存里的上游资产）
DECKCRAFT_SKIP_PREBUILD=1 sh build.sh deckcraft 0.1.0 x86_64-pc-windows-msvc   # 只编 Rust + 写最小提示页
plugin-tools build --dir . --platform x86_64-pc-windows-msvc --out out/deckcraft-0.1.0.spk
plugin-tools check out/deckcraft-0.1.0.spk
python scripts/prebuild_mirror.py manifest --out upload-manifest.json           # 离线，派生上传清单
python scripts/prebuild_mirror.py local --out-dir mirror-out                   # 离线，写本地镜像布局
python scripts/prebuild_mirror.py upload                                       # 真上传（要 QINIU_* 凭据，本机未跑）
```

## 6. 未能在本机验证的风险

1. Linux / macOS 两份归档未在本机下载完成：它们的成员路径（`deckcraft-cli` 的确切位置）没被真实
   枚举过，`size` 取自 release 资产的 `Content-Length`。落位逻辑按 basename 枚举（不猜层级），
   并有 zip / tar.gz 两种归档的离线夹具单测；在有带宽的机器上跑一次 `--pin` + `build.sh` 即可闭环。
2. 三个非本机平台（linux-gnu / macOS 两种）的 `.spk` 没有实跑打包（本机只有 Windows 目标）；
   四个三元组的平台矩阵已在 `.plugin.json` 与 `prebuild.json` 落位。
3. 七牛真上传没跑（操作员侧凭据未就位）：离线子命令（`manifest` / `plan` / `local` / `verify`）与
   单测已覆盖，`upload` 的版本目录不可变与回读校验由假上传器单测覆盖。
4. 浏览器侧 WebASM 站没有在宿主控制台里实机点开过（本机没有运行中的 svcd 控制台可装包）；
   入口自查改为静态核对：入口在 `payload/web` 根、引用全相对且引用的文件都在树里。

## 7. G4 前质量复核（合并后的主工作区，独立重跑）

不依赖票面结论，在项目主工作区从头重跑一遍。

| 命令 | 结果 |
|---|---|
| `cargo test` | **142 passed / 0 failed**（12 单元 + 130 集成），零编译告警 |
| `python -m unittest discover -s scripts/tests -p "test_*.py"` | `Ran 72 tests … OK` |
| `cargo build --release --target x86_64-pc-windows-msvc`（由 `tests/build_script.rs` 经 `sh build.sh` 触发） | 成功，产出 `out/deckcraft.exe`；日志顺序 `prepare_payload → skipping frontend build → cargo build` |
| `python scripts/prepare_payload.py --root . --platform x86_64-pc-windows-msvc` | 非零退出（预期路径）：七牛镜像 `http://spk.webx.xin/prebuild/deckcraft/v0.21.0/…` 404 → 显式回退 GitHub release → 下载主机被本机网络拒绝；**没有清空 payload、没有落任何字节**（校验先于清空） |

本轮修掉的缺陷（见提交记录）：

1. `tests/self_hosted_ui.rs::every_asset_reference_in_the_entry_page_is_relative` 在工作区只有
   `DECKCRAFT_SKIP_PREBUILD` 提示页时**假红**：提示页按 spec 就是纯手写、不引任何外部资源，「入口页
   至少要引用一个脚本/样式」只对真 WebASM 站成立。改为先按提示页标记判类（`is_placeholder`），提示页
   跳过并打一行说明；新增 `the_placeholder_marker_the_guard_looks_for_is_the_one_prepare_payload_writes`
   把「Rust 侧判据 == `scripts/prepare_payload.py` 写进提示页的标记」钉成断言 —— 以后改提示页文案
   会让它先红，不会让真站的逐引用核对被默默跳过。
2. `docs/acceptance-0.1.0.md` §5 的用例计数与 `tests/` 实际不符（把 12 个 lib 单元测试记成了
   `config_contract`，README 的用例数也跟着少一个）—— 已按实跑结果重写；
   `tests/config_contract.rs` 一处 `unused_mut` 告警清掉，测试构建零告警。

### 本轮没能重跑的证据（环境限制，不是实现缺陷）

- 本机没有 `.cache/prebuild/v0.21.0/` 的上游资产；`github.com` 可达但 release 下载主机
  （`release-assets.githubusercontent.com`）被本机网络拒绝；七牛镜像域名 `spk.webx.xin` 可达，
  但 `prebuild/deckcraft/v0.21.0/` 还没上传（资产与 `manifest.json` 都 404）。因此**不带
  `DECKCRAFT_SKIP_PREBUILD` 的真 `build.sh` 在本机跑不完**：`package/payload/web` 目前只有提示页、
  `package/payload/bin/deckcraft-cli.exe` 不存在，于是 `tests/e2e_real_cli.rs` 的 6 个用例跑在跳过
  分支上、`tests/self_hosted_ui.rs` 核对的是提示页而不是 WebASM 站。
- 后果与下一步：出 `.spk` 需要构建环境能下到上游资产，或先用操作员凭据把 §1 的四个资产 +
  `SHA256SUMS` + `manifest.json` 传到七牛镜像（`python scripts/prebuild_mirror.py upload`，要
  `QINIU_*`）再构建。完整构建成功后再跑一次 `cargo test`，`e2e_real_cli`（27 工具面 / 端到端链路 /
  越界写不落盘 / `recent`）与 `self_hosted_ui`（真站引用全相对且都在树里）才会落到实跑分支上。
- §6 的四条风险本轮同样没有新证据（Linux / macOS 归档成员路径、三个非本机平台打包、七牛真上传、
  宿主控制台里点开 WebASM 站）。

## 8. 票 9「deckcraft 安装后启动失败」的修复记录

**现象（宿主日志 `d:\svcd\logs\svcd.log`，2027-01-02T12:00Z 段）**：0.1.0 的 `.spk` 装好后启动，
30 秒后 `ERROR svcd deckcraft: start timed out waiting for ready (state=Stopping pid=Some(8112)
ping_id=1 stdin=closed frames=attached start_deadline=None)`，连续 5 次失败后插件被置为 `failed`；
同一批日志里还有 `ERROR svcd raw plugin_eof: plugin=deckcraft stream=0 total=32 (reactor)`。

**根因**：`package/manifest.json` 声明 `protocol: 3`（协议 3 的帧是二进制
`u32 len | u32 stream_id | payload`），而 `src/main.rs` 用的是协议 1 的行式
`webxui_app_runtime::serve`（两个方向按 `\n` 分帧）。宿主按 manifest 的 `protocol` 切帧，
发给插件的二进制 `svcd.ping` 帧里没有换行，插件的行读取就永远阻塞 → 不回就绪探测 → 启动超时。
旁证两条：① 安装目录里 `<plugin>/data/read` 与 `data/write` 已被创建（`DeckCraft::new` 跑完了，
进程不是崩溃）；② 已安装的 19 个插件里只有 `deckcraft` 与 `wordcraft` 是 `protocol: 3`，也正是
仅有的两个卡在 ready 的，其余 17 个 `protocol: 1` 的插件全部正常就绪。

**修法（spec 钉住的 `protocol: 3` 不动，改实现去对齐 manifest）**：

- `src/main.rs` 改用 `svcd_plugin::multiplex::serve`，收发协议 3 的二进制帧；
- `src/plugin.rs` 为 `DeckCraft` 实现 `multiplex::RawPlugin`（本插件不开 `/raw` 订阅，收到 raw 帧就
  `out.close(stream)`，让订阅端拿到干净的关闭）；
- 新增 `tests/protocol_contract.rs`（5 个用例）：起 `cargo test` 编出的**真二进制**，按协议 3 帧发
  `svcd.ping` / `tools/call ping` / 未知能力 / `svcd.shutdown`，断言 manifest 的 `protocol` 与线上
  字节一致。修前这 5 个用例红（4 个失败：等不到帧、进程不退出），修后全绿且 0.06 s 内完成。

**验证**：`cargo test` 见 §9；`cargo build --release --target x86_64-pc-windows-msvc` 通过。
宿主侧的真实重装（重新出 `.spk` → 装 → 启动）本机没有可用的 svcd 控制台，尚未实跑：宿主日志的
`start timed out waiting for ready` 不再出现与否，需要在有控制台的环境里装一次 0.1.1 复核。

## 9. 票 9 修复后的测试结果

```
cargo test                      # 147 passed / 0 failed（142 + 新增 protocol_contract 5）
  lib 单元                12 passed        blob_contract        13 passed
  build_script             4 passed        capabilities_contract 20 passed
  cli_lookup               8 passed        config_contract      10 passed
  e2e_real_cli             6 passed（包内 CLI 未落位的跳过分支）  manifest_contract 10 passed
  mcp_bridge              22 passed        protocol_contract     5 passed（新增，真二进制 + 协议 3 帧）
  self_hosted_ui           5 passed（提示页分支）                state_contract   19 passed
  wrappers_contract       13 passed
cargo build --release --target x86_64-pc-windows-msvc        # 通过
python -m unittest discover -s scripts/tests -p "test_*.py"  # Ran 72 tests … OK
```

