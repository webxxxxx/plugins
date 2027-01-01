# ADR-0194：托管工具审批的挂起语义与批准后原样重放

- 状态：Accepted（2027-01-02）。票 #289。
- 关联事实：`plugins/agent/core/src/approval.rs`、`plugins/agent/core/src/session/tools.rs`、`plugins/agent/core/src/session/run.rs`、`plugins/agent/src/plugin/managed/gate.rs`、`plugins/agent/src/plugin/managed/requests.rs`、`plugins/agent/src/plugin/managed/attempt.rs`、`plugins/agent/src/plugin/managed/turn.rs`、`plugins/agent/src/plugin/pump.rs`、`plugins/agent/package/payload/web/agent.js`、`plugins/agent/package/payload/prompts/managed-turn.md`；托管审批流程见 ADR-0187 §4、待办展示见 ADR-0192。

## 背景与事实

- `ManagedApprovalGate::decide`（`managed/gate.rs`）在需要人工批准时把 `PendingHumanApproval` 入队、调用 `cancel()` 并返回 `ApprovalDecision::Deny`。Agent core 的 `run_tool_calls` 随后发出 `ToolCallCompleted(kind="denied", success=false)` 和 `AgentEvent::Error(ApprovalDenied)`；`pump.rs` 把该事件映射为 `failed`；Agent 页面 `agent.js` 的 `error` 分支显示“错误：工具调用被拒绝：…”红色错误框。对托管会话来说这实际是“已转交 flow 待办、等待操作员决定”，不是最终拒绝。
- 操作员批准后，`managed/requests.rs::plan_answers` 只按工具名与规范化参数 SHA-256 写一次性 grant，并提示模型“重新调用同一工具并保持参数一致”；`gate.take_grant` 要求工具名与参数摘要完全匹配。真实交付中模型会重新生成很长的 map/spec 正文：本机 2027-01-02 的 `run-1798831779492-0` 连续产生 `4-a1`、`5-a1`、`6-a1` 三条 `deck_issue_create` 审批，`5-a1` 与 `6-a1` 的前 4000 字描述完全相同但参数摘要不同；批准 `6-a1` 后 map 才写入（`.scratch/deckcraft-req-0001/map.md`），随后 `7-a1`（spec）再次 pending。每次批准确实生效，但模型重写参数会让用户反复批准，且旧回合的红色错误一直误导为“批准失败”。
- Agent 会话 transcript 是只追加历史：挂起时 assistant 工具调用已持久化，核心会自动补一条工具结果（`record_missing_tool_results`），因此不能直接重复使用原 `tool_call_id` 再执行。

## 决策

1. **挂起不是拒绝**：`ApprovalDecision` 增加 `Defer`。托管 gate 在入队并请求取消后返回 `Defer`；Agent core 对 `Defer` 记录一条非错误工具结果（说明等待操作员在待办审批）、发出 `ToolCallCompleted(kind="awaiting_approval", success=false)`，不发出 `Error` 事件并停止当前工具循环。`pump.rs` 在回合没有其他终态且出现该 kind 时将回合状态记为 `paused`（对 flow 仍是 `needs_input`）。普通 Agent UI 审批桥继续只返回 `Approve`/`Deny`，普通会话的拒绝仍显示错误。
2. **批准后原样重放，不让模型改写参数**：审批通过的回答仍在 `plan_answers` 写 grant/remember；此外记录已批准的原工具调用 id、工具名与决定。下一次 Attempt 规划回答时，若该组没有 question 交互响应，且每个已批准调用都能在同一 session 的 transcript 中按 `tool_call_id + tool_name` 找到顶层 assistant 工具调用，则 Agent worker 用内部 `system` 上下文说明审批结果（不冒充用户输入、不回显工具参数；批准项说明系统已按原参数执行、不要再次调用），并按历史中的原工具名与原 arguments 字符串构造新的工具调用（使用新的唯一 `tool_call_id`），在模型回合开始时由 core 直接执行，然后继续正常模型循环。批准时的 grant 仍由 gate 消费；`remember=true` 继续记住工具名并同时重放本次调用。
3. **不满足重放条件时回退旧路径**：同组含 question 响应、批准调用来自 `batch`/`tools_call` 代理、或历史已被压缩导致找不到原调用时，保留现有“提示模型重新发起 + 精确 grant”的方式，避免错误重放非顶层调用。操作员拒绝时不重放，继续把拒绝原因交给模型；这些审批/拒绝结果同样只进入内部 `system` 上下文，不作为用户消息显示。
4. 更新 `managed-turn.md`、Agent README 与 runbook：批准后系统会按原参数自动执行，模型不要重复发起已批准调用；审批结果不显示为用户输入；待办中批准不是失败。

## 取舍

- 不把一次性 grant 放宽为“同名工具任意参数”：那会让模型在操作员看到并批准具体参数后改写调用内容，绕过审批语义。重放使用操作员实际批准的原始参数，授权范围不变。
- 不删除或改写已追加的挂起历史：历史只追加，重放使用新的 `tool_call_id` 并保留旧的等待记录，模型上下文里能看到“等待审批 → 已批准执行”的完整链路；代价是多一条合成 assistant 工具调用消息。
- 仅在可直接定位顶层原始调用时重放；`batch`/`tools_call` 代理与压缩后历史继续走旧路径。该回退可能仍要求模型精确复述参数，但不会错误执行未获批准的子调用。
- 审批/拒绝结果通过 `Session::run_with_hidden_context` 以 `system` 消息追加进 transcript：Agent UI 可把它当折叠上下文查看，不会出现“用户发送了 [审批结果]”气泡，也不会在审批提示里重复展示参数 JSON。待办卡片里的工具名/参数仍由现有 Request 详情承担。
- `Defer` 只由托管 gate 使用；普通 Agent 审批（UI 弹框）和超时拒绝的语义不变。Agent 事件新增 `awaiting_approval` kind，现有 UI 不会把它当成工具失败，也不需要数据库迁移。

