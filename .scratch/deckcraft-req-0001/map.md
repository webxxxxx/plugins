---
title: "DeckCraft"
status: active
labels: ["wayfinder:map"]
---

# DeckCraft

## 目的

把上游开源演示文稿应用 **DeckCraft**（`storytold/deckcraft`，纯 Rust，MIT OR Apache-2.0，钉 **v0.21.0**，2026-12-26 发布）装进 svcd 标准 spk 插件（id `deckcraft`）：插件能力面把上游 MCP 工具面完整、低门槛地暴露给 agent（"提供全部的能力，方便 agent 调用"）；浏览器入口用上游 Web build（WebASM 静态站，"与 WordCraft 类似"）；上游百 MB 级产物走七牛 prebuild 镜像、构建时校验下载，不 vendor 进仓库。整体形状照同系列 `plugins/WordCraft` 与 `plugins/GridCraft`。

## Notes

**上游事实（已核实，v0.21.0）**

- CLI：`deckcraft-cli`，子命令含 `commands` / `describe` / `run` / `render` / `mcp` 等；200+ 命令，每个菜单/按钮/手势都是命令。
- MCP：`deckcraft-cli mcp` 是 stdio JSON-RPC 服务（单帧上限 16 MiB 含换行）。旗标：`--headless`、`--sample`、`--automation-read-root DIR`（可重复）、`--automation-write-root DIR`（可重复）、`--when-closed launch|headless|error`、`--connect PORT --control-token-file PATH`（已 deprecated）。
- 文件边界由**上游自己**执行：越界报错形如 `automation path rejected: outside the write root <root>: <path>`；不给任一根则完全不限制（headless 且无根时 `agent_folders` 回 `unrestricted: true`）。这点与 WordCraft v0.22.0「不给根就 exits 2」不同——DeckCraft 的根是可选的，所以插件必须显式传。
- MCP 工具面 **27 个**：`list_commands` / `run_command` / `batch` / `new_presentation` / `open_presentation` / `save_presentation` / `export` / `inspect_document` / `inspect_slide` / `list_presentations` / `render_slide` / `add_slide` / `go_to_slide` / `add_shape` / `add_text_box` / `set_text` / `insert_picture` / `insert_table` / `insert_chart` / `select` / `pointer` / `select_tool` / `key` / `type_text` / `screenshot` / `call_app` / `agent_folders`。上游 `batch` 的语义是「按顺序跑，遇到第一个错误就停」，与插件侧 batch 不同义（命名冲突，和 WordCraft 撞的坑一样）。
- 窗口专属：`screenshot`、`call_app` 在 docs 里明写 open window；`pointer` / `select_tool` / `key` / `type_text` / `select` 是「与 UI 相同的选择/鼠标/键盘路径」。
- 交换格式：原生 `.deckcraft`、PowerPoint `.pptx` 读写；`.ppt/.pot/.pps` 只读导入；导出 PDF（slides / notes pages / handouts）、PNG/JPEG、outline、动画 GIF。
- v0.21.0 发布资产（摘要取自 GitHub release 资产页 expanded_assets）：
  - `deckcraft-0.21.0-windows-x64-portable.zip` 131 MB，sha256 `9944088af847e7a94fba365bc5665849037db074f34556d161e3612ceb1a1661`
  - `deckcraft-0.21.0-linux-x86_64.tar.gz` 131 MB，sha256 `d2a1687892d614aa22e727b9b90d459ce563fc2709c7a3f47462cf70e164a65e`
  - `deckcraft-cli-0.21.0-macos-universal.zip` 93.7 MB，sha256 `a757ee8e2c6abbe29ceff53d4b2945511dd8a2bb27c3772d4602fab63fb082a3`
  - `deckcraft-web-0.21.0.zip` 25.1 MB，sha256 `d23f0dc62b087b09fbed2c8cecd2428117efda5f81abfc7efac32fb8e168ef62`
  - `SHA256SUMS.txt` 5.56 KB，sha256 `6e0088a2005db2dd2f00e949de6aa89651b433e1a4901b32e6e00ac934fe9788`
  - Windows/Linux 没有独立的 CLI-only 归档（只有 macOS 有），CLI 需从 portable zip / tar.gz 里抽 → 确切成员名实施期按归档枚举（WordCraft 同一团队同一打包，先例：windows 取 portable zip、linux 取 tar.gz）。
  - 上游无 musl 产物（docs 只说将来会有）；macOS universal CLI zip 一份覆盖 x86_64 与 aarch64。
