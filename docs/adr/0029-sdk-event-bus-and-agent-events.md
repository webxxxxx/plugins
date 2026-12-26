# SDK 事件总线与 agent 审批/question 事件化

## Status

Accepted（2026-12-27）。已实现：host 0.2.16 + agent 0.41.138 + webxui 0.3.159；实施跟踪 #127；宿主事件发布/订阅能力跟踪 [plugin-manager#1179](https://github.com/webxxxxx/plugin-manager/issues/1179)。部分取代 ADR-0023 中点对点 `chat.callbacks` 的审批/提问用途。flow 轮询收敛的后续见 [ADR-0030](0030-flow-polling-convergence.md)（拟实施）。

## Context

当前插件事件有两条路：

- 宿主事件总线：`Context::host_events()` / `HostEventReceiver`，插件用 `svcd.events_subscribe` 订阅；宿主发布只覆盖 `service.config_changed`，插件不能发布。
- WebXUI 审批：agent 0.41.137 通过注入的 notifier 直接调用 `webxui.wb_agent_approval_event`。

直接调用解决了即时同步，但：

- 普通 agent UI 会话的审批也会发一次没有 WebXUI 订阅者的调用；
- agent 与 WebXUI 互相知道服务名/能力名，其他插件无法复用；
- question 仍靠 `wb_agent_interaction_check` 轮询；
- flow 的 `wb_agent_execution_watch`、`dev_run` 和部分 wait 之外的状态观察仍是周期轮询。

## Decision

1. **SDK**：在宿主 `svcd.events_publish` / `events_subscribe` 之上提供 `Peer::publish_event`、`Peer::subscribe_events`、`Peer::unsubscribe_events`；明确 topic 命名 `<plugin>.<event>`、live-only、`Reset`、无订阅者成功、消费方回源等语义。SDK 不硬编码具体领域事件名。
2. **agent**：发布 `agent.approval.requested`、`agent.approval.resolved`；question 发布 `agent.question.requested` / `agent.question.resolved`。超时按 resolved(deny, reason=timeout) 发布。发布失败不阻塞审批/提问流程。删除直接调用 WebXUI 的 notifier 与普通会话的跨插件调用。
3. **WebXUI**：订阅 `agent.approval.*`、`agent.question.*`，收到后走内部 approval/question 处理并发出 workbench UI 刷新事件；删除 `wb_agent_approval_event` 能力及其注册、删除 `execution_watch`/`dev_run` 中对 `interaction_check` 的轮询。保留 `wb_decisions_list` 对账和启动/Reset 补查，作为事件丢失兜底；`session_audit` 是最终事实核对。
4. **flow 轮询盘点**：
   - `wb_agent_execution_watch`（req/proto/spec watch）仍轮询 session 状态；候选改为 agent turn/state 事件，先保留 1s 轮询直到事件语义覆盖 running/paused/turn_done。
   - `dev_run` 的 1s 调度循环候选改为 ticket/agent turn 事件；在事件可覆盖“票据完成/失败/可派发”前保留。
   - `requirements.done`、`prototype.generated/submitted`、`development.done` 等 flow wait 已是 signal/事件机制，不改成轮询。
   - `wb_requirements_implement` 的 flow 同步、`wb_decisions_list` 的最终对账保留。
5. **删除清单**：agent 的 WebXUI 直接 notifier；WebXUI `wb_agent_approval_event`、外部无调用方的旧检查入口；不再使用的审批/提问轮询代码与旧测试；迁移完成前保留兼容兜底时必须在 ADR/runbook 注明何时删除。

## Consequences

- agent 在普通 UI 使用审批/提问时不再发跨插件调用；WebXUI 离线或无订阅者不影响 agent。
- 审批/question 的实时性来自订阅，丢事件时由刷新/启动对账补齐；不做持久化重放。
- 两仓需要协调发布：宿主先提供 publish，再发布 SDK/agent/WebXUI；旧点对点能力在迁移验证后删除。
- flow 轮询不是一次性全部移除：先迁移审批与 question，再按 turn/state 事件覆盖度收敛 execution_watch 与 dev_run，并在 runbook 记录保留原因。
