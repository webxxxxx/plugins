# 0222 WebXUI 恢复态按真实执行投影，并从缺失工作的阶段继续

- 日期：2027-01-03
- 状态：Accepted
- 关联 issue：#321
- 关联代码：`plugins/webxui/src/workbench/requirements.rs`、`mod.rs`、`host_events.rs`、`plugins/webxui/package/payload/web/workbench-model.mjs`、`workbench.js`
- 关联 ADR：ADR-0220、ADR-0087

## 背景与事实

- 现场（2027-01-03）：PdfCraft 需求 `req-0001` 的最新 delivery run `run-1798903374007-0` 仍为 `failed`（failed 节点 `dev_check`，错误“development 阶段仍有 2 张实施票未完成”），而旧 dev 托管会话 `session-1798904479258637800` 的 `running=true`，Agent 正在继续 #06/#07。
- WebXUI 的需求状态当前只从 run 状态推导：`requirements.rs::derive` 把 `failed` 映射为 `stopped_failed`，`flow_error` 展示失败原因；票状态来自 Deck，`wb_flow_ticket_project` 只在正常 dev segment 的 `on_start` 时标 `doing`。恢复走直接对话时既没有新的 flow WorkUnit，也不会触发 segment `on_start`，所以页面仍显示“已停止/失败”和“待实施”。
- #319 的 `action=retry` 只把 `failed_node` 交给宿主重试。对于本现场，failed 是 `dev_check`、`dev` 已 succeeded；只重试 `dev_check` 会再次因未完成票失败，无法从真正缺失工作的 `dev` 阶段继续。宿主 ADR-0087 已支持把上游 succeeded 阶段作为 retry 目标。
- Agent `sessions_list` 返回每个会话的 `running`、`managed_work_unit_id`（格式 `wu-<run_id>:<node>:<generation>`）与 `workspace`；WebXUI 已通过 `AgentHost` 使用该能力做清理。`agent.session.state_changed` 事件在回合开始/结束各发布一次，含 `session_id` 与 `running`，可作为 UI 失效提示，避免轮询。

## 决策

1. **需求状态叠加恢复态**：`derive` 在最新 delivery run 为 `failed`/`cancelled` 时查询 Agent `sessions_list`；若存在 `running=true` 且 `managed_work_unit_id` 以 `wu-<该 run_id>:` 开头的托管会话，则该需求投影为 `running`、`flow_active=true`、`flow_error=null`，`flow_run` 加 `recovering=true`、`recovery_stage=<node>`、`recovery_session_id`，并把对应步骤标为 `active`、当前步骤指向该步骤。真实 run 状态不变，仍以宿主 run 为权威；该层是“正在恢复执行”的只读投影。
2. **票状态跟随恢复会话**：恢复 stage 为 `dev` 时，若关联实施票中没有 `doing`，按 `tracker::ticket_rows_for_slug` 的顺序取第一张未完成且可开始的票（优先 ready；否则第一张未完成）投影为 `doing`；若已有 `doing` 则保留。该投影同时用于需求详情 `related_tickets` 与项目工作项 `wb_tickets_list`，不改 Deck 文件；正常 flow 的 `on_start` 写回仍是持久化事实源。
3. **恢复目标阶段选择**：`wb_requirement_run_action {action:"retry"}` 与 `flow_run_view` 的 `retry_node` 使用同一逻辑：failed 节点为 `dev_check`、`dev` 节点 `succeeded`、且该 effort 仍有未完成实施票时，选择 `dev` 作为 retry 目标；否则选择 failed 节点。前端 RunView 按钮与启动按钮使用 `retry_node`，文案区分“继续未完成阶段”与“重试失败节点”。
4. **实时刷新**：WebXUI 额外订阅 `agent.session.state_changed`，收到后发 `workbench/event {event:"agent.session.state_changed", payload:{session_id,running}}`，前端现有防抖刷新会重新回源当前项目。只转发标识与运行布尔值，不带会话内容；不改 flow run 或 Agent 状态。
5. **前端恢复态语义**：`flowRunStatusLabel` 在 `recovering=true` 时显示“恢复执行中”；`flowRunActions` 在恢复态不给出 pause/cancel/retry（宿主 run 仍 failed，这些操作不适用）；`flowRunPauseHint` 说明正在按未完成任务继续。需求列表/详情隐藏失败错误并显示“运行中”。

## 取舍

