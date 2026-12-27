# ADR-0043：本地 `batch` 元工具（权限感知的子调用合并）

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/agent/core/src/tools/{mod.rs,batch.rs}`、`plugins/agent/core/src/session/{tools.rs,mod.rs}`、`plugins/agent/core/tests/batch_tools.rs`

## 背景

图 1 第二步要求新增本地 `batch` 工具：一次模型调用执行多个子工具调用并合并结果；按用户确认，子调用按当前权限处理，完整权限下读写/exec 可同批调用；第一版不再限制只读三件套，但必须逐个子调用走现有权限/审批/并发规则，禁止嵌套绕过。

## 事实

- agent-core 已有 `run_tool_calls`：一条 assistant 消息多个 tool_calls；并发安全工具最多 `MAX_PARALLEL_TOOL_CALLS=10` 并行；`resolve_tool_call` 解析工具/参数/权限/并发安全；`authorize_tool_call` 处理只读自动放行、写/exec 审批与拒绝；`run_tool_call_managed` 执行并支持后台任务包装；`commit_tool_outcome` 记录 tool result 与工具引用。
- `ToolRegistry::builtin()`（`tools/mod.rs::builtin_tools`）当前只有 ReadFile/WriteFile/EditFile/Grep/Glob/Exec/SessionNote/SuggestNextSteps；`ToolContext` 不含 registry/审批处理器，所以普通 Tool 实现无法可靠地对子调用逐个走权限/审批。
- agent 系统提示（#140）已提示模型可用 batch；尚无 `batch` 工具定义。

## 决策

1. 注册一个内置 `batch` 工具 spec（模型可见），但实际执行由 session 层拦截展开：
   - `batch { calls: [{ name, arguments }, ...] }`，`calls` 1..=10；`name` 必填，`arguments` 缺省 `{}`（接受 JSON 值/对象，统一序列化给子调用）。
   - 子调用用合成 `ToolCall`（id 如 `<batch id>:batch:<i>`）走 `resolve_tool_call`；排除 `name == "batch"`（禁止嵌套）；未知/参数非法作为该子项错误。
2. 权限/审批/并发：
   - 子调用逐个调用 `authorize_tool_call`，复用现有只读自动放行、写/exec 审批、只读模式拒绝、审计/审批持久化；`full_access`/自动批准时写/exec 可与只读同批；
   - 只读且并发安全的子调用按当前顺序分组并行（保持与其它子调用顺序的屏障）；写/非并发安全子调用串行、在启动前等待前面并行子调用完成；
   - 审批被拒绝/缺少审批处理器/只读会话拒绝等作为该子调用错误记入合并结果（不因一个子调用失败终止其他子调用；取消仍中止整批/回合）；`Skill` 成功时按现有 loaded_skills 去重逻辑处理子调用结果；工具引用的 union 回传。
3. 结果与限制：
   - 一次 `batch` 顶层工具结果返回 JSON：`{ "calls": [{ "index", "name", "ok", "content" } | { "index", "name", "ok": false, "error", "kind" }] }`；
   - 每个子结果上限约 16 KiB 字符、总输出约 64 KiB 字符，超出带 `truncated` 标记/截断；不改变子工具本身结果。
   - 单个 batch 最多 10 个子调用；max_model_steps 仍按一次模型请求计数（batch 不增加模型步数）。
   - 顶层 `batch` 不触发自身审批（不绕过子调用）；`batch` 不可嵌套。
4. 测试：核心集成测试覆盖只读并行合并、写/exec 审批逐项请求、只读会话拒绝写子调用、未知/嵌套无效子调用、截断上限、失败不影响其他；agent 全量测试。
5. 版本只升 agent（agent-core 改动）；系统提示已由 #140 预告 batch，可补充工具描述。

## 取舍

- 在 session 层拦截展开而不是普通 `Tool::execute`：能复用权限/审批/并发/审计语义；代价是 `batch` 的 spec 是占位工具、执行路径特殊，需测试覆盖。
- 子调用审批失败记入子结果并继续，而不是像普通顶层工具审批拒绝那样终止回合：符合“一个子调用失败不影响其它”，但用户拒绝某次写操作后模型会看到该子调用失败并继续其余子调用；审批本身已审计。
- 只读并行/写串行且保持顺序屏障：避免读写乱序，同时兑现只读并行。

## Implementation

- 实施分支 `feat/141`（#141）；agent 0.41.144（只改 agent/agent-core）。
- 新增 `plugins/agent/core/src/tools/batch.rs`（模型可见 spec + 占位 execute）；`tools/mod.rs::builtin_tools` 注册；系统提示已由 #140 提示可用 batch。
- `plugins/agent/core/src/session/tools.rs`：`run_tool_calls` 拦截顶层 `batch` 并调用 `run_batch_tool_call`；解析 1..=10 个 calls、合成 `ToolCall` 走 `resolve_tool_call`/`authorize_tool_call`/`run_tool_call_managed`；禁止嵌套 batch；只读并发安全子调用用 JoinSet 并行（遇到写/非并发安全调用前 flush 保持顺序屏障）；写/exec/审批逐项；子调用失败/只读拒绝/审批拒绝记录为子项错误不终止回合（取消仍中止）；Skill 成功时复用 loaded_skills 去重；工具引用 union；结果 JSON `{calls:[...]}` 按单项 16KiB/总 64KiB 截断并标记 `truncated`。
- 测试：新增 `plugins/agent/core/tests/batch_tools.rs` 5 项（只读并行合并、写子调用逐项审批、审批拒绝不阻断其他、未知/嵌套/只读拒绝、截断）；`agent/README.md` 内置工具说明更新。
- 版本 agent 0.41.144。

## Verification

- `cargo test --test batch_tools`：**5 passed**；agent 全量 `cargo test`：**185 passed**（含既有单测；集成测试单独通过）。
- 真实宿主（2026-12-27，agent 0.41.144）：安装目录 `agent/0.41.144/payload/bin/agent.exe` 含 batch 工具说明“一次模型调用执行多个子工具调用”（grep -a 命中 1）；真实模型对话是否调用 batch 由后续使用观察（不为此发真实模型探测）；权限/审批/并发/截断语义由核心集成测试覆盖。
- 限制：batch 的 spec 是占位工具、执行走 session 特殊路径；子调用审批拒绝按子项失败继续（与普通顶层工具拒绝终止回合不同，已在决策说明）；嵌套 batch 拒绝；不改变 max_model_steps 计数。
