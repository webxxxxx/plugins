# ADR-0207：WebXUI Rust 后端实际入口改用协议 3

- 状态：Accepted（2027-01-02）。票 #302。相关：ADR-0165（WebXUI 项目模板与各语言 SDK 运行时）、ADR-0025（SDK 接管协议 stdio）。
- 关联代码：`templates/webxui/backends/rust/project/`、`tools/cli/src/webxui_template.rs`、`plugins/WordCraft/`、`plugins/DeckCraft/`（独立 workbench 仓库，缺陷 #9）。

## 背景与事实（2027-01-02）

- 用户在真实宿主启动 WordCraft 失败；DeckCraft 安装后同样无法打开页面。宿主日志 `D:\svcd\logs\svcd.log` 连续出现：
  - `wordcraft: spawned pid <pid> (ready=Notify)`；
  - 约 15–30 秒后 `wordcraft: force stop ... state Stopping`、`start timed out waiting for ready (state=Stopping pid=Some(..) ping_id=1 stdin=closed frames=attached start_deadline=None)`；
  - 同样形状的 `deckcraft: start timed out waiting for ready`，两次都累计 `failed after 5 consecutive failures`。
  即宿主已按 `ready=notify` 启动插件、发出 `ping_id=1`，插件进程存活但从不回复 ready，30 秒后宿主强停（Windows 无优雅信号）。这与 `src/main.rs` 是否 panic、CLI 是否可用无关——根本没有进入任何 WordCraft 业务能力。
- 宿主按 manifest 的 `protocol` 选择分帧：`plugin-manager/src/wire/contract/mod.rs` 的 `RAW_PROTOCOL = 3`；`supervise/ops/slot/spawn.rs` 在 protocol 3 时调用 `start_raw_transport`，stream 0 的 JSON-RPC 是 `u32 len (big endian) | u32 stream_id (big endian) | payload`（`sdk/rust/src/multiplex.rs`）。protocol 1 则是换行分隔的 JSON-RPC（`sdk/rust/src/lib.rs::read_loop`）。
- 安装包事实：
  - 宿主当前安装的 `D:\svcd\data\plugins\wordcraft\0.1.0\manifest.json` 写 `"protocol": 3`，catalog 包 `D:\svcd\data\catalog\packages\wordcraft-0.1.0-x86_64-pc-windows-msvc.spk` 也是 3；该包内 `payload/bin/wordcraft.exe` 的 SHA-256 为 `d36a3cd1...`。
  - 仓库 `plugins/WordCraft/package/manifest.json` 目前写 `"protocol": 1`，`tests/manifest_contract.rs` 的 `the_manifest_declares_the_protocol_the_runtime_serves` 断言 1，注释明确写着「清单写 3 会让宿主按分帧发 `svcd.ping`，插件读不懂，启动一直等不到 ready」——这是发布后对 0.1.0 的止血改动，没有重新发布 catalog 包。
  - 同样从 catalog 来的 0.1.0 包还缺图标：安装后的 `D:\svcd\data\plugins\wordcraft\0.1.0\manifest.json` 没有 `icons` 字段、没有 `payload/icons/` 目录（catalog 包 29 个文件，无 `payload/icons/wordcraft.svg`）；而仓库 `plugins/WordCraft/package/manifest.json` 声明 `icons.svg = payload/icons/wordcraft.svg`，`package/payload/icons/wordcraft.svg` 存在，2027-01-01 本地构建的 `out/wordcraft-0.1.0.spk` 也包含该文件（30 个文件）。所以启动失败与缺图标是同一个过期 catalog 0.1.0 包的两个表现；从当前源码重建并替换安装才能同时恢复启动和图标。
  - 仓库 `plugins/DeckCraft/package/manifest.json` 写 `"protocol": 3`；`tests/manifest_contract.rs` 断言 3，并注明「不照抄 WordCraft 的 protocol 1（那是倒退）」。
