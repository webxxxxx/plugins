# 停止原因透传与开发失败恢复入口统一

## Status

Proposed（2026-12-27；实施票待开）。补充 [ADR-0031](0031-flow-stop-propagation-and-interrupted-turns.md)：保留停止传播与中断租约契约，修正其中“阶段中断显示为普通取消”和“开发票据中断同时出现 Decision 与需求重试入口”的缺口。

## Context

### 当前事实

1. **host 已经保存取消原因，但需求展示没有使用。**
   - host `src/flow/run/apply.rs` 在 `run.cancelled` 带 `reason` 时写入 `RunView.error = {class:"cancelled", detail: reason}`；`flow.runs.get` 返回该 `error`。宿主事件 `service.flow_run_changed` 的 `reason` 也来自同一字段。
   - WebXUI 的 `workbench/stop.rs` 在 agent 回合中断时用英文 `"agent turn interrupted"` 作为 execution `stop_reason`、flow run 取消 reason（以及开发票据失败 Decision 的原因文本）。
   - `workbench/requirements.rs` 把最新的 `cancelled` run 一律显示为 `"流程已取消"`，完全不读 `run.error.detail`；`flow_error` 只有 `run_id/message/status/started_at/finished_at`，没有 `stop_source`。因此 agent 中断和用户手动取消在需求列表里不可区分。
   - agent 中断路径下 execution 记录有 `stop_source="agent"`；flow 停止协调标记录时写 `stop_source="flow"`；该字段目前没有进入需求视图。

2. **开发票据中断会留下两条互相竞争的恢复入口。**
   - `stop.rs::interrupt_execution_by_id` 对开发票据先标 execution `interrupted`，再调用 `dev::ticket_fail`（`execution_status=interrupted`）：票据 `blocked`、写失败 comment、创建 pending 的 `agent.failure` Decision（选项 retry/ai/back/cancel）。
   - `dev::run` 的下一轮 `dev_tick_for` 看到没有活跃/可派发票据且未全部完成时返回 `stalled=true`，后台 `wb_dev_run` 立即发 `development.done`（`ok=false`），flow 在 `dev_check` 失败；需求派生为 `stopped_failed` 并显示“重新启动流程”按钮，同时 `agent.failure` Decision 仍为 pending。
   - pending `agent.failure` Decision 的处理（`mod.rs::handle_failure_decision`）会先把票据 `blocked -> todo`，再检查 `active_run_for`：有活跃 run 就不起新 run，无活跃 run 才起新 run。它在重新排队后没有再 `notify_wake`。
   - `wb_requirements_implement` 只检查 `active_stage_for`/状态/阻塞依赖，不知道 pending failure Decision，也不重新排队 blocked 票据。用户在需求行点“重新启动流程”会直接起一条新 run，但票据仍是 blocked，`dev_run` 再次 stalled，flow 再次失败；Decision 里再选 retry 时又可能和这条新 run 竞争。两条入口都没有单赢家。
   - `dev::ticket_fail` 当前在创建 Decision **之前**就 `workbench.notify_wake()`；即使改成等待 Decision，也可能先唤醒 `dev_run` 看到 `stalled` 且查不到 Decision，从而提前把 flow 失败掉。

3. **需求视图与 UI 的现状。**
   - `requirements.rs::derive` 生成每个需求的 `flow_error`；`requirement_view` 直接透传 `flow_error` 和 `flow_active`。
   - `package/payload/web/workbench-requirements.mjs` 的列表行在 `flow_error.message` 存在时显示“流程失败：...”，重试按钮只要 `status === "stopped_failed"` 且非 active/blocked/completed 就可用；没有 pending failure Decision 的提示或禁用条件。

## Decision

1. **把 agent 中断原因透传到需求 `flow_error` 与 `stop_source`。**
   - WebXUI 统一使用本地化原因常量 `agent 回合中断` 作为 agent 回合中断时 execution `stop_reason`、flow run 取消 reason、开发票据失败 Decision 的原因文本（替换 `"agent turn interrupted"`）。
   - `requirements.rs` 派生 `flow_error` 时：
     - `cancelled`：从 `run.error.detail` 取取消原因；detail 等于 `agent 回合中断` 时 `message` 直接用该原因，其它非空 detail 显示 `流程已取消：{detail}`，空 detail 显示 `流程已取消`。
     - `failed`：保持 `run_error_message(run)`；若对应 execution 的 `stop_source=agent`，在消息前加 `agent 回合中断：`。
     - 统一增加 `stop_source` 字段：优先取与该项目/需求/run_id 匹配的 execution 记录上的 `stop_source`（`run_id` 字段或 `<run_id>-<stage>` 幂等键）；没有记录但 detail 等于 agent 原因时记 `agent`，否则记 `flow`。
   - 不修改 host `RunView`/flow API；host 已经保留 `error.detail`，本票只让 WebXUI 消费它。需求详情/列表继续显示 `flow_error.message`，原因与来源成为可检查字段。

