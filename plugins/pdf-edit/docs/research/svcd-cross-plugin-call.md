# svcd 跨插件调用：插件能不能直接调另一个插件的能力

> 调研时间：2026-12-21。来源：`plugin-manager` 仓库的 `docs/plugin-bridge.md`、`docs/adr/0050-core-capabilities-are-host-managed-packages.md`、`src/daemon/bridge.rs`、`svcd.conf.example`；`plugins` 仓库的 `sdk/rust/src/lib.rs`、`README.md`、`skills/svcd-plugin/SKILL.md`；已有插件源码（agent / store-ui / webxui）；以及本会话的实测（调 `ocr.ocr` 成功）。
> 目的：给 wayfinder 地图 `pdf-image-ocr` 的票「OCR 由谁跑」（`.scratch/pdf-image-ocr/issues/05-ocr-pdf-edit-ocr.md`）做事实依据。**只写事实与证据，不写实现方案**；未核实的写「未核实」。

## 结论

**能。** 插件在自己的 **stdio 通道**上发一个 JSON-RPC 请求 `svcd.call { service, capability, arguments }`，宿主按名字调另一个已注册服务（**core 或插件均可**）的能力，把结果按同一个 `id` 写回。SDK 把它包成 `Context::peer()` → `Peer::call(service, capability, args)`（`sdk/rust/src/lib.rs:258,315-323`）。

- 对 `pdf-edit` 与 `ocr` 而言：`service = "ocr"`、`capability = "ocr"`。
- **`svcd.call` 走 stdio，不走 HTTP**。控制台的 `POST /api/v1/call`（127.0.0.1:8787）是给外部调用方用的；本机开了 LAN 鉴权后它要 Bearer 密码（上一轮遇到 401 的正是它）—— 两回事。
- 前提是插件**有 stdio 通道且拿到 spawn 票据**（见下「凭证与授权」）。

## 协议与错误码

请求（插件 → 宿主），见 `plugin-manager/docs/plugin-bridge.md`：

```json
{"jsonrpc":"2.0","id":7,"method":"svcd.call",
 "params":{"token":"<SVCD_PLUGIN_TOKEN>","service":"ocr","capability":"ocr","arguments":{}}}
```

- 成功：同 `id` 的 `{"result": …}`；失败：`{"error":{"code":…,"message":…,"data":{"failure":…}}}`。
- `error.data.failure` 是既有失败类别（`timeout` / `busy` / `not_running` / `implementation_error` 等），按它决定重试，不解析 `message`。

| code | 含义 |
|---|---|
| `-32001` | 票据不对，或目标服务不存在 |
| `-32601` | 目标能力不存在 |
| `-32602` | 参数不是对象、缺 `service`/`capability`，或**插件调自己** |
| `-32603` | 宿主没有桥，或结果过大且 blob 落盘失败 |
| `-32000` | 调用失败（`data.failure` 给类别），或队列满（`failure=busy`） |

- **没有桥**的情况：adopt 的进程（daemon 重启后接管）没有 stdio 管道；core 服务不发票据、不能当调用方（回 `-32601`）；手跑插件（无 `SVCD_PLUGIN_TOKEN`）→ SDK 直接 `CallError::Unavailable`。
- 桥只转发能力调用，**不**转发 `tools/call`、`svc.*` 等管理方法。

## 凭证与授权

- 宿主 spawn 插件时发一张随机票据（32 字节 base64）经 `SVCD_PLUGIN_TOKEN` 交给插件进程**和它的 hook**；`Peer` 自动带上（`sdk/rust/src/lib.rs:205`）。
- **每次 spawn 换新**：重装 / reload 换新槽会换；槽内崩溃重启也是新 spawn；上一张随即失效。票据不落盘、不进 URL。
- **没有清单声明，也没有 allowlist 配置**：`manifest` 里不用写「我调谁」。
- **ADR-0050（2026-12-18 修订）撤掉了「用户插件互不调用」的限制**：`svcd.call` 的目标可为任意已注册服务（core 或 plugin），原「目标只能是 core 域」作废（`docs/plugin-bridge.md` §修订）。
- 目标看到的调用者是 `Caller::Plugin(<plugin id>)`；`Caller::Plugin` 可辨认调用者。
- 原文自陈的代价：插件之间不再有信任隔离，第三方插件能调别的插件的能力（包括带副作用的），部署方需自行审阅插件来源。

## 超时 / 并发 / 结果大小