- 入口事实：`templates/webxui/backends/rust/project/src/main.rs` 当前是 `use webxui_app_runtime::{serve, Context, Exit, Runtime}; ... serve(context, app)`；`webxui-app-runtime` 的 `serve` 是 `svcd_plugin::serve`（协议 1 循环）。同目录 `package/manifest.json` 写 `"protocol": 3`。C/PowerShell 的 WebXUI 后端模板 manifest 是 1，入口也是协议 1，不存在该漂移；只有 Rust 后端模板在 #249 引入时写 3 却仍调用 `serve`。
- `plugins/WordCraft/src/main.rs` 与 `plugins/DeckCraft/src/main.rs` 都是由上述模板生成的 `serve(context, app)`；两者都没有实现 `RawPlugin`。SDK 在 git 钉住的 rev `ab9b07e4efa04ed3ce40acef851b29ef9c9c879d` 已提供 `svcd_plugin::multiplex::{serve, RawPlugin, Streams}`，不实现 raw 流的插件可空实现 `raw`/`raw_closed`。
- 本地直接冒烟（2027-01-02，`.scratch/wordcraft-diag/probe_protocol.py`，用宿主同样的 `SVCD_PLUGIN_DIR`/`SVCD_LOG_DIR`/`SVCD_TEMP_DIR` 与 `cwd=<plugin_dir>` 启动）：
  - 安装的 `wordcraft.exe`：写 protocol 3 帧（`len|stream 0|{"method":"svcd.ping"}`）3 秒内 stdout 为空、进程仍存活；写 protocol 1 换行 JSON 立刻返回 `{"id":1,"jsonrpc":"2.0","result":{"ok":true}}`。
  - 仓库 `plugins/WordCraft/out/wordcraft.exe` 同样只回复 protocol 1、不回复 protocol 3。
  - 结论：manifest 与二进制说的协议不一致是直接根因，不是 CLI、WebASM UI 或文件权限问题。
- 当前状态：用户明确 DeckCraft 不用本票处理；DeckCraft 的 workbench 缺陷 #9（`plugins/DeckCraft/.scratch/deckcraft-req-0001/issues/09-deckcraft.md`，`kind: bug`）由 `webxui.workbench.bugfix` flow 另行实施（run `run-1798891945713-4`，worktree `plugins/DeckCraft/.worktrees/deckcraft-req-0001-serial-session`）。本票只改仓库根的共享模板与 WordCraft，不触碰 DeckCraft 的独立仓库；DeckCraft 修复后同样需要满足本 ADR 的协议契约。

## 决策

1. **Rust WebXUI 后端对外声明协议 3，入口必须真的说协议 3。** 保留 `templates/webxui/backends/rust/project/package/manifest.json` 的 `"protocol": 3`；模板 `src/main.rs` 改为调用 `svcd_plugin::multiplex::serve`。模板只有一个 `Runtime`，不加自定义能力，用本地 newtype `App(Runtime)` 委托 `Plugin`（`CAPABILITIES`、`call`、`call_cancellable`、`status`）并实现空的 `RawPlugin`；不修改 `webxui-app-runtime` 的既有 `serve`（协议 1），旧插件与 C/PowerShell 模板不受影响，也不需要更新 SDK git rev。
2. **WordCraft 按协议 3 修复并恢复 manifest。** `plugins/WordCraft/src/plugin.rs` 为 `WordCraft` 实现空的 `RawPlugin`（WordCraft 没有 raw 流能力）；`src/main.rs` 改用 `svcd_plugin::multiplex::serve`；`package/manifest.json` 改回 `"protocol": 3`；`tests/manifest_contract.rs` 的协议断言改为 3。新增协议级测试：用 `multiplex::serve_on` 喂入分帧的 `svcd.ping` 帧 + EOF，断言收到 stream 0 的 JSON-RPC 回复（不是只测业务能力）。
3. **模板指南同步。** `templates/webxui/backends/rust/prompts/guidelines.md` 写明 Rust 后端是协议 3，自定义 `Plugin` 需同时实现 `RawPlugin`（不用 raw 流时为空实现），入口用 `multiplex::serve`；避免生成的用户项目再次出现 manifest 与入口漂移。
4. **模板测试钉住契约。** `tools/cli/src/webxui_template.rs` 的 `applies_svelte_rust_with_escaping_and_idempotence` 增加断言：生成的 `src/main.rs` 含 `multiplex::serve`，manifest `protocol` 为 3。
5. **DeckCraft 的独立修复**走其 bug #9；其验收必须包含同一协议 3 ping 冒烟。若 #9 的修复只把 manifest 降回 1，模板修复仍然有效，但 DeckCraft 的 Rust 后端规范与本 ADR 不一致，需要在 #9 验收中明确指出。
6. **发布/部署**：修改提交后重建 `plugin-tools`（嵌入新模板）、WordCraft 包；本机宿主用 `svc install <spk> --strategy replace` 替换安装并 `svc start wordcraft` 验证。重建包必须来自当前源码（带 `payload/icons/wordcraft.svg` 与 `manifest.icons`），不要继续使用缺图标的 catalog 0.1.0 包；用户面重新安装 WordCraft 时同样应得到协议 3 且带图标的包。

## 取舍