## 验证方式

- Agent core：新增/更新测试覆盖 `Defer` 不产生 `Error`、记录中性工具结果、`kind=awaiting_approval`（含 `batch` 子调用）；managed 测试覆盖重放只使用给定原参数、不经过模型重新生成，审批结果只进入 `system` 上下文。
- Agent managed：审批测试覆盖人工批准后原工具调用由系统重放、模型不再收到“请重新发起”的指令、不会产生第二条同工具审批；拒绝、`remember=true`、自动审批、安全写与回退路径保持通过。
- `cargo test --offline --bin agent -- --test-threads=1`；相关 core 测试；`git diff --check`。
- 真实宿主：部署 Agent 后，对仍 pending 的审批请求点批准，Agent 应按原参数执行并在 transcript 中显示 `awaiting_approval` 而非红色错误；若模型随后请求新的写工具，再按正常流程产生新审批。

## 实现事实（#289）

- Agent core：`ApprovalDecision` 增加 `Defer`；`ManagedApprovalGate::decide` 等待人工时返回 `Defer`；`authorize_tool_call` 将 `Defer` 转成 `PolicyOutcome::ApprovalDeferred`，`run_tool_calls` 记录非错误工具结果（“等待操作员在待办中审批…”）并发 `ToolCallCompleted(kind="awaiting_approval", success=false)`，不再发 `AgentEvent::Error`；`batch` 子调用遇到 `Defer` 时父 `batch` 也以 `awaiting_approval` 非错误结果停止当前回合并保留子调用 pending；`pump.rs` 在没有其他终态且出现 `awaiting_approval` 时把回合状态记为 `paused`。新增 `Session::run_with_hidden_context`（内部 `system` 上下文 + 可选重放，不追加用户消息）；`run_turn` 始终持久化 `hidden_context`，重放调用使用新的唯一 `tool_call_id` 后继续模型循环。
- Agent managed：`plan_answers` 不再把审批结果拼进用户 prompt，改为返回结构化 `ApprovalResult`（含 `arguments_sha256`）；`turn_start_for_plan` 仅在无 question 响应且全部批准调用能在 transcript 按 `tool_call_id + tool_name` 定位时重放，还对历史中的 arguments 重新计算规范化摘要并与操作员批准时的摘要比对；transcript 脱敏 secret（`[REDACTED]`）或参数被改写时摘要不匹配并回退精确 grant 路径，绝不重放脱敏/非批准参数。`approval_hidden_context` 生成内部 `system` 消息（只含工具名/决定/拒绝原因/remember 说明，不含参数 JSON）；`managed_start_turn` 支持隐藏上下文与重放，且纯审批回合不记录 `user_prompts`；`managed-turn.md` 说明审批结果是内部上下文。
- 模块拆分：新增 `plugins/agent/src/plugin/managed/approval_replay.rs`（`plan_answer_turn`、可重放定位与摘要校验、隐藏上下文生成、`turn_start_for_plan` 及单测）；`ToolRunOutcome` 构造器移到 `core/src/session/tools.rs`，避免超出文件预算；`node tools/size-lint.mjs` 对本票文件无新增违规（仓库既有 5 项超预算违规保持原状）。
- 测试：Agent `cargo test --offline --bin agent -- --test-threads=1` **251 passed / 0 failed**（managed 测试覆盖等待结果为非错误、批准后模型请求最后一条为工具结果、审批结果只出现在 `system` 消息且不含“参数：”、拒绝仍返回 `system` 上下文；`replay_rejects_redacted_or_changed_arguments` 覆盖脱敏/改参时拒绝重放；一次全量曾命中 `interaction_questions_are_pending_by_session_and_answer_via_chat` 时序失败，单测与重跑全量均通过）；agent-core `cargo test --offline --test tools --test batch_tools` **31 + 7 passed**（新增 `deferred_approval_waits_without_error_event`、`batch_deferred_approval_pauses_without_error`）。agent-core 全量套件中 `tests/background.rs::exec_foreground_slow_call_auto_backgrounds_and_settles` 在本机因 `ping` 命令返回 1 失败（`[exit code: 1]`，与本次改动无关的既有环境失败；复跑单测同样失败），core 库测试 67 passed；`git diff --check` 通过。
- 真实宿主（2027-01-02，部署 merge `bd07918` 后 Agent 0.41.153，安装二进制及 `managed-turn.md` 与 main 哈希一致）：创建临时 `verify-agent-approval` flow 绑定 Agent `managed_turn`，在 DeckCraft 工作区用真实模型调用 `exec`。等待回合日志为 `tool_call tool=exec success=false kind=awaiting_approval`、无 `type=error`；经 `flow answer` 批准（`remember=false`）后 run **succeeded**，全程仅 1 个审批请求。session transcript 实测：`approval` 记录 `decision=defer`；审批结果保存为 `role=system` 的隐藏上下文（含工具名/决定，不含参数 JSON）；合成 `call_replay_2_1` 使用批准时的原参数直接执行并记录 `decision=approve`；工具结果 `approval-replay-ok\r\n[exit code: 0]`；`approval_grants` 为空；该 session 日志中“工具调用被拒绝/ApprovalDenied/type=error” **0 条**。验证用 flow 定义、run 与 Agent 测试会话已删除；用户现有 `run-1798831779492-0` 的 pending `10-a1` 未被本验证改动，等待操作员批准。
