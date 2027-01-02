---
id: 04-rust-mcp-blob
title: Rust 桥地基：配置解析 + 无头上游 MCP 会话 + 错误语义 + blob 大结果
status: closed
labels: [ready-for-agent]
blocked_by: [1, 2]
part_of: deckcraft-req-0001/spec
---

# Rust 桥地基：配置解析 + 无头上游 MCP 会话 + 错误语义 + blob 大结果

## 范围

Rust 侧的地基：配置解析、常驻无头上游 MCP 会话、错误语义、子进程清理、大结果 blob。本票**只建地基**，`tools` / `call` / 薄封装等能力面由后续票落地。

1. **实现形态**：业务能力在 `src/main.rs` 包装 `webxui-app-runtime` 的 `Runtime`（`Plugin` 实现）落地；`src/` 只放 Rust 后端；通用 `ping` / `state` / `bootstrap` 由 runtime 提供并原样保留；业务持久化走后端 `state`（写插件 data 的 `state/state.json`），不用全局状态桥，不建表、不新增迁移。
2. **配置解析**（从插件配置副本 JSON 读，键名与语义对齐 WordCraft；**manifest 不声明** `config`/`configSchema`/`configCheck`）：
   | 键 | 默认 | 语义 |
   |---|---|---|
   | `cli_path` | 空 | 空 = 优先包内 `payload/bin/deckcraft-cli(.exe)`，再退回 `PATH`；**显式填写必须是可执行文件，无效即报错不回落** |
   | `read_roots` | `<插件>/data/read` | 有序的已存在**绝对**目录数组；留空用默认目录（首次启动创建） |
   | `write_root` | `<插件>/data/write` | 已存在的**绝对**目录；留空用默认目录（首次启动创建） |
   | `timeout_ms` | `60000` | 单次上游调用超时，`1..300000` |
   | `extra_args` | `[]` | 追加给 `deckcraft-cli mcp` 的参数（必须是字符串数组） |
   | `env` | `{}` | 传给子进程的环境变量（必须是对象） |
   相对路径或不存在的绝对路径（`read_roots` / `write_root`）即报错并**点出配置键**，**不自动创建外部目录**（默认目录除外）；`timeout_ms` 越界、`extra_args`/`env` 类型不对都返回可读错误并点出配置键；**配置非法时插件仍能应答 `ping`**。
3. **上游会话**：进程内常驻一个 `deckcraft-cli mcp --headless --automation-read-root <dir>… --automation-write-root <dir>` 子进程（stdio JSON-RPC；每个读根一个 `--automation-read-root`，写根一个 `--automation-write-root`）。
   - `--headless` **必须显式给**（不给时上游会尝试连正在运行的桌面窗口）；**不连桌面窗口**：不读 `agents.json` / `agent-connection.json`，不用 `--connect`（与根旗标互斥，禁用）。
   - 上游根旗标硬约束（v0.21.0 docs 事实）：根必须**已存在**（缺一个会话就起不来）；读权与写权互相独立（只给读根 = 一点都不能写）；**不给任何根 = 完全不受限** → 插件**必须**显式传根。
   - 启动先做 MCP `initialize` 握手；协议版本字符串**以实测为准**（不臆造），核对后写进验收记录。
4. **文件边界分工**（操作员确认 `upstream-plus-resolve`）：边界判定**只在上游**，插件**不做插件侧越界判定**，上游拒绝的错误原样透传（形如 `automation path rejected: outside the write root <root>: <path>`、`automation filesystem access is not granted: write authority is absent: <path>`）；插件只做**路径解析** —— 请求里相对的 `path` 按对应根（读类按第一个读根、写类按写根）解成绝对路径后再发给上游，使结果不依赖子进程工作目录。
5. **会话恢复与生命周期**：会话报错 / 管道断即重启并重新握手；**只读调用**在新子进程重试一次；**写类调用不自动重试**（错误里提示"可能已执行，先查文稿状态再决定是否重试"）；超时一律不重试（报错含 `timeout_ms` 与能力名）。插件收到宿主 stop / 退出信号时**必须终止子进程**（全平台，含 Windows），不留孤儿 `deckcraft-cli`；被杀会话下次调用重新拉起。
6. **大结果与 blob**：`render_slide` / `screenshot` 返回的图像内容块解码成 PNG 写入宿主 temp（`SVCD_TEMP_DIR`）的 `incoming/`，按 `$blobPath` 交回（不撞 1 MiB 控制帧）；超过内联上限（**900 KiB**）的 JSON 结果同样改写成 `<temp>/incoming/<tool>-result.json` 并用 `$blobPath` 交回；图像解码失败或 temp 不可写时报错含写入目录与失败原因；上游返回非法 JSON 时报错并附截断原文。
7. **缺 CLI 时**：包内 CLI 缺失 / `cli_path` 无效时，插件照常启动、WebASM 站照常可用，MCP 类能力返回明确错误（**列出查找过的候选路径**与配置提示），不静默失败、不 panic。