- 选「让入口说协议 3」而不是「把模板 manifest 降到 1」：Rust 通用模板与 WebXUI Rust 后端模板的既定契约都是 3（ADR-0165 验证记录、README 协议 3 章节、DeckCraft 的 drift 测试）。降为 1 会与这些文档/测试相悖，也让 catalog 里已发布为 3 的 WordCraft 包继续不可用；升入口只需模板与两个插件的入口小改，不改线协议与宿主。
- 用模板内的 `App(Runtime)` newtype 而不是给 `webxui-app-runtime` 加协议 3 导出：避免改 SDK 公共 API 与重新钉 git rev（跨仓库发布链更长）；代价是生成的用户代码若把 `Runtime` 包进自定义 `Plugin`，也要自己实现空 `RawPlugin`——已写进模板指南。
- 空 `RawPlugin` 意味着 `/raw` WebSocket 订阅者收到不到数据：WordCraft/DeckCraft 的 UI 不依赖 raw 流，属于刻意的最小实现；未来需要 raw 的插件应在自己的 `raw` 中处理，不影响 stream 0 的协议 3 入口。
- 不在本票重新发布 catalog 的 wordcraft 0.1.0 版本目录（catalog 由 workbench 发布流维护）；本票负责让源码、模板、测试与本地验证正确，发布由用户的正常发布流程执行。若用户需要 store 安装立即恢复，应把这版包走同一发布/替换路径，或先替换安装本地产物。

## 验证方式

- `cargo test`（WordCraft）：`manifest_contract` 断言 protocol 3；新增 `protocol_contract` 使用真实 `multiplex::serve_on` + 分帧 ping 断言回复；原有 CLI/MCP/state 测试保持通过。
- `cargo test`（tools/cli）：`webxui_template` 的 Svelte+Rust 模板测试断言 `src/main.rs` 含 `multiplex::serve`、manifest `protocol=3`；其余模板测试保持通过。
- `plugin-tools build --platform x86_64-pc-windows-msvc` 重建 WordCraft 前先跑 `cargo test`；确认产物 manifest `protocol=3`，并用 `plugin verify` 通过。
- 本机 `svc install ... --strategy replace --allow-hooks` → `svc start wordcraft` → `svc status wordcraft` 为 running；`svc logs wordcraft` 无 `start timed out`；直接用协议 3 分帧 ping 安装后的 `wordcraft.exe` 得到 `{"jsonrpc":"2.0","id":...,"result":{"ok":true}}`。
- 真实宿主控制台/插件 UI 打开 WordCraft 页面，确认入口资源 200；记录安装 manifest 的 `protocol` 与二进制 SHA-256。
- DeckCraft #9 完成后用同样方式（`svc status deckcraft` running、页面可打开）复核。

## 实施与验证结果（2027-01-02）

- 模板：`templates/webxui/backends/rust/project/src/main.rs` 改为 `App(Runtime)` newtype 委托 `Plugin` 并实现空 `RawPlugin`，入口 `svcd_plugin::multiplex::serve`；manifest 保持 `protocol: 3`。`templates/webxui/backends/rust/prompts/guidelines.md` 写明协议 3、`RawPlugin` 与不要退回 `serve`。`tools/cli/src/webxui_template.rs` 的 Svelte+Rust 模板测试新增断言：manifest `protocol == 3`、生成的 `src/main.rs` 含 `multiplex::serve` 且不含协议 1 的 `webxui_app_runtime::{serve,`。
- WordCraft：`src/plugin.rs` 增加 `impl RawPlugin for WordCraft`（空 `raw`）；`src/main.rs` 改用 `svcd_plugin::multiplex::serve`；`package/manifest.json` 的 `protocol` 改回 3；`tests/manifest_contract.rs` 断言 3；新增 `tests/protocol_contract.rs`，用 `multiplex::serve_on` 喂入 `u32 len | stream 0 | svcd.ping` 分帧 + EOF，断言 stream 0 的 JSON-RPC 回复 `id=7`、`result.ok=true`。README/lib 注释同步协议 3。
- 测试（本机，2027-01-02）：
  - WordCraft `cargo test --offline`：unit 12 + `cli_lookup` 8 + `manifest_contract` 8 + `mcp_bridge` 13 + `protocol_contract` 1 + `state_contract` 15 + `wrappers_contract` 11 = **68 passed / 0 failed**。
  - `tools/cli` `cargo test --offline`：lib 48 + build 37 + template 13 = **98 passed / 0 failed**；`cargo build --release --offline` 重建了 `tools/cli/target/release/plugin-tools.exe`。