- 同仓参考：`plugins/WordCraft`（已交付的同形状插件：Rust 桥 + WebASM 站做 ui 入口 + prebuild 七牛镜像 + 同名薄封装 + 插件侧 batch + state/recent + prepare_payload/prebuild_mirror 脚本 + workflow）、`plugins/GridCraft`。`skills/qiniu-prebuild` 在插件工作区**之外**（父仓库 `skills/`），本 effort 按该 skill 的规范落地，不把内容复制到本工作区外。
- 本项目现状：标准 spk 模板，只有 `ping` / `state` / `bootstrap`（由 `webxui-app-runtime` 提供，`src/main.rs` 仅 `serve(context, Runtime::new(&context))`）；`package/manifest.json` 无 `ui`、无业务能力、无 `icons`；`webxui/` 是 Vite+Svelte 5 工程但没有 `webxui/pages/`（`webxui/current.json` 的 `pages: []`）。
- **必须改掉的自相矛盾**：模板 `build.sh` 在无 `webxui/pages/*.svelte` 时设 `WEB_UI=0` 并 `rm -rf "$HERE/package/payload/web"`。本项目是自带 UI 项目（WebASM 站就在 `package/payload/web`），照现状构建会把 UI 入口删干净。
- `.gitignore` 目前只忽略 `package/payload/bin/`（另有 out/ dist/ target/ node_modules/ …），缺 `package/payload/web/` 与 `.cache/`。

## Decisions so far

**操作员确认的关键范围决策（req-0001 提问轮，5 题全部按推荐项回答）**

| 问题 | 结论 |
|---|---|
| 是否支持连正在运行的 DeckCraft 桌面窗口 | **只做无头**（`window-connection = headless-only`）：插件自带的 `deckcraft-cli` 子进程 + 自己的 automation 读写根，不碰桌面窗口、不读 `agents.json` / `agent-connection.json` |
| 窗口专属工具（`screenshot` / `call_app` / `pointer` / `select_tool` / `key` / `select` / `type_text`）是否做薄封装 | **按实测决定**（`window-only-tools = impl-volunteers`）：实施期先跑一遍 headless 会话，能跑通的做同名薄封装，跑不通的只留 `call` 并在 README 标出原因与正确用法 |
| 出哪些平台的 .spk | **4 个**（`platform-matrix = four`）：`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`；不出 musl（上游无 musl 产物） |
| 文件读写边界由谁守 | **上游守 + 插件只解相对路径**（`file-boundary-layer = upstream-plus-resolve`）：插件把配置的根解成绝对路径并显式传给上游，相对 `path` 参数按对应根解成绝对路径；不做插件侧越界判定，上游拒绝的错误原样透传 |
| 是否在 manifest 加 `config` / `configSchema` / `configCheck` 配置表单 | **不加**（`config-schema = no-schema`）：配置走插件配置副本 JSON，与 WordCraft / GridCraft 最终 manifest 形状一致 |

**技术决策**

