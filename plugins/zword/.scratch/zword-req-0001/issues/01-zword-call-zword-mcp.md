---
id: 01-zword-call-zword-mcp
title: 引擎桥 + zword_call：把内置 zword-mcp 起成常驻子进程并打通一次转发
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: zword-req-0001/spec
---

# 引擎桥 + zword_call：把内置 zword-mcp 起成常驻子进程并打通一次转发

**What to build:** 插件能把上游 `zword-mcp` 以 stdio JSON-RPC 常驻子进程的方式拉起来，并通过一个通用转发能力 `zword_call {tool, arguments}` 把宿主 agent 的请求送到上游、再把上游的原始 JSON 结果原样带回来。完成这条垂直路径：宿主调用能力 → 桥接层懒启动子进程 → `initialize` + `notifications/initialized` 握手 → `tools/call` → 结果原样回传；同时覆盖取消/超时、崩溃自愈、大结果走 blob、黑名单拦截。这一票是后续所有 zword 能力的唯一底座。

范围要点（细节以 `zword-req-0001/spec` 的「桥接层」「能力清单」「异常处理」为准）：
- 引擎桥模块放在标准工程根 `src/` 下，依赖沿用现有 `svcd-plugin` + `webxui-app-runtime` + `serde_json`，不新增联网构建的第三方 crate。
- 子进程启动参数：`--store <绝对路径>`、`--call-budget-ms <配置值>`、`--no-local-session`；不给 `--tools`（= 上游全量工具目录）；可执行文件路径从插件自身 payload 目录解析，不依赖 CWD/PATH。
- 常驻复用、崩溃后下次调用自动重启、插件停止时关 stdin 让子进程干净退出；同一子进程的调用串行化（一条 in-flight），按请求 id 关联应答，排队时间计入各自硬超时。
- 能力结果透传上游 JSON 文本，不改字段；>1 MiB 走宿主 blob 约定回 `$blobPath`，不静默截断；上游工具级 error 映射为能力错误结果并保留原始文本。
- `zword_call` 黑名单：`patch_write`、`debug_*`、`show_in_gui`、`set_session_focus` 命中时返回明确说明（为什么不执行）且不发起上游调用。
- stdout 只出协议帧（插件侧与子进程侧都是），日志写 stderr；子进程 stderr 收集为错误上下文。
- 本票先用默认值（store 落在插件 data 下的短路径子目录、budget 5000、timeout 120000）跑通；配置文件的 schema/`configCheck` 由后续票据补。

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] manifest 声明 `zword_call`（含 inputSchema），Rust 侧有对应实现分支，能力名与实现一一对应
- [ ] 用 stub 引擎替身（不依赖真实引擎与网络）跑通：握手、单次 `tools/call` 往返、两条并发请求串行化与 id 关联
- [ ] 子进程崩溃后下一次调用自动重启成功；插件停止后无残留子进程
- [ ] 硬超时与宿主取消返回明确错误，排队的未完成请求同样得到取消错误
- [ ] 上游 error 结果映射为能力错误结果且原始文本保留；stdout 噪声行被跳过、连续失配则下次调用重启子进程
- [ ] 超过 1 MiB 的结果走 blob 通道返回 `$blobPath`，不截断
- [ ] `zword_call` 命中黑名单返回明确说明，且未启动/未调用上游（可用 stub 断言"没有发出 tools/call"）
- [ ] 插件 stdout 无任何非协议日志

## Comments

### comment 1
<!-- deck:at_ms=1798651183413 -->

verified

### comment 2
<!-- deck:at_ms=1798651183413 -->

workbench verification: build_ok=true, tests_ok=true; cargo build/check --offline 通过；cargo test --offline 连续 3 轮全绿：tests/zword_call.rs 10 条 + tests/protocol.rs 6 条（stub 引擎替身，不依赖真实引擎与网络）。覆盖：manifest 与 CAPABILITIES 对齐（含 zword_call inputSchema）、initialize+notifications/initialized 握手与单次 tools/call 透传、常驻复用/并发串行化与 id 关联、排队与在途取消、硬超时（排队时间计入、超时后下次调用重启）、崩溃后带 stderr 上下文并自动重启、stdout 噪声跳过与连续 3 次失配后重启、空闲噪声不污染下次调用、上游 isError/JSON-RPC error 映射为能力错误且保留原始文本、>1 MiB 走 $blobPath 不截断、黑名单拦截且未启动引擎/无 tools/call、启动参数（--store 绝对路径/--call-budget-ms 5000/--no-local-session/--allow-path-open 与 --import-root 互斥/--strict-path-trust，不给 --tools）、插件停止关 stdin 后子进程自行退出、stdout 仅协议帧。约定缝：ZwordApp 的 zword_call 能力调用与 serve_on_parallel 协议帧。

