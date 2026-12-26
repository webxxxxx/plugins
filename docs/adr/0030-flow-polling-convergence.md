# flow 轮询收敛：agent 会话事件与 WebXUI 事件唤醒

## Status

Accepted（2026-12-27）。实施票 [#128](https://github.com/webxxxxx/plugins/issues/128)。补充 [ADR-0029](0029-sdk-event-bus-and-agent-events.md) 中“flow 轮询收敛”的未完成部分。

## Context

### 当前事实

1. **宿主事件总线已可用，但只用于审批/提问。**
   - 宿主 0.2.16 支持 `svcd.events_publish` / `events_subscribe`，插件只能发布自身命名空间主题，事件 live-only、不持久化、每 topic 每轮合并、落后发 `Reset`（host ADR-0074/0078）。
   - agent 已通过 `svcd.events_publish` 发布 `agent.approval.requested`、`agent.approval.resolved`、`agent.question.requested`、`agent.question.resolved`，分别位于
     `plugins/agent/src/plugin/lifecycle.rs`（审批 notifier）和
     `plugins/agent/src/plugin/question_events.rs`（question 集合差分）。
   - WebXUI 的 `plugins/webxui/src/workbench/host_events.rs` 只订阅上述四个 topic；启动和收到 `Reset` 时调用 `agent::reconcile_all` 补查，事件处理只更新 Decision，不唤醒任何后台循环。

2. **agent 有回合状态，但只推送 UI 通知，不发布宿主事件。**
   - `plugins/agent/src/plugin/helpers.rs::pump_run` 在回合开始/结束时更新 `InnerState` 并发出 `notifications/message` 的 `state` / `turn_done`（给 agent UI 用），回合结束状态由 `turn_status_for` 得到 `completed` / `failed` / `cancelled`。
   - `pump_run` 在回合结束后把 `running` 置 false、清理 background、再执行 `notify_flow` 和 `callbacks`；WebXUI 无法通过宿主事件获知这些状态变化。
   - agent 的 `extension_host_available` 只在真正有宿主桥时开启；单测/独立运行模式不访问宿主事件。

3. **需求/原型/规格阶段的 watch 仍在 1 秒轮询。**
   - `plugins/webxui/src/workbench/agent.rs::execution_watch` 的循环每轮先 `Workbench::sleep_task(interval)`，再应用已解决的 Decision 并调用 `execution_get`（查 `session_status` / `pending_approvals` / `pending_interactions`）；会话空闲且无 pending 后发 flow 信号。
   - 默认 `interval_ms` 为 1000；`recover_watches` 恢复任务时传 `interval_ms: 250`。
   - `plugins/webxui/package/workbench-flows/workbench.pipeline.json` 的 `req_watch` / `proto_watch` / `spec_watch` 都写 `interval_ms: 1000`、`max_rounds: 28800`。

4. **开发阶段 `wb_dev_run` 也在 1 秒轮询。**
   - `plugins/webxui/src/workbench/dev.rs::run` 每轮 `dev_tick_for` 后 `sleep_task(interval)`；默认 1000，flow 的 `dev_run` 也传 `interval_ms: 1000`。
   - `dev_tick_for` 同步所有执行会话、按 deck 票据状态派发就绪票；`ticket_complete` / `ticket_fail` / `work_item_create` / `work_item_implement` 会修改 deck/执行，但当前不会唤醒正在等待的 `dev_run`。

5. **页面关闭不代表后台停止，但后台只能靠定时醒来。**
   - `Workbench` 的后台任务由插件的 `BackgroundRuntime` 托管，生命周期随插件而不是浏览器页面；因此当前“页面关闭仍推进”的路径是存在的。
   - 真正的缺口是状态变化到下一次检查之间最长约 1 秒（恢复 watch 为 250ms）的延迟，以及多需求并行时每个 watch/dev_run 持续发起的无效 RPC。

6. **已有兜底与约束不能删。**
   - 审批/提问 Decision 的 `wb_decisions_list` 对账、启动/订阅 `Reset` 的 `reconcile_all`、`session_audit` 最终核对是事件丢失时的兜底。
   - 现有单元测试用很小的 `interval_ms`（5/10/250ms）驱动 FakeAgent；新循环必须保留该参数作为兜底间隔，避免破坏测试和异常恢复。

## Decision

1. **agent 新增宿主事件 `agent.session.state_changed`。**
   - 回合开始时发布 `{session_id, turn_id, running: true, state: "running"}`；回合结束并更新运行态后发布 `{session_id, turn_id, running: false, state: "idle", status}`，`status` 为 `completed` / `failed` / `cancelled`。
   - 发布走异步 `svcd.events_publish`；失败只记 warning，不阻塞回合、不影响 flow 通知或 callback。
   - 只在 `extension_host_available` 为真时发布；没有宿主桥的测试/独立模式保持静默。
   - 审批/提问导致的等待语义继续由既有 `agent.approval.requested/resolved`、`agent.question.requested/resolved` 事件表达；WebXUI 对所有事件都只当失效提示，醒来后回查权威 `session_status` / pending 列表，不把事件 payload 当状态本身。

2. **WebXUI 增加进程内唤醒，不把事件写入业务状态。**
   - 新增 `WorkbenchWake`（`Mutex<u64>` 代次 + `Condvar`）；事件处理、`Reset` 后的补查、以及工作台内部会改变等待条件的成功写入调用 `notify`。
   - `host_events` 订阅集合加入 `agent.session.state_changed`；每个已识别事件处理后唤醒，`Reset` 补查后唤醒。
   - 内部唤醒点至少包括：`wb_decisions_resolve` 成功、`wb_dev_ticket_complete` / `wb_dev_ticket_fail` 成功、`wb_work_item_create` / `wb_work_item_implement` 成功。
   - 唤醒只是提示：每个后台循环仍执行原有的权威查询与对账逻辑，不缓存事件内容。

3. **`wb_agent_execution_watch` 和 `wb_dev_run` 改成“立即检查 + 事件唤醒 + 低频兜底”。**
   - 启动/恢复后先立即做一轮检查（不再先睡一个间隔）；之后等待 `WorkbenchWake` 或兜底超时，被取消时及时退出。
   - `interval_ms` 保留为兜底对账间隔；默认改 15000ms；`workbench.pipeline.json` 的 watch/dev_run 节点改为 15000ms。`max_rounds` 保留为最多唤醒/对账轮数，避免事件风暴或无限等待。
   - `recover_watches` 不再强制 250ms 兜底，按默认 15000ms；恢复时仍先立即检查，必要时补发 flow 信号。
   - 等待期间不发起 agent/deck RPC；只有事件唤醒或兜底到期才执行原有的 `execution_get` / `dev_tick_for`。

4. **保留所有既有事实源和兜底。**
   - 不新增持久化事件、ack、重放、通配符订阅；不把事件当作 Decision/票据/会话状态的事实源。
   - `wb_decisions_list` 对账、启动/Reset 补查、`recover_watches`、`session_audit` 都不删除。
   - 事件丢失或工作台外部直接改 deck 文件时，最长在一个兜底间隔（默认 15 秒）后自愈。

5. **本轮不扩大成“通用 agent 驱动接口”。**
   - 不新增通用 HTTP/RPC 入口，不改变 G1/G2/G4 人工门和自动 resolver 策略，不做 flow 原生待办/队列/触发器、异步 task 句柄、能力流式。
   - 目标是让现有工作台 flow 对 agent 的驱动从轮询变成事件唤醒；“外部接口启动并自动完成 WebXUI 类工作”仍需另票处理通用编排、自动门策略和真实端到端验收。

## Consequences

- 正常路径的 watch/dev_run 响应由 1 秒级轮询降到事件到达后立即回查；多需求并行时不再由每个执行每秒发起会话/审批/交互 RPC。
- 事件丢失、订阅 `Reset`、后台重启期间仍由一个兜底间隔收敛；不承诺事件零丢失，也不改变审批/提问的权威来源。
- `WorkbenchWake` 是进程内广播，任一事件会唤醒所有当前 watch/dev_run 重新对账；任务数量预期是单项目多需求的小规模，先不做按 session 精确路由。
- 事件可能在回合结束时和 `notify_flow` 同时触发，flow 信号仍按既有幂等 key 收敛；重复唤醒不会创建重复 Decision 或重复票据执行。同一回合的 running/idle 发布任务相互独立，不保证到达顺序；消费方只把事件当失效提示并回查权威状态。
- 测试仍需用短 `interval_ms` 覆盖兜底路径，并新增长间隔下由事件唤醒的路径；真实宿主部署后需验证页面关闭时多需求并行和审批/提问的端到端流程。

## Verification

- agent：回合开始/结束各发布一次 `agent.session.state_changed`，payload 含 session/turn/状态/终态；发布失败不影响回合；`extension_host_available=false` 不发布。
- webxui：`WorkbenchWake` 事件唤醒先于超时；watch 在 60 秒兜底间隔下可被事件立即唤醒并完成；`dev_run` 在 60 秒兜底间隔下由票据完成事件唤醒派发下游票；`host_events` 收到新 topic 会唤醒且审批/提问处理不变；旧的小间隔测试通过；启动/Reset 补查后调用同一 `notify_wake`，`recover_watches` 恢复逻辑保留（本轮由宿主日志验证恢复，不新增 Reset 专用单测）。
- flow：`workbench.pipeline.json` 校验通过，watch/dev_run 的 `interval_ms` 为 15000。
- 宿主部署验证：页面关闭/无 WebXUI 页时审批、提问、阶段完成、开发票据推进不依赖 1 秒轮询；记录验证结果和未覆盖场景。

## 实施记录（2026-12-27，票 #128）

- agent 新增 `plugins/agent/src/plugin/session_events.rs`：`agent.session.state_changed` 回合开始/结束发布；`pump_run` 提取到 `plugins/agent/src/plugin/pump.rs`（同时消除 `helpers.rs` 超预算），在更新运行态后发 idle（带 `completed`/`failed`/`cancelled`），`chat.rs` 传入 `extension_host_available`；发布异步、失败 warning、无宿主桥不发布。新增测试：状态事件发布、发布失败隔离、无桥静默。
- WebXUI 新增 `plugins/webxui/src/workbench/wake.rs`（`WorkbenchWake`）并在 `tasks.rs` 暴露 `wake_generation`/`notify_wake`/`wait_for_wake`；`host_events.rs` 订阅集合加入 `agent.session.state_changed`，每个已识别事件和 `Reset` 补查后唤醒；`mod.rs` 的 `wb_decisions_resolve`、`dev.rs` 的 `wb_dev_ticket_complete`/`wb_dev_ticket_fail`/`wb_work_item_create`/`wb_work_item_implement` 成功后唤醒。
- `wb_agent_execution_watch` 与 `wb_dev_run` 改为立即检查 + 事件唤醒 + 低频兜底；默认兜底 15000ms；`workbench.pipeline.json` 的 `req_watch`/`proto_watch`/`spec_watch`/`dev_run` 均改为 15000ms；`recover_watches` 不再强制 250ms。等待期间无 agent/deck RPC；`max_rounds` 保留为最多唤醒/对账轮数。
- 验证：agent `cargo test` 175 项通过（含新事件发布、失败隔离、无桥静默测试）；webxui `cargo test` 209 项通过（含 WorkbenchWake 2 项、watch 事件唤醒/取消/立即检查、dev_run 票据完成唤醒、host_events 新 topic 唤醒、pipeline 15000 断言）；flow fixture 校验通过；JSON/manifest 校验通过；`node tools/size-lint.mjs` 检查中 `helpers.rs` 已不再超预算（其余存量违规未变）。
- 宿主部署：因存在暂停中的 `run-1798318887212-3`（wait_id `dev_wait#1`），按同版本原地更新 agent 0.41.138 / webxui 0.3.167，避免 binding 版本变化打断 run。部署后 `webxui` 日志确认“已订阅 agent 审批/提问/会话事件”，`workbench watch recovery` 正常；用新建后台会话跑一次无工具真实回合并删除，`webxui` 收到两次 `agent.session.state_changed`，原暂停 run 状态未变。直接使用 agent UI 不新增 UI 通知，只有宿主总线上的回合开始/结束两次异步发布。
- 未覆盖：真实模型多需求并行全流程/页面关闭后的完整开发推进未在本轮重新 dogfood（需另开验收）；当前重启用过标准/复合 spk 真实 store 安装验证仍按 ADR-0028 的既有缺口处理。发布版本号待暂停 run 收口后再升。

## Out of scope

- flow 原生人工任务列表（`flow.todos.list`）、全局事件触发器/webhook、异步 task 句柄、能力流式。
- 通用“通过一个接口驱动任意 agent 工作”的外部编排 API。
- 自动越过 G1/G2/G4 或自动审批所有风险工具。
- 子流 on_pause、flow minor 兼容。