1. **上游版本钉 v0.21.0**（stable；nightly 通道是每次提交的 pre-release，摘要漂移）。
2. **桥接形态**：Rust 桥 + 包内 `deckcraft-cli mcp --headless` 常驻 stdio 会话（**唯一**形态，不连桌面窗口）；配置的读根/写根用 `--automation-read-root` / `--automation-write-root` 交给上游（多读根重复 flag）。
3. **能力面**：模板 `ping`/`state`/`bootstrap` 原样；`tools`（动态发现上游 27 个工具）；`call`（通用透传 `{tool, arguments?, timeout_ms?}`）；与上游同名的薄封装；插件侧 `batch`（一次会话内串行最多 256 项、逐项返回、非原子、`continueOnError` 默认 true）。上游自己的 `batch` 与插件侧同名 → 只能经 `call` 调用。薄封装数量由 headless 实测决定（见上表）；实测全部可用的上限是 **32 项**（3 模板 + 3 桥 + 26 薄封装）。
4. **inputSchema 静态镜像**上游工具参数（agent 不用先调 `tools`）；运行期仍以 `tools` 返回为准。
5. **文件边界**：以传给上游的 automation 根为唯一事实来源（上游执行越界拒绝），插件负责把根解成绝对路径并显式传入（**不给根 = 上游完全不限制**，所以必须传）与把相对 `path` 按根解析；不做插件侧越界判定。
6. **配置键照 WordCraft**：`cli_path` / `read_roots` / `write_root` / `timeout_ms`(1..300000，默认 60000) / `extra_args` / `env`；从插件配置副本 JSON（`Context::config_json`）读；**不声明 `config`/`configSchema`/`configCheck`**（已由操作员确认；如需控制台表单另立票）。
7. **UI 入口**：上游 `deckcraft-web-0.21.0.zip` 摊平到 `package/payload/web` **根**；manifest `ui = {"type": "web", "entry": "index.html"}`（`entry` 相对 `payload/web/`，不带前缀；`type` 必须是 `web` 而不是 `static`，这是 GridCraft 0.1.0 踩过的坑）。
8. **构建**：`build.sh` 顺序固定为 `scripts/prepare_payload.py` → 跳过 Vite（自带 UI，**不删** `package/payload/web`）→ `cargo build --release --target` → 拷产物到 `out/`；`build.json` 不变。
9. **prebuild 镜像**：桶内 prefix `prebuild/deckcraft`、版本目录 `prebuild/deckcraft/v0.21.0/`；环境变量 `DECKCRAFT_PREBUILD_BASE`（下载基址）与 `DECKCRAFT_SKIP_PREBUILD`；缓存 `.cache/prebuild/v0.21.0/`；七牛优先、缺失时**显式**回退 GitHub release 并打印；凭据只进宿主 `secret` 组 `qiniu` 注入的进程环境 / CI secrets，域名与密钥不进仓库。
10. **state**：记最近文稿 `{recent:[{path, opened_at, root}]}`，最多 20 条、时间倒序、同 path+root 去重置顶；写失败只打日志并在返回体带 `stateWarning`；不使用 Turso 表，`bootstrap` 原样保留不新增迁移。
11. **不暴露 CLI 子命令面**（`commands`/`describe`/`run`/`render` …）：只走 MCP，避免两条入口行为漂移。
12. **不声明 `modes`**（默认 `["service"]`，同 WordCraft；GridCraft 声明的 `["service","tool"]` 对 notify 通道插件不是必需）。
13. **平台 4 个**（已确认）：`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`；版本 `0.1.0`（manifest 与 Cargo.toml 一致）；随包 `package/NOTICE-deckcraft.md`。
14. **`.gitignore` 补 `package/payload/web/` 与 `.cache/`**：上游大产物（CLI、Web 站、下载缓存）一律不进版本库。
15. **模板元数据不跟着 WordCraft 走**：`manifest.json` 的 `protocol: 3` / `schema: 1` / `minSvcd: 0.2.13` / `exec = {path: payload/bin/deckcraft, ready: notify}` 沿用本项目模板现值（WordCraft 是 `protocol: 1`，照抄会倒退）；`.plugin.json` 的 `platforms` 从模板的 7 个收缩为已确认的 4 个三元组（删 `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf`），否则构建器会去试没有上游产物的平台。

## Not yet specified

- 四个资产的**精确字节数**（release 页只给 MB 四舍五入值）：实施期 `--pin` 补进 `prebuild.json`，sha256 已可从资产页取得。
- Windows portable zip / Linux tar.gz 里 CLI 的**确切成员路径名**（`deckcraft-cli` 还是子目录下），实施期按归档目录枚举，不靠猜。
- 上游 web zip 的顶层目录名与 `index.html` 的资源引用是否全为相对路径（摊平时核对，必要时改写）。
- 各薄封装的参数 schema 需与上游实际 schema 对齐（用 `tools` 输出与 `deckcraft-cli describe` 核对），再写进 manifest 的静态镜像。
- **headless 实测结论**：哪些窗口专属工具（`screenshot` / `call_app` / `pointer` / `select_tool` / `key` / `select` / `type_text`）在无头会话下可用——决定它们做薄封装还是只留 `call`（操作员已授权按实测决定，实施期把结论写进 README 与验收记录）。
- 上游 MCP 协议版本字符串（以 `tools` / `initialize` 实测为准，不臆造）。
- 真上传七牛需要一个可用的桶与前缀：凭据/域名由操作员侧的宿主 `secret` 组 `qiniu` 或 CI secrets 提供；凭据未就位时只跑 `--dry-run` / `--out-dir`（`manifest` / `plan` / `local` / `verify` 的离线部分），不影响构建与验收。

## Out of scope

