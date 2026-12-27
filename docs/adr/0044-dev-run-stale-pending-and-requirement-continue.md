# ADR-0044：dev_run 不再被已完成票据的残留 pending 阻塞，需求详情补“继续/重新启动流程”入口

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/src/workbench/dev.rs`、`plugins/webxui/src/workbench/tests.rs`、`plugins/webxui/package/payload/web/{workbench-requirements.mjs,workbench-model.mjs,workbench.js,workbench.html}`

## 背景

用户反馈：5 张票全部显示已完成，但需求页显示流程失败“wait 节点 dev_wait 在 signal development.done 超时前没有等到事件”，且没有继续入口。

## 事实（2026-12-27 现场）

- 真实 run `run-1798365452661-1` 于 09:57:32Z 进入 `dev_wait`（timeout 7200s），11:57:33Z 超时失败；此前 11:30:40Z 插件重启后 dev-run 恢复启动 `bg-1798371040470-1`，但直到超时被取消都没有发出 `development.done`。
- 5 张票据 deck 状态均为 done；execution 记录均 `status=completed`，但票据 2/4 的 `session_pending=true`（`agent.pending_interactions` 仍返回旧会话结束时留下的 `next-ticket`/`next-step` 问题：`session-1798369107049262303`、`session-1798370419735830003`，`running=false`）。
- `dev.rs::execution_active` 只要 `session_running=true` 或 `session_pending=true` 就算活跃，不看 `status=completed`；`sync_execution` 在票据已 done 时只有 `!running && !pending` 才把 execution 标 completed。于是 `active_count` 永远 >0，`dev_tick_for` 的 `done = all_done && active_count==0` 永假、`stalled` 也假，dev_run 空转到流程 wait 超时。
- `requirements::implement` 已支持失败后重新启动：已有 effort 且 G2 已确认、spec 存在且有实施票时 `start_stage=development`；当前需求 `stopped_failed`、`blocked=false`、无 pending failure、5 票全 done。但 requirement 详情页没有调用 `wb_requirements_implement` 的按钮；只有列表行最右侧的播放图标，详情页只有 flow run 的暂停/继续/取消动作，失败后为空。

## 决策

1. **修复 active 判定**
   - `execution_active(record)` 先排除终态：`status` 为 `completed`/`failed`/`cancelled`/`interrupted` 时永远返回 false；否则再按 `session_running`/`session_pending`/`dispatched && status=running` 判定。
   - `sync_execution`：票据 `done` 且当前会话 `!running` 时，即使 `pending` 仍非空也标记 `completed`（记录 `completed_at_ms`、清空 `error`），并把 `session_pending=false` 清掉旧会话残留（避免 UI/日志误显示）；只有 `running` 时才继续等待会话收尾。
   - `dev_tick_for` 保持 `done = all_done && active_count==0`；修复后已完成票据不会再让 active_count 卡住；`stalled` 逻辑不变。
2. **需求详情补明显入口**
   - `workbench-model.mjs` 新增纯函数 `requirementRetryControl(requirement)`：返回 `{visible, disabled, label, title}`：
     - 仅当 `status !== "completed"` 且 `flow_active !== true` 时 visible；`stopped_failed` 用“重新启动流程”，其它（pending/blocked 等）用“继续/重新启动流程”；disabled 复用 `requirementRetryDisabled`（blocked/active/completed/pending failure decision）；title 说明阻塞/待处理失败 Decision/失败重启或继续。
   - `workbench.html` 在 requirement 详情错误块旁加 `#wb-requirement-detail-retry` 原生 button；`workbench-requirements.mjs::renderRequirementDetail` 用上述纯函数显示/禁用/文案，点击调用 `handlers.onImplement(requirement)`；`workbench.js::requirementDetailHandlers` 增加 `onImplement` 走现有 `implementRequirement`（`wb_requirements_implement`，自动从 development 续跑）。
   - 保留列表行播放图标与 flow run 动作；不新增后端能力，不改变 `implement` 的 start_stage 选择。
3. **测试与发布**
   - `workbench-ui-test.mjs` 断言 `requirementRetryControl`（failed/pending/blocked/completed/active）。
   - workbench tests 新增：终态 completed + stale pending 的 `execution_active` 为 false；`dev_tick_once` 在票据 done 且 completed execution 残留 pending 时返回 `done=true`。
   - 只升 WebXUI；真实部署后调用 `wb_requirements_implement` 恢复当前失败需求（从 development 续跑），并确认 5 票全 done 时 dev_run 发出 development.done、需求不再等待超时。

## 取舍

- 对已完成票据忽略残留 pending：这些 pending 属于旧会话结束后的“下一步”提问，不影响已关闭票据；清掉 `session_pending` 防止 UI 继续显示待处理。
- 详情页按钮直接复用 `implement` 现有的 start_stage 逻辑（有 spec/tickets 时从 development 续跑），不新增“从某阶段恢复”的复杂选项；失败 run 的 started 记录/错误保留为历史。

## Implementation

- 实施分支 `fix/142`（#142）；WebXUI 0.3.179（仅 WebXUI）。
- `dev.rs`：`execution_active` 先排除终态；`sync_execution` 在票据 done 且 `!running` 时标 completed、清 error/session_pending。
- `workbench-model.mjs` 新增 `requirementRetryControl`；`workbench.html` 需求详情加 `#wb-requirement-detail-retry` 按钮；`workbench-requirements.mjs` 渲染并触发 `onImplement`；`workbench.js::requirementDetailHandlers` 增加 onImplement 调用现有 `implementRequirement`。
- 测试：`workbench-ui-test.mjs` 新增 requirementRetryControl 断言（**21 passed**）；workbench 新增 `dev_tick_done_ignores_stale_pending_on_completed_tickets`（模拟票据已关 + 旧会话残留 pending，`dev_tick_once` 返回 `done=true`、`active=0`、execution completed 且 session_pending=false）。
- 全量：webxui `cargo test` **238 passed**（原 237 + 新回归 1）。

## Verification

- UI 纯函数测试：**21 passed**；新增 workbench 回归测试通过；webxui 全量 `cargo test`：**238 passed**。
- 真实宿主验证（2026-12-27，webxui 0.3.179）：部署后对失败需求 `req-0003` 调用 `wb_requirements_implement`：新 run `run-1798376084848-0` 从 development 续跑（前序 requirement/g1/prototype/g2/spec 标 done）；dev-run 任务 `bg-1798376085054-1` 返回 `done=true, all_done=true, active=0` 并发出 `development.done`；流程通过 dev_check/gate3，最终 paused 在 `gate4`（wait_input），需求 `flow_error=null`、`status=development`、`flow_active=true`。旧失败 run 错误保留在历史；页面刷新后详情应显示“继续/重新启动流程”按钮（非 active/失败时），当前新 run 已在 G4 等待人工确认。
- 限制：残留 pending 只对已 done 票据忽略并清 session_pending；继续按钮复用现有 implement 的 start_stage 选择（不提供任意阶段恢复）；失败 run 历史保留。
