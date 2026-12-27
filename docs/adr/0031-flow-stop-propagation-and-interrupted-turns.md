# flow 停止传播与 agent 回合中断恢复

## Status

Proposed（2026-12-27；实施票待开）。补充 [ADR-0030](0030-flow-polling-convergence.md) 的事件驱动后台任务契约；跨仓依赖 plugin-manager [ADR-0079](https://github.com/webxxxxx/plugin-manager/blob/main/docs/adr/0079-flow-run-changed-event.md)。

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
   - 关联范围优先用 run input 的 project/requirement 过滤；旧的无 requirement 范围 run 只匹配同项目且无 requirement 的执行记录，避免误停其他并行需求。
   - 收到 `agent.turn.interrupted` 时：按 `session_id` 找 open 执行记录，标 `interrupted` 并取消其 watch；需求/原型/规格阶段的执行取消其关联 flow run（run_id 从 `<run_id>-<stage>` 幂等键推导），开发票据执行调用 `ticket_fail` 产生失败 Decision（不再只等宽限期）；同一执行重复事件/迟到事件幂等。
   - `execution_watch` 在每轮回查后若发现执行记录已不是 open/active 或 `session_status.interrupted=true`，停止且不发完成信号；`recover_watches` 同样检查 `interrupted` 和关联 run 是否已终态/`paused(interrupted)`，不把重启后的丢失 turn 当成功。
   - `dev_run` 取消任务后不再派发新票；已启动但被停止的执行由上述协调标记。

3. **需求状态暴露停止事实。**
   - `requirements.rs` 的派生把最近 run 的 `cancelled`、`failed` 映射为 `stopped_failed`，并在 `flow_error` 中给出 `run_id`、状态与原因（取消用“流程已取消”，失败用现有错误 detail）；保留现有 UI 的“重新启动流程”入口。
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

## Verification

- agent：turn lease 写入/清理/启动转中断/状态暴露/中断事件发布与失败重试的测试；正常回合、失败回合、取消回合、插件重启后 status 区分。
- WebXUI：flow run cancelled/failed 触发执行取消、watch/dev_run 取消、agent.cancel、pending Decision 取消、工作区不变；agent interrupted 在需求/原型/规格阶段取消关联 run、在开发票据生成失败 Decision；watcher/recover 不误发完成信号；需求状态 cancelled/failed 显示 stopped_failed + flow_error。
- host：ADR-0079 的 `service.flow_run_changed` 发布与订阅测试通过。
- 全量 `plugins/agent`、`plugins/webxui` 测试通过；真实宿主取消一条在飞 run，确认 agent 会话停止、watcher/dev_run 不再运行、没有幽灵完成信号；记录验证结果与未覆盖项。

## Out of scope

- `paused(manual)` / `paused(journal_limit)` 的工作台暂停/恢复 UI。
- 通用外部 agent 驱动 API、自动 agent 重试策略、工作区自动回滚/快照。
- flow 原生待办/队列/触发器、异步 task 句柄、能力流式。
- 子流 on_pause、flow minor 兼容。