- 不打包桌面 GUI 安装包（msi / dmg / AppImage / deb / rpm / flatpak / pkg.tar.zst / freebsd pkg 等），只取 CLI + web 站。
- **不连接正在运行的 DeckCraft 桌面窗口**（操作员确认 `headless-only`）：不读 `agents.json` / `agent-connection.json`、不用 `--connect`（已 deprecated）、不实现回环控制端口、远程 MCP 与任何非 stdio 传输。
- 不出 musl 平台 .spk（上游无 musl 产物）；不做 macOS 公证/签名（沿用仓库未签名 spk 现状）；不做上游版本自动跟随与自动更新。
- 不做业务页面：不建 `webxui/pages`、不做 Svelte 控制台、不跑 Vite、不做 WebASM 与 `state` 的桥接。
- 不加 manifest 配置表单（`config` / `configSchema` / `configCheck`）——操作员已确认。
- 不改需求原文，不手写 `.scratch` 票文件（一律走 deck 工具）。

## 复核记录（G1 前，本轮逐条重查）

- **工作区现状（复核通过）**：`build.sh` 在无 `webxui/pages/*.svelte` 时 `WEB_UI=0` 并 `rm -rf "$HERE/package/payload/web"`（会删掉自带 UI，必须改）；`package/manifest.json` 只有 `ping`/`state`/`bootstrap`，无 `ui`、无 `icons`，`protocol: 3`、`schema: 1`、`minSvcd: 0.2.13`、`exec.path = payload/bin/deckcraft`；`.gitignore` 只忽略 `package/payload/bin/`，缺 `package/payload/web/` 与 `.cache/`；`Cargo.toml` 以 git 依赖（rev `ab9b07e4efa04ed3ce40acef851b29ef9c9c879d`）引用 `svcd-plugin` 与 `webxui-app-runtime`，`[[bin]] name = "deckcraft"`；`build.json` 为 `["sh","build.sh","{name}","{version}","{platform}"]` + `artifact: out/{name}`；`webxui/pages/` 为空目录（无 `*.svelte`）；`.plugin.json` 的 `platforms` 列了 7 个三元组（含 3 个 musl/arm 目标）。
- **上游 v0.21.0 资产页（复核通过，页面标注 2026-12-26）**：`deckcraft-0.21.0-windows-x64-portable.zip` 131 MB / `9944088a…1661`、`deckcraft-0.21.0-linux-x86_64.tar.gz` 131 MB / `d2a16878…a65e`、`deckcraft-cli-0.21.0-macos-universal.zip` 93.7 MB / `a757ee8e…82a3`、`deckcraft-web-0.21.0.zip` 25.1 MB / `d23f0dc6…ef62`、`SHA256SUMS.txt` 5.56 KB / `6e0088a2…9788` —— 五个摘要与上文逐位一致。页面同时确认 Windows/Linux 无 CLI-only 归档（macOS 有 universal / aarch64 / x86_64 三份），以及存在 freebsd / riscv64 / windows-arm64 等本轮不取的产物。
- **先例 WordCraft（复核通过）**：`package/manifest.json` 的 `ui = {"entry":"index.html","type":"web"}`、`icons.svg`、`exec.path = payload/bin/wordcraft`（**`protocol: 1`**，本项目不照抄）；`prebuild.json` 顶层形状为 `version` / `release_base` / `sums_asset` / `sums_sha256` / `cli[]`（每项 `name` / `platforms` / `sha256` / `size`）/ `web{name,sha256,size}`；`scripts/prepare_payload.py` 参数为 `--root` / `--platform` / `--prebuild` / `--pin`，环境变量 `WORDCRAFT_PREBUILD_BASE` / `WORDCRAFT_SKIP_PREBUILD`；`scripts/prebuild_mirror.py` 有 **5** 个模式 `manifest` / `plan` / `local` / `upload` / `verify`（本文原写「四个」已按实测更正）；`.gitignore` 已含 `package/payload/web/`、`.cache/`、`__pycache__/`；workflow 为单个 `wordcraft-prebuild.yml`。
- **`skills/qiniu-prebuild`（复核通过）**：布局 `prebuild/<project>/<version>/<资产> + SHA256SUMS + manifest.json`；`--dry-run` / `--out-dir` 不需要凭据与 SDK、不联网；版本目录不可变；`prebuild.json` 最小形状（`prefix` / `version` / `files`）与项目自有 `prebuild.json` 不同层——项目根 `prebuild.json` 是「钉摘要的输入」，`prebuild_mirror.py` 从它派生 skill 形状的上传清单（WordCraft 的 `manifest` 模式）。
- 本轮无新增待确认问题：影响范围与验收的 5 项语义已由操作员确认，本轮补充的两条（`protocol` 沿用模板值、`.plugin.json` platforms 收缩为 4）是对既有「平台 4 个」决策的落地细化，未扩范围。

