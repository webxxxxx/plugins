# 工作台 run 步骤条与事件驱动控制

## Status

Proposed（2026-12-27；实施票待开）。依赖 plugin-manager [ADR-0080](https://github.com/webxxxxx/plugin-manager/blob/main/docs/adr/0080-flow-run-progress-event.md) 的 `service.flow_run_progress`；补充 ADR-0030/0031/0032 的工作台运行态展示。

## Context

### 当前事实

1. **工作台没有 run 步骤条与操作控制。**
   - `requirements.rs::derive` 已有每个需求最近一条完整 run（`latest_runs_for_project`，含 `nodes/input/status/pause_reason/pause_node/wait_id/error`），但 `requirement_view` 只透传 `flow_active`、`flow_error`；没有把节点状态投影成步骤。
   - 前端 `package/payload/web/workbench.html` 的需求详情顶部只有标题、状态徽标、effort、阻塞、flow_error、正文、附件、ticket；没有步骤条或暂停/继续/取消按钮。
   - `workbench.js` 订阅 `notifications/message` 的 `workbench/event`，300ms 防抖后刷新；服务端 `host_events` 订阅宿主事件并 emit `workbench/event`。现有刷新链路是事件驱动的，不使用轮询。
   - 宿主 `FlowHost` trait 目前有 `get_run/list_runs/cancel_run/start_run/signal_run/submit_run`，没有 pause/continue；宿主控制面已有 `flow_pause`、`flow_continue`、`flow_cancel`，且 `flow.runs.continue` 对 `paused(journal_limit)` 等价于先 compact 再 continue（见 run.rs 注释与宿主测试）。

2. **宿主停止事件不足以驱动步骤条。**
   - `service.flow_run_changed` 只在终态和 `paused(interrupted)` 发布（ADR-0079）；运行中节点推进、gate/wait 暂停、手动暂停/继续不会触发，WebXUI 若只靠它刷新步骤条就会一直停在旧步骤。
   - 用户明确要求不引入轮询，因此需要宿主提供进度失效事件（ADR-0080）并让 WebXUI 订阅；UI 在收到事件后重新读取需求视图（其中包含权威 run 推导的步骤）。

## Decision

1. **宿主事件驱动刷新，禁止轮询。**
   - WebXUI `host_events` 订阅主题新增 `service.flow_run_progress`；收到后按 payload 的 `flow` 过滤出 `webxui.workbench.pipeline`，回查 `flow_run` 得到 `input.project_id`，emit `workbench/event`（`event:"flow.run.progress"`，带 `project_id`/`run_id`/status/pause 信息）触发现有前端防抖刷新；查询失败时也 emit 一个不带 project_id 的进度事件，让当前页面回源刷新（不丢提示）。
   - 不新增 `setInterval`/后台轮询任务，不修改 `interval_ms`；事件丢失由现有 WebXUI 启动/`Reset` 对账和用户操作后的刷新兜底；前端也不轮询 run 状态。
   - 操作按钮调用后端能力，成功后立即刷新一次（不是轮询），并依赖宿主进度/停止事件刷新后续状态。

2. **需求视图增加步骤条数据（后端单一来源）。**
   - `requirements.rs::derive` 从最近一条 run 计算 `flow_run`，随 `requirement_view` 返回：
     - `run_id/status/pause_reason/pause_node/wait_id/error/started_at/finished_at`；
     - `current_step`（`requirement/g1/prototype/g2/spec/development/g3/g4` 之一或 null）；
     - `steps`：固定 8 步（需求拆解、G1 确认、原型生成、G2 确认、规格复核、开发执行、G3 规则门、G4 发布确认），每步 `{id,label,state}`，`state` 为 `pending|active|waiting|done|failed|skipped|cancelled`。
   - 步骤状态由 run `nodes` 状态 + `input.start_stage`（起点前的步骤视为已通过）+ `status/pause_reason/pause_node` + 需求 completed 状态推导；当前步优先取 active/waiting/failed，否则运行中取第一个未完成步；开发步骤的 ticket 进度由前端用 `related_tickets` 显示 `done/total`，不新增事实源。
   - 没有 run 时 `flow_run=null`；不伪造步骤。req/proto/spec 阶段的取消/中断仍保留 `flow_error` 与重试语义（ADR-0032）。

3. **新增 run 操作能力与按钮状态机。**
   - `FlowHost` 新增 `pause_run`（`svcd.flow_pause`）与 `continue_run`（`svcd.flow_continue`）；`PeerFlowHost` 接线；测试替身保持默认错误。
   - 新能力 `wb_requirement_run_action`，参数 `{project_id, requirement_id, action:"pause"|"continue"|"cancel", reason?}`：解析该需求当前活跃/latest run，校验属于该 project/requirement，按 action 调宿主；返回 `{accepted, run_id, action}`；无 run 或宿主拒绝返回明确错误。cancel 未给 reason 时默认 `"用户在工作台取消"`；不在此能力里直接改需求记录或把 flow 失败；停止传播继续由 `service.flow_run_changed` + stop 协调负责。
   - 前端纯函数 `flowRunStatusLabel(run)`、`flowRunActions(run)` 放入 `workbench-model.mjs` 并由 `workbench-ui-test.mjs` 覆盖：
     - `running/queued`：运行中/排队中；`running` 显示“暂停 + 取消”，`queued` 仅显示“取消”；
     - `paused(manual)`：手动暂停；显示“继续 + 取消”；
     - `paused(journal_limit)`：日志达到上限；显示“压缩并继续 + 取消”（调用 continue）；
     - `paused(gate|wait_input|wait)`：显示等待人工确认/等待输入/等待信号，不显示“继续”，仅显示“取消”，提示去待办/原型/agent 处理；
     - `paused(interrupted)`：显示执行中断（需人工恢复），不显示“继续”，仅显示“取消”（后续恢复 UI 另票）；
     - terminal（`succeeded/failed/cancelled`）：只读，无暂停/继续/取消按钮。
   - 前端在需求详情顶部渲染步骤条、run 状态/当前节点与操作按钮；取消按钮使用现有 `confirmAction` 二次确认（danger），暂停/继续直接执行；按钮调用 `wb_requirement_run_action` 后刷新当前项目/详情；失败显示现有 toast/错误提示。步骤条和按钮都用原生 button + aria-current/aria-label。
   - 不修改宿主停止事件语义；不增加轮询；不新增自动继续/自动重试策略。

## Consequences

- 工作台需求详情可以看到当前流程步骤、当前节点/暂停原因，并按 run 状态暂停、继续、取消；状态更新走宿主进度事件 + 工作台事件，不用轮询。
- 每个节点的进度事件会让 WebXUI 回查一次 flow_run 并触发前端 300ms 防抖刷新；高频 flow 会产生较多事件，后续可按 run/项目节流（本票不做轮询式节流定时器）。
- 新能力依赖 host 0.2.18（`service.flow_run_progress`）；webxui `minSvcd` 提升到 0.2.18，host 版本 0.2.18。
- 步骤条在 `paused(gate/wait_input/wait)` 只取消不继续，避免绕过人工门/等待信号；`paused(interrupted)` 的恢复（recover retry/fail）仍不在本轮做，仅显示中断并提供取消。

## Verification

- host：ADR-0080 的白名单/known namespace/worker 签名去重/进度事件/真实订阅测试通过；宿主部署 0.2.18。
- webxui：需求视图步骤推导测试（running 当前步、gate 暂停 waiting、failed 失败步、development 起点前置步 done、skipped 分支）；`wb_requirement_run_action` 的 pause/continue/cancel 参数解析、run 归属校验、宿主调用与错误路径；`host_events` 收到 `service.flow_run_progress` 后 emit `workbench/event`/wake；前端纯逻辑测试覆盖状态标签与各状态按钮集合；全量 `cargo test` 通过。
- 真实宿主：部署后启动临时需求 run，日志确认 WebXUI 收到 `service.flow_run_progress`；通过 `wb_requirement_run_action` 调用 pause/continue/cancel，确认宿主 run 状态变化且需求视图 `flow_run.steps/current_step` 随事件刷新；无轮询定时器/无 `interval_ms` 变更。验证后清理临时需求。