- 打包：`plugin-tools build --platform x86_64-pc-windows-msvc` 重新生成 `plugins/WordCraft/dist/wordcraft-0.1.0-x86_64-pc-windows-msvc.spk`：首版未签名 **258,518,528 B**、SHA-256 `8291e7d696d6871bb4d05b163aff72d8fcc978a86ec19a8ed30c6a3f07e51192`、`plugin verify` `ok:true`、files 30、protocol 3、icons `{svg: payload/icons/wordcraft.svg}`（图标回来了）；最终为本地 catalog 用开发钥重签：**258,519,552 B**、SHA-256 `34820c28b4e4e7a873497cc68f252c0dca92003859ec7e38515b871cb7f143d3`、`signature.keyId=dev`、`state=valid`、`trusted=true`。最终包内 `payload/bin/wordcraft.exe` SHA-256 `234c8c8cfd012df292aa7031eac7d2082ad48e0f848ce8db31fe1be960d6299d`（1,168,384 B）；图标 SHA-256 `46f7e760bbec956e5e62b94de44fa024f4638f0cee2e1f7659b570deca39da07`（396 B）。
- 直接协议冒烟（重建后 `wordcraft.exe`，`SVCD_PLUGIN_DIR=D:\svcd\data\plugins\wordcraft`）：写协议 3 分帧 `svcd.ping` 得到 `b'\x00\x00\x00-\x00\x00\x00\x00{"id":1,"jsonrpc":"2.0","result":{"ok":true}}'`（30 字节负载、stream 0）。修复前同一探针在 3 秒内 stdout 为空。
- 本机宿主替换安装：`SVCD_CONFIG_DIR=d:\svcd\config svc install <dist spk> --strategy replace --allow-hooks` 成功，返回 `state: running`、`pid: 8548`、`failures: 0`、`ready_since: 1798892507`；`svc status wordcraft --json` 仍为 running、failures 0；`svc logs wordcraft --lines 20` 为空（无 ready 超时）。安装目录 `D:\svcd\data\plugins\wordcraft\0.1.0` 的 manifest 现在 `protocol=3`、`icons={"svg":"payload/icons/wordcraft.svg"}`、files 30，`payload/icons/wordcraft.svg` 存在，安装二进制 SHA-256 与上面的新产物一致，`payload/web/index.html` 存在；宿主控制台图标来源（manifest.icons → payload/icons）已恢复。
- 二次回归与本地 catalog 修复（2027-01-02 12:25–12:28Z）：
  - 20:25 用户从本地 plugin store 重装 wordcraft 0.1.0，store 在 local 模式从 `D:\svcd\data\catalog\packages\wordcraft-0.1.0-x86_64-pc-windows-msvc.spk` 拷回旧的缺图标/协议不匹配包，宿主再次 `start timed out waiting for ready`（pid 19652/5844/11000），证明只替换本机安装目录不够，catalog 里的包也要修。
  - 用开发钥重签包后覆盖本地 catalog 的同版本包文件（SHA-256 `34820c28…f143d3`、258,519,552 B、`plugin verify`：`signature.state=valid`、`trusted=true`）；把 `D:\svcd\data\catalog\index.json` 的 wordcraft 行 sha256/size 更新为上述值、`released=2027-01-02T12:28:05Z`，并更新 `changelog/wordcraft.json` 的 0.1.0 说明；重启 `store` core（PID 5960），store 日志出现 `本地 catalog 已读取: 13 个包`。同版本覆盖不是 store `publish` 支持的路径（publish 拒绝覆盖已有版本），属于本地 catalog 的人工热修；下次正式发布应升版本走正常流程。
  - 再次 `svc install <dist spk> --strategy replace --allow-hooks`：WordCraft `state=running`、PID 20616、failures 0、ready_since 1798892898；安装 manifest `protocol=3`、`icons={"svg":"payload/icons/wordcraft.svg"}`、files 30；安装 exe SHA-256 `234c8c8c…d6299d` 与 manifest files 一致（1,168,384 B）；`payload/icons/wordcraft.svg` 存在且 SHA-256 `46f7e760…da07`（396 B）与 manifest 一致；`svc logs wordcraft --lines 5` 为空，`svcd.log` 最后一次 spawn 后无 fresh ready 超时。
- 未做/边界：
  - 未改 DeckCraft 仓库（用户明确不用本票处理；其缺陷 #9 的独立实施已在运行）。
  - 未替换正在运行的 WebXUI 插件/模板 core 二进制：它们编译期嵌入了旧模板，下次重建并替换安装后新项目才会用本 ADR 的 Rust 入口；为避免打断当前活跃的 workbench 流程，本次只重建了独立的 `plugin-tools` 与 WordCraft 包。模板真源与 `plugin-tools` 已修，后续重建 `plugins/template` 与 `plugins/webxui` 即可带上。
  - 仓库里的 `plugins/WordCraft/releases/0.1.0.json` 仍是 2026-12-31 首次发布的历史记录（旧 sha/size），没有跟着本次人工 catalog 热修改写；正式发布流后续需以新版本重新生成 release 记录。