2. **`agent.failure` Decision 成为开发中断恢复的唯一入口，flow 等待 Decision。**
   - `dev::run` 在 `dev_tick_for` 返回 `stalled=true` 时，先查当前 project/requirement/effort 范围内是否有 pending `agent.failure` Decision：
     - 有则**不**退出、不发 `development.done` 失败信号，继续等事件/兜底唤醒；flow 保持 `paused(dev_wait)`、需求保持 active，不出现需求重试按钮。
     - 没有才按现有逻辑发 `development.done`（ok=false），flow 失败并进入 stopped_failed。
   - `ticket_fail` 把 `notify_wake` 移到创建 Decision 之后，确保 `dev_run` 醒来时能看到 pending Decision。
   - `handle_failure_decision` 保持 canonical 解决路径：retry/ai/back 把票据 `blocked -> todo`；若此时仍有活跃 run（正常等待中的 dev_run），只重新排队并唤醒，不另起 run；没有活跃 run 时才按现有门禁起新 run。重新排队/处理完成后补一次 `notify_wake`。
   - 需求派生新增 `pending_failure_decision`（存在时含 `id`、`ticket_id`、`reason`、`updated_at_ms`，否则 null）：由 pending 的 `agent.failure` Decision 经 `links.session_id -> execution -> project/requirement/effort` 映射得到。
   - `wb_requirements_implement` 在启动新 run 前检查需求是否有 pending failure Decision：有则返回明确错误并指向 Decision/票据，不启动、不清理会话、不再用 blocked 票据跑注定失败的新 run。列表/详情 UI 显示“有失败票据待处理，请先在待办中处理恢复方式”，并禁用重试按钮、在 title 说明原因。Decision 取消（`wb_decisions_cancel`）或解决为 `cancel` 后票据仍为 blocked 的边界保留为残余，后续可在票据/Decision 层单独处理。

3. **保持恢复语义单一：阶段中断是 stop-to-retry，开发中断是票据级决策恢复。**
   - 需求/原型/规格阶段仍取消关联 flow run，靠 `flow_error` 重试；原因是 agent 中断时用 `stop_source=agent` 和 `agent 回合中断` 明示，不再伪装为用户取消。
   - 开发票据不取消整条 flow，不自动重跑；等待 `agent.failure` Decision，由用户选择 retry/ai/back/cancel。

## Consequences

- 用户能区分“agent 中断”和“用户取消 flow”，需求详情/列表不再只显示笼统的“流程已取消”。
- 开发票据中断后只有 Decision 一条恢复入口：flow 在 dev_wait 等待，不会先失败再出现第二个重试按钮；解决 Decision 后继续同一条 run，避免重复 run 与 blocked 票据空转。
- `dev_run` 在等待 Decision 时任务保持 running，占一个后台任务/轮询线程，直到 Decision 解决或 flow 停止；轮询仍由事件唤醒 + 低频兜底驱动，`dev_run` 每轮回查 run 的停止保护不变。
- `wb_decisions_cancel`/Decision 解决为 cancel 后 blocked 票据的后续手工恢复未在本票统一；UI 不提供重开 Decision 入口，必要时仍走运维 API。
- 不影响 host 0.2.17 与 agent 0.41.139；只提升 webxui 版本。

## Verification

- `requirements.rs`：cancelled + agent 原因显示 `agent 回合中断` 且 `stop_source=agent`；普通取消带 detail 显示 `流程已取消：detail`；无 detail 仍显示 `流程已取消`；failed + agent stop_source 前缀；pending failure Decision 映射到 `pending_failure_decision`；`wb_requirements_implement` 在 pending Decision 时拒绝且不启动 run。
- `dev.rs`：`wb_dev_run` 在 stalled + pending failure Decision 时保持 running 不发失败信号；解决 Decision（cancel 或 retry）后按新状态收口/继续；`ticket_fail` 唤醒发生在 Decision 创建之后；retry 解决时若活跃 run 存在不新建 run。
- `agent.rs`/`stop.rs`：agent 中断原因常量替换后 execution `stop_reason`、cancel reason、Decision 问题文本一致；原有 217 项测试不回归并新增相应断言。
- 前端：列表/详情提示与重试按钮禁用逻辑；`workbench-ui-test.mjs` 相应纯逻辑测试（如可抽纯函数）；真实宿主验证需求中断后 `flow_error` 与决策恢复路径。
EOF