- 不直接把需求状态持久化为 running，也不改写宿主 run：恢复态由 Agent 会话实时推导，会话结束后自动回到真实 run 结果（若 run 仍 failed 且有 failed 节点，则重新显示可重试）。
- 不在 WebXUI 自动把票写为 `doing`：避免列表查询产生写入副作用；数据修复另做。正常流仍由 segment `on_start` 写票。
- 恢复态不提供取消/暂停：这些动作需要宿主 run 处于活动状态；用户应等恢复回合收口后再按真实 run 结果操作。
- `dev_check` 失败选择 `dev` 的条件限定在可确认有未完成实施票且 `dev` 已成功；其他 failed 节点仍按原 failed 节点重试，避免误重跑。

## 验证方式

- Rust：构造 failed run + running Agent 会话（`managed_work_unit_id=wu-<run>:dev:1`）的 FakeAgent，断言需求 `status=running`、`flow_active=true`、`flow_error=null`、`flow_run.recovering=true`、`recovery_stage=dev`、步骤 current_step=development、关联票 #06 `status=doing`；会话 `running=false` 时仍显示 stopped_failed。
- Rust：failed run 的 failed 节点为 `dev_check` 且存在未完成票时，`flow_run.retry_node=dev`；`action=retry` 调用宿主 `retry_run {id, node:"dev"}`。无可重试条件时仍用 failed_node。
- Rust：`wb_tickets_list` 在恢复态把当前票投影为 `doing`；非恢复态保持 Deck 原状态。
- JS：`flowRunStatusLabel` 恢复态标签、`flowRunActions` 空动作、`flowRunPauseHint` 文案、`requirementRetryControl` 与 RunView 使用 `retry_node`；`startRequirementFlow` 仍调用 retry action（由后端选节点）。
- 事件：`agent.session.state_changed` payload 只产 `workbench/event` 失效提示；flow 事件行为不变。
- 现场：加载 WebXUI 新版本后截图应显示需求运行中、#06 实施中；旧 run 数据修复在逻辑验证后单独进行。

## 实现记录

- `requirements.rs`：新增 `RecoveryOverlay`、`active_recoveries`、`step_for_node`、`flow_run_recovery_view`、`retry_target_node`、`active_dev_ticket_id`；`Derived` 携带 recoveries。`derive` 在 failed/cancelled 最新 run 匹配 running 托管会话时投影 running/flow_active、清空 flow_error、改写 flow_run/steps；`requirement_view` 对 stage=dev 的当前票叠加 doing；`run_action` 在 failed=dev_check 且 dev succeeded、仍有未完成票时把 retry 目标改为 dev。
- `mod.rs`：`tickets_list` 复用 `active_recoveries` 与 `active_dev_ticket_id`，把当前 dev 票投影为 doing/`recovery_active`，不修改 Deck。
- `host_events.rs`：订阅第三主题 `agent.session.state_changed`，只转发 `session_id` 与 `running` 为 `workbench/event`；新增纯函数 `message_for` 与两项单测。
- 前端 `workbench-model.mjs`：`requirementRetryControl` 使用 `retry_node`；`flowRunStatusLabel` 恢复态显示“恢复执行中”；`flowRunActions` 恢复态返回空；`flowRunPauseHint` 提示按当前进度重试且不追加用户输入；RunView retry 文案区分“继续未完成阶段”。`workbench.js::startRequirementFlow` 使用 `retry_node` 并仍调用 `wb_requirement_run_action action=retry`。
- 测试：WebXUI 新增 `running_managed_session_projects_recovery_status_and_current_dev_ticket` 通过；JS 测试 54 passed；`node --check` 通过。
- WebXUI 版本 **0.3.226**；README、runbook 第 169 节、changelog、ADR-0222 同步。
- 全量验证：WebXUI Rust **238 passed / 0 failed**；`workbench-ui-test.mjs` 54 passed；`node --check` 通过。部署：SPK 11,770,880 B，sha256 `03012b61fd3d7f2f624fde8075a836bba6475295584ee0981d634bda81867c01`；安装后 `webxui.exe` 与分支构建产物 sha256 一致，PID 5716 running。
- 真实宿主验证：旧 dev 会话结束后，WebXUI 对 PdfCraft 需求返回 `retry_node=dev_check`（没有未完成票），`wb_requirement_run_action action=retry` 调宿主同 run 重试并返回 `node=dev_check`；`run-1798903374007-0` 的 `dev_check` succeeded，quality 阶段启动，需求 `waiting/flow_active=true`，未新建 run。恢复态需求/#06 doing 的页面投影由新增 Rust 单测覆盖（现场旧会话在本轮修复前已由 Agent 跑完并关闭 #06/#07）。