## Comments

### comment 1
<!-- deck:at_ms=1798859763912 -->

需求阶段提问轮已收齐操作员回答（5 题全部按推荐项）：window-connection=headless-only（只做无头会话，不连桌面窗口）、window-only-tools=impl-volunteers（窗口专属工具按 headless 实测决定是否做薄封装）、platform-matrix=four（windows x64 / linux x86_64 / macos x86_64 + aarch64）、file-boundary-layer=upstream-plus-resolve（上游守边界 + 插件只解相对路径，不做插件侧越界判定）、config-schema=no-schema（不加 manifest 配置表单）。

本次修订：新增「操作员确认的关键范围决策」表；决策 3 的薄封装数量改由 headless 实测决定（上限 32 项）；决策 5/6/13 由待确认改为已确认；新增决策 14（.gitignore 补 payload/web 与 .cache）；Not yet specified 去掉待答问题、补上 headless 实测结论与协议版本；Out of scope 明确不连桌面窗口、不加配置表单。

### comment 2
<!-- deck:at_ms=1798861346773 -->

G1 前复核（本轮，无新提问）：逐条重查工作区现状与上游事实，发现两处与先例对齐的细节需要落到文档，已补进 map 与 spec，范围与既有 5 项决策不变。

1. 上游 v0.21.0 资产页复核：5 个 sha256 与本文记录逐位一致；确认 Windows/Linux 无 CLI-only 归档、无 musl 产物。
2. 工作区现状复核：build.sh 仍会 `rm -rf package/payload/web`；manifest 只有 ping/state/bootstrap（`protocol: 3`、`schema: 1`、`minSvcd: 0.2.13`）；`.gitignore` 缺 `package/payload/web/` 与 `.cache/`；`webxui/pages/` 为空；**`.plugin.json` 的 platforms 列了 7 个含 3 个 musl/arm 目标**。
3. WordCraft 先例复核：`prebuild.json` 形状为 `version`/`release_base`/`sums_asset`/`sums_sha256`/`cli[]`/`web`；`prepare_payload.py` 参数含 `--prebuild`；**`prebuild_mirror.py` 有 5 个模式（`manifest`/`plan`/`local`/`upload`/`verify`），本文原写「四个」已更正**；WordCraft 的 manifest 是 `protocol: 1`。

因此新增两条落地约束（不扩范围）：决策 15 —— manifest 的 protocol/schema/minSvcd/exec 沿用本项目模板现值（不照抄 WordCraft 的 protocol 1），`.plugin.json` 的 platforms 收缩为已确认的 4 个三元组；`.gitignore` 另补 `__pycache__/`。新增「复核记录（G1 前，本轮逐条重查）」一节留证据；「Not yet specified」补一条：七牛真上传依赖操作员侧凭据，凭据未就位时只跑离线子命令，不影响构建与 spk 验收。

### comment 3
<!-- deck:at_ms=1798861725342 -->

拆票阶段完成：已在 spec（`deckcraft-req-0001/spec`）下建 8 张实施票，`blocked_by` 已落盘。

主干：`1` 工程元数据 → `2` prebuild 摘要与 `prepare_payload.py` → `3` build.sh 回归 + 真装箱 `.spk`（自带 UI 全链路）；`1`/`2` → `4` Rust 桥地基 → `6` 能力面（tools/call/batch + state recent + drift）→ `7` headless 实测裁定薄封装 + 端到端链路与验收记录；`2` → `5` 七牛镜像脚本与 workflow（可并行）；`3`/`5`/`7` → `8` 文档与发布前一致性收尾。

spec 与工作区现状复核无冲突（build.sh 的 `rm -rf payload/web`、manifest 无 `ui`/只有 3 能力、`.gitignore` 缺项、`.plugin.json` 7 平台、`changelog.json` 空 releases 逐条与 spec §4/§7 记载一致）；原型阶段 skipped（无 `webxui/pages/*.svelte`），无需与页面源码对齐。两处澄清已写进票：`release_base` 实施期按 release 页实际链接核对（不臆造）；manifest `icons` 取不到就省略字段、不编造。本阶段未改代码、未改原型、未建发布记录、未启动其他 flow。