## 明确不做

- 不做 `tools` / `call` / `batch` / 薄封装（后续票）；不写 manifest capabilities。
- 不做插件侧越界判定、不做回环控制端口 / 远程 MCP / 非 stdio 传输。
- 不建 Turso 表、不动 `bootstrap` 的 migrate 语义、不使用全局状态桥。

## 验收标准（`cargo test` / `cargo build`）

1. 配置解析：默认值、显式值、非法根（相对路径 / 不存在）报错点出配置键且不自动创建外部目录、`timeout_ms` 越界、`extra_args` 非字符串数组、`env` 非对象；配置非法时 `ping` 仍应答。
2. `cli_path` 查找顺序：包内优先、退回 PATH、显式无效值报错不回落；缺 CLI 时错误列出候选路径。
3. 相对 `path` 按根解析：读类按第一个读根、写类按写根，解析结果进入发给上游的参数（用假 CLI 夹具断言实际发送的 JSON）。
4. 会话生命周期：握手成功/失败（报错含握手阶段与上游 stderr 摘要）、崩溃后重启、**只读调用重试一次**、**写类不重试且带「可能已执行」提示**、超时不重试且含 `timeout_ms` 与能力名。
5. 子进程清理：模拟宿主 stop 后无残留子进程（Windows 上同样验证）。
6. blob：>900 KiB 的 JSON 走 `$blobPath`；图像块解码写入 `<temp>/incoming/`；解码失败 / temp 不可写报错含目录与原因；非法 JSON 报错附截断原文。
7. 全部异常路径不 panic、错误可读。

## 依赖

`1`（工程元数据与架构前置）、`2`（`prepare_payload.py` 把 `deckcraft-cli` 落到 `payload/bin`，供真实无头会话实测；单测用假 CLI 夹具不依赖它）。

## 验证方式

`cargo test` + `cargo build`；写单元测试（配置/解析/查找/blob）与假 CLI 桩（stdio JSON-RPC 桩，用于握手、重试、超时、崩溃、清理用例）。
环境依赖：Rust 工具链；真实无头会话实测需要 `deckcraft-cli` 与可写 temp。

## Comments

### comment 1
<!-- deck:at_ms=1798864574780 -->

完成并验证（commit 36c98b8）。改动：src/{lib,main,config,cli,roots,session,bridge,blob,temp,state}.rs —— 配置解析（cli_path/read_roots/write_root/timeout_ms 1..300000/extra_args/env，非法根点出配置键且不自动创建外部目录；配置非法时 ping 仍应答）；deckcraft-cli 查找（cli_path → 包内 payload/bin/deckcraft-cli(.exe) → PATH，显式无效值不回落，缺 CLI 时列出查过的候选与 DECKCRAFT_SKIP_PREBUILD 指路）；常驻无头 MCP 会话（显式 --headless，每个读根一个 --automation-read-root，写根一个 --automation-write-root，禁用 --connect）；重试语义（只读调用在新子进程重试一次、写类不重试并提示「未自动重试…可能已执行」、超时不重试且报错含 timeout_ms 与能力名、上游 JSON-RPC error 不重启）；相对 path 按根解析（读类第一个读根、写类写根；不做插件侧越界判定，越界错误原样透传——操作员确认 upstream-plus-resolve）；blob（图像内容块解码成 PNG 与 >900 KiB JSON 写 <temp>/incoming/ 走 $blobPath；解码失败/temp 不可写报错含目录与原因；上游非法 JSON 报错附截断原文）；会话 Drop 时 kill+wait 不留孤儿。测试：tests/config_contract.rs 12、tests/cli_lookup.rs 8、tests/mcp_bridge.rs 22、tests/blob_contract.rs 13（含 tests/fixtures/fake_cli.rs 假 CLI：handshake-fail / bad-protocol / exit-on-initialize / crash-once / hang / jsonrpc-error / invalid-json / 超大结果 / PNG 内容块；未知名与参数形状校验；tasklist 复查无残留子进程）。验证命令与结果：cargo test → 141 passed / 0 failed（其中本票 55 条）；cargo build 通过。证据见 docs/acceptance-0.1.0.md §3 §4。
