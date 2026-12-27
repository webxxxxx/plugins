# flow 停止传播与 agent 回合中断恢复

## Status

Accepted（2026-12-27；实施票 [#129](https://github.com/webxxxxx/plugins/issues/129)，已本地与真实宿主验证）。补充 [ADR-0030](0030-flow-polling-convergence.md) 的事件驱动后台任务契约；跨仓依赖 plugin-manager [ADR-0079](https://github.com/webxxxxx/plugin-manager/blob/main/docs/adr/0079-flow-run-changed-event.md)。[ADR-0032](0032-stop-reason-and-dev-recovery-entry.md) 修正本 ADR 中需求中断原因展示与开发失败恢复入口的缺口。

## Context

### 当前事实

1. **flow 取消/失败目前只停 flow 本身。**
   - host `flow.cancel` 写 `run.cancelled` 并终止 run worker；WebXUI 的 `wb_work_item` 流程只在 gate 否定/工件过期重算等少数位置调用 `cancel_run`，没有统一的本地停止协调。
   - `plugins/webxui/src/workbench/agent.rs::execution_watch` 与 `plugins/webxui/src/workbench/dev.rs::run` 都是独立后台任务：flow 取消后它们仍会继续等待/派发；watch 不检查关联 run 状态，`dev_run` 可能在 run 已取消后继续为票据启动 agent 会话。
   - `plugins/webxui/src/workbench/requirements.rs` 的需求状态只把最近 run 的 `failed` 投影成 `stopped_failed`；`cancelled` 没有明确的停止原因/重试入口。

2. **agent 运行中回合只存在内存，重启后没有“被中断”事实。**
   - `plugins/agent/src/plugin/chat.rs` 在内存 `InnerState` 设置 `running=true`；`pump.rs::pump_run` 在回合结束写 `running=false` 并发出 `notifications/message` 的 `state`/`turn_done`，同时在事件驱动阶段发布 `agent.session.state_changed`。
   - `plugins/agent/src/plugin/runtime.rs` 的恢复/切换路径把恢复的会话初始化为 `running=false`；进程崩溃/插件重启后没有持久化 turn 租约，也不发 `interrupted` 事件。
   - `session_status` 只反映当前内存运行态；WebXUI 的 `execution_watch` 看到 `running=false` 且无 pending 会把它当正常空闲，向 flow 发 `requirement.done` / `prototype.generated` / `spec.reviewed` 信号，可能把崩溃误判成阶段完成。`dev_run` 只能等 `DEV_RUN_GRACE_MS` 后报“未调用 wb_dev_ticket_complete”。
   - agent 有按会话的 `agent.cancel` 能力，但 WebXUI 工作台从未调用它；flow 停止不会自动取消 agent 的当前 turn。

3. **已有可复用的对账/恢复基础。**
   - WebXUI `host_events` 已订阅 `agent.approval.*`、`agent.question.*`、`agent.session.state_changed`，启动/`Reset` 会 `reconcile_all`；`recover_watches` 从执行记录恢复 watch 并推导 run/信号。
   - flow 的执行记录（`execution_id`、`session_id`、`project_id`、`requirement_id`、`idempotency_key`、`status`）与 Decision 文件是工作台已有事实源。
   - flow 节点仍以 `wait.for.signal` 等 agent 完成信号；当前没有统一的“run 停止 → 插件本地任务”回调。
   - host 新主题 `service.flow_run_changed` 按 plugin-manager ADR-0079 发布终态和 `paused(interrupted)`。

## Decision

1. **agent 增加持久化 turn 租约与中断事实。**
   - 在插件 data 目录维护 `turn-leases.json`（每会话一条：`session_id`、`turn_id`、`started_at_ms`、`state=running|interrupted`、`updated_at_ms`）。
   - `chat` 成功创建 run 后写 `running` 租约；`pump_run` 结束（正常、失败、取消）清理该会话租约；写失败只记 warning，不阻塞回合。
   - 插件启动时把遗留的 `running` 租约转为 `interrupted` 并保留状态；`session_status` 返回 `interrupted: true` 和中断的 `turn_id`/时间；新回合开始或会话清理会覆盖/清除它。
   - 启动后对新转为中断的租约异步发布 `agent.turn.interrupted`（payload 含 `session_id`、`turn_id`、`started_at_ms`、`interrupted_at_ms`）；发布失败重试有限次数，最终只记 warning，不阻塞启动；无宿主桥的测试/独立模式不发布。会话事件 `agent.session.state_changed` 的既有契约保持不变。

2. **WebXUI 订阅 flow run 状态事件并执行本地停止协调。**
   - `host_events` 订阅 `service.flow_run_changed`；收到终态 `cancelled` / `failed` 或 `paused(interrupted)` 后按 `run_id` 查询权威 run，取 `input.project_id` / `input.requirement_id`。
   - 停止协调：取消该 run 关联的 `workbench.approval-watch` 任务与 `dev_run` 任务；对仍关联的执行记录调用 `agent.cancel`；标记执行记录 `cancelled`（flow 终态取消）或 `interrupted`、写入 `stop_reason`/`stop_source`/`stopped_at_ms`；取消关联的 pending Decision；保留工作区半成品不自动回滚；发 workbench UI 刷新事件。
   - 关联范围以 `run_id` 为主：执行记录自身带 `run_id`（新流程在 req/proto/spec open 与 dev_run 派票时写入，或由 `<run_id>-<stage>` 幂等键反推）；旧的无 `run_id` 执行记录退回 project/requirement 范围匹配（run input 有 requirement 时必须相同；无 requirement 只匹配无 requirement 的执行记录）。旧 run 的迟到事件因此不会误停同需求新 run 的执行记录。
   - 旧版本遗留且没有 `dev-run:{run_id}:` 幂等键的后台 dev_run 任务无法按 run 定位（插件重启后原任务本身已丢失）；这一项作为迁移残留记录，不扩大到误杀其他 run 的任务。
   - 收到 `agent.turn.interrupted` 时：按 `session_id` 找 open 执行记录，标 `interrupted` 并取消其 watch；需求/原型/规格阶段的执行取消其关联 flow run（run_id 从 `<run_id>-<stage>` 幂等键推导），开发票据执行调用 `ticket_fail` 产生失败 Decision（不再只等宽限期）；同一执行重复事件/迟到事件幂等。
   - `execution_watch` 在每轮回查后若发现执行记录已不是 open/active 或 `session_status.interrupted=true`，停止且不发完成信号；`recover_watches` 同样检查 `interrupted` 和关联 run 是否已终态/`paused(interrupted)`，不把重启后的丢失 turn 当成功。
   - `dev_run` 取消任务后不再派发新票；已启动但被停止的执行由上述协调标记。

3. **需求状态暴露停止事实。**
   - `requirements.rs` 的派生把最近 run 的 `cancelled`、`failed` 映射为 `stopped_failed`，并在 `flow_error` 中给出 `run_id`、状态与原因（取消用“流程已取消”，失败用现有错误 detail）；保留现有 UI 的“重新启动流程”入口。中断原因透传与开发失败恢复入口的后续修正见 [ADR-0032](0032-stop-reason-and-dev-recovery-entry.md)。
   - `paused(interrupted)` 的 run 仍属于未结束 run，不在本轮自动映射/自动恢复；沿用 host `flow.runs.recover`，避免在缺少恢复裁决时误重跑非幂等步骤。
   - 不新增自动越过门或自动重试非幂等节点的路径。

4. **取消与暂停语义保持区分。**
   - `flow.cancel`/flow 失败/`paused(interrupted)`：停止本地任务与 agent turn；保留工作区半成品并记录原因。
   - `paused(manual)`：只停止新派发，已派发调用收尾；本轮不把它当停止事件处理。
   - 不新增通用外部“驱动任意 agent”API；不改审批/提问的 Decision 事实源语义；不自动回滚用户工作区。

## Consequences

- 外部取消/flow 失败会更快收敛到 agent、watch 和 dev_run，不会出现“flow 已停但 agent 继续改文件/继续派票”。
- agent 进程重启不再让 watcher 把中断误判成空闲完成；中断状态可被 session_status、host 事件和 UI 观察到。
- 停止协调增加了若干 host 查询与 agent.cancel RPC；只在停止/中断事件时发生，不进入正常轮询热路径。
- 事件仍不持久化；WebXUI 离线时依靠 agent 保留的 interrupted 状态、启动恢复和低频对账收敛。
- 半成品工作区仍由用户决定重试/交给 AI/保留；停止不会偷偷丢弃或回滚改动。
- 现存 `paused(manual)`/`paused(interrupted)` 的完整人工恢复 UI 与 requirement 新状态词仍留待后续；本轮先提供可靠停止与中断事实。

## Implementation

- 实施分支 `feat/129`（#129）；agent 0.41.139、webxui 0.3.168；webxui 的 `minSvcd` 提升到 0.2.17（依赖 host #1180 的 `service.flow_run_changed`）。
- 新增 `agent.rs::handle_dead_execution` 统一 recover_watches / execution_watch 的中断会话与停止 run 检查；`agent::is_terminal_execution_status` 统一执行记录终态集合；`stop.rs` 的停止检查错误会记 warning；`dev.rs::dev_run_task_prefix` 统一 dev_run 任务前缀。
- **agent 租约**：新增 `plugins/agent/src/plugin/turn_leases.rs`（data 目录 `turn-leases.json`，进程内互斥 + 原子写）；`chat` 创建 run 后 `mark_running`，`pump_run` 结束清理同一 turn_id 的租约；`new_with_host_client` 启动时 `recover_interrupted` 把遗留 running 转 interrupted 并保留；`session_ops::session_delete` 与 `sessions::set_archived(archived=true)` 删除租约；`session_addressing::session_status` 返回 `interrupted` / `interrupted_turn`；`session_events::publish_interrupted_turns` 在宿主桥可用时异步发布 `agent.turn.interrupted`，20 次 × 250ms 重试，最终只 warning；无桥不发布。`agent.cancel` 在取消 run 后同时清理该会话的 pending approvals（`bridge.clear_pending_for_session`），避免停止后残留可审批项。
- **WebXUI 订阅与停止协调**：`host_events` 的订阅主题扩到 7 个（新增 `agent.turn.interrupted`、`service.flow_run_changed`），未知 status 不动作；`wb_agent_execution_watch` 的等待、既有审批/提问处理与 `recover_watches` 全部保留。
- 新增 `plugins/webxui/src/workbench/stop.rs`：`apply_flow_stop` 以 run_id 匹配执行记录（记录 `run_id` 字段，或 `<run_id>-<stage>` 幂等键反推；旧记录退回 project/requirement 范围匹配；开发票据由 `dev_run`/`ticket_start` 写入 run_id），取消关联 dev_run（任务幂等键 `dev-run:{run_id}:{ms}`）、watch（`watch:{execution_id}`）、`agent.cancel`、标记 execution cancelled/failed/interrupted 并写 `stop_reason`/`stop_source`/`stopped_at_ms`，取消关联 pending Decision；`agent.turn.interrupted` 按 session 找到执行，需求/原型/规格取消关联 flow run，开发票据调用 `ticket_fail` 生成失败 Decision（传入 `execution_status=interrupted`，票据失败记录保持 interrupted 而不是被写成 failed）；工作区不自动回滚。`dev_run` 每轮派发前还回查关联 run，事件丢失/瞬时查询失败时也执行同一停止协调，不再继续派票。
- **执行记录关联**：`wb_agent_execution_open` 保存可选 `run_id`；`package/manifest.json` 的 `wb_agent_execution_open.inputSchema` 同步接受 `run_id`（live 验证发现缺 schema 会导致 flow 同步校验失败，已补 fixture 断言）；随包 `workbench.pipeline.json` 的 `req_open`/`proto_open`/`spec_open` 传 `/run_id`；`dev_run` 把 run_id 透传给 `ticket_start`/`execution_open`。
- **防幽灵完成**：`agent.rs` 的 `execution_watch` 在每轮检查 execution 终态、`session_status.interrupted`、关联 run 终态/`paused(interrupted)`；`recover_watches` 同样在恢复前检查，不把重启丢失的 turn 当成功；`requirements.rs` 把最近 run 的 `cancelled`/`failed` 投影为 `stopped_failed` 并写 `flow_error.status/message`，保留现有重试入口。
- **版本与测试**：agent 新增租约/状态/重启事件发布测试和原有 175 项回归；webxui 新增停止协调、dev_run 任务取消、watcher/recover 中断、需求取消状态测试；全量结果见 Verification。

## Verification

- agent 全量 `cargo test`：182 项通过（`turn_leases` 单测覆盖 running→interrupted 只转一次、新回合覆盖、删除清理；`session_addressing_tests` 覆盖状态暴露、重启后 `agent.turn.interrupted` 发布、失败重试、无宿主桥静默、正常回合清理租约；原有 175 项回归含失败/取消通知）。
- webxui 全量 `cargo test`：217 项通过（停止协调取消 execution/watch/dev_run/agent 会话/pending Decision、旧 run 不误停新 run、agent 中断的需求阶段取消关联 run、开发票据保持 interrupted 并打开失败 Decision、watcher/recover 不误发完成、cancelled/failed 需求投影、manifest 接受 run_id 与 pipeline 透传）。
- host：ADR-0079 的 `service.flow_run_changed` 发布、授权订阅与 live 验证通过；宿主单元测试与已知基线失败的说明见 ADR-0079 Verification。
- 真实宿主（2026-12-27，host 0.2.17 / agent 0.41.139 / webxui 0.3.168）：
  - 取消在飞要求阶段 run `run-1798359355701-1`：WebXUI 收到 `service.flow_run_changed`，`flow.run.stopped` 记录 execution 取消、watch 任务取消、pending Decision 取消 1 张；execution 状态 `cancelled`/`stop_source=flow`；agent 会话 running 变 false；`turn-leases.json` 清空；临时需求 `req-0004` 状态变 `stopped_failed` 且 `flow_error.status=cancelled`/`message=流程已取消`（验证后已删除）。
  - 强制终止 agent 进程模拟回合中断（run `run-1798359471108-2`）：宿主自动重启 agent 后租约从 running 转 interrupted；WebXUI 收到 `agent.turn.interrupted` 与 `service.flow_run_changed`，execution 标记 `interrupted`/`stop_source=agent`，关联 run 取消并记录 `flow.run.stopped`；`session_status.interrupted=true` 且带 `interrupted_turn`；验证后临时需求已删除。
  - 取消带 pending approval 的在飞 run：取消后 `agent.session_status.pending_approvals_count` 从 1 变为 0，租约清空，execution 为 cancelled（验证后临时需求已删除）。
- 未覆盖/残留：`paused(manual)`、`paused(journal_limit)`、`paused(interrupted)` 的工作台暂停/恢复 UI 未做；旧版本没有 `run_id` 的 dev_run 后台任务无法按 run 定位；flow 停止事件查询 host 权威 run 失败时，运行中的 dev_run 会在下一轮回查 run 并停止派发（watcher 也在下一轮停止），但需求状态刷新依赖后续列表查询；历史已归档会话遗留的 interrupted 租约不会自动回扫（新归档会清理）。

## Out of scope

- `paused(manual)` / `paused(journal_limit)` 的工作台暂停/恢复 UI。
- 通用外部 agent 驱动 API、自动 agent 重试策略、工作区自动回滚/快照。
- flow 原生待办/队列/触发器、异步 task 句柄、能力流式。
- 子流 on_pause、flow minor 兼容。