- **超时**：桥构造 `Invocation` 时用 `self.config.limits.default_timeout`（`src/daemon/bridge.rs`「`invocation = Invocation::new(capability, arguments, self.config.limits.default_timeout)`」）。`svcd.conf` 默认 **`default_timeout = 30000` ms**，硬顶 `max_timeout = 300000`（`svcd.conf.example`；文档：实现不得延长，到点判 `timeout`）。
  - SDK `Peer::call` 的插件侧安全网是 `DEFAULT_CALL_TIMEOUT = 60s`（`lib.rs:52`），另有 `call_with_timeout(…, Duration)`；但**宿主的调用超时才是硬约束**。
- **并发**：调用走目标服务自己的有界队列，满了 `busy`；桥自己的入站队列 64，满了回 `-32000 busy`，不阻塞插件进程。
- **结果大小**：序列化后超过调用帧上限（1 MiB 减信封余量，`RESULT_MAX`）的结果落 blob，帧里换 `{"$blob":"<id>","size":N}`（`bridge.rs` `fit_result`）。
- **SDK 侧**：`WORKER_THREADS = 4`、`QUEUE_DEPTH = 64`、`Plugin` 被 `Mutex` 串行化（`README.md`「线程与上限」）。
  README 原文：「`tools/call` 的 worker 池会把插件对象串行化，**不要在一个能力里等另一个 `tools/call`**，后台线程可以各自 `peer.call`。」

## 仓库里已经在这么干的插件（证据）

- **agent**（`plugins/agent/src/plugin.rs:1846-1857`）：「宿主内启动：用 `svcd.call` Peer 代替 HTTP 调用宿主能力，**避免 LAN 认证下 401**」→ `new_with_peer(..., peer)` → `peer.call(service, capability, arguments)`。
  **本会话实测**：我调的 `ocr.ocr` 宿主工具就是 agent 经 `svcd.call` 打到 ocr 插件的，成功返回（单页 200 dpi 约 ≤ 16.8 s）—— 今天本机就有一条 plugin → plugin 的成功调用。
- **webxui**（`plugins/webxui/src/main.rs`）：
  `peer.call("openai","chat",…)`；`peer.call_with_timeout("store","publish_plan",…,60s)`；`peer.call_with_timeout("template","build",…,300s)`；`peer.call("store","download",…)`；`peer.call_with_timeout("store","publish",…)`；`peer.call_with_timeout("obscura","screenshot",…)`
  → 既有 **plugin → plugin**（`openai` / `template` / `obscura` 都是插件），也有 plugin → core（`store`）。
- **store-ui**（`plugins/store-ui/src/main.rs:45`）：`peer.call(STORE, name, arguments)` → plugin → core。

## 对 pdf-edit 的核查

- `plugins/pdf-edit/package/manifest.json`：`exec.ready = "notify"`、`modes = ["tool"]`、两个能力 `inspect` / `edit` **没有 `hook` 字段**（通知态走通道 handler）。源码 `plugins/pdf-edit/src/main.rs:304-307`：`let context = Context::from_env(); … serve(context, app);` → **长驻进程 + stdio 通道**，用 `Peer` 没有结构性障碍。
  - 订正门票里的措辞：pdf-edit **不是** hook 形态，是通道 handler（长驻）。真正 hook 形态的是 `ocr` 的 `ocr` 能力（manifest `hook: { args: ["ocr"], timeout: 120 }`，每次调用起一个 `ocr.exe`）。
- 会用到的调用预算：`default_timeout` 30000 ms（`svcd.conf` 当前未覆盖）。**实测单页 OCR（200 dpi，1699×2200，约 50 行）≤ 16.8 s**，只是上界（含往返）—— 贴着 30 s 走，多页（`pages` 数组）会超；要放宽得改 `svcd.conf` 的 `default_timeout`（那是宿主配置，不是插件）。
- **未核实**：`svcd.call` 的 invocation 超时是否会被目标的 hook.timeout（ocr 120 s）放宽 —— 从 `bridge.rs` 看用的是 `default_timeout`，两者应是两条线，但没做实验。
- **未核实**：`ocr.ocr` 的 `format=json` 返回是一段 JSON **文本**（`ToolOutcome::text`），经桥回来后 `Peer::call` 的 `Value` 是字符串还是要二次解析 —— spike 时确认。

## 如果插件内调用不可行时的替代（现状可行，此处备用）

- **flow 编排**：任何调用方（比如 flow step）可以依次调 `ocr.ocr` 与 `pdf-edit.edit`；已有同型先例 —— `anydoc.assemble` 的描述就写着「供 `anydoc-to-markdown` flow 把文字页与 OCR 页合并」。
- **agent 两步调用**：先调 `ocr.ocr` 拿行框，再把行框喂给 `pdf-edit` 的 `edit` —— 正是第 1 轮访谈里 Q5 的推荐答案，且不依赖任何桥、也不受 30 s 预算的限制。
- **不要**用外部 HTTP `/api/v1/call`（控制台用，开了 LAN 鉴权后要 Bearer 密码）。
