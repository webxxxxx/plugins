# ADR-0034：agent 后台回合开始推送 state running 通知

- 状态：Accepted（2026-12-27；实施票 [#132](https://github.com/webxxxxx/plugins/issues/132)，已合并并部署验证）
- 关联：ADR-0007/0012（agent UI 与会话状态）、ADR-0031（回合中断）、`plugins/agent/README.md`

## 背景

工作台待办里重试当前失败票据后，WebXUI 通过 `agent.chat` 在已有会话上继续执行，对话确实继续了，但 agent UI 左侧会话列表的“运行中”指示（会话标题前的 spinner 和 `运行中…` 元信息）没有显示。该路径不是用户在 agent UI 当前会话里发送消息，而是外部插件在后台会话上启动回合；UI 无法从自己的发送动作或当前会话状态推断运行中。

## 事实（当前代码与运行行为）

- `plugins/agent/src/plugin/chat.rs::chat_inner`：启动回合时把目标会话 `target.running = true`、写入 `turn_started_at_ms`，随后 spawn pump；`retry_turn` 也走同一路径。
- `plugins/agent/src/plugin/pump.rs::pump_run`：
  - 回合开始只发布宿主事件 `agent.session.state_changed`（`state=running`）；
  - 回合结束先 emit UI 通知 `notifications/message` `type=turn_done`，再 emit `{type:"state", session_id, running:false}`；
  - 回合开始**没有** emit UI 通知 `{type:"state", ..., running:true}`。
- `plugins/agent/package/payload/web/agent.js`：
  - `handleMessage` 的 `case 'state'` 对 `params.session_id !== view.sessionId` 直接 `return`，且当前会话分支只设 `view.running`/`updateChrome()`，不更新 `view.sessions` 中的 `session.running`，也不使用 `turn_started_at_ms`；
  - 会话列表行的运行指示来源是 `session.running`、`session.running_subagents` 或 `(current && view.running)`；`observeSessionStates(sessions)` 只在 `sessions_list`/`state` 刷新时更新；
  - `session_catalog_changed` 只由会话创建/删除/重命名/归档/置顶/项目变更/活动会话切换广播；外部对已有会话直接 `chat` 不会触发它。
- `plugins/agent/src/plugin/sessions.rs` 的 `sessions_list` 已能返回正确的 `running`（来自 `running_ids`），所以后端状态是权威的；缺失的是回合开始时的 UI 推送和前端对后台会话状态事件的接收。
- `plugins/agent/tests/ui-dom.test.mjs` 使用真实 `agent.js` + 桩 plugin-ui，已有 headless Edge/Chrome DOM 测试基础设施，可直接覆盖会话列表 spinner。

## 决策

1. **后端在回合开始时推送 UI state**：`pump_run` 在开始阶段 emit `notifications/message`：
   ```json
   {"type":"state","session_id":"<id>","running":true,"turn_started_at_ms":<ms>}
   ```
   `turn_started_at_ms` 从会话状态读取（与 `state`/`status` 返回一致，缺省用当前时间）。宿主事件 `agent.session.state_changed` 保持现有语义不变；回合结束的 `turn_done` + `state running:false` 顺序不变。
2. **前端接收任意会话的 running:true**：
   - 对 `params.session_id` 与当前会话不同的后台会话：`running:true` 时更新 `sessionRunningStates`、在 `view.sessions` 中找到该会话置 `running=true`、清理三类未读标记（done/interrupted/failed），并 `renderSessions()`；不改当前会话的 `view.running`。后台 `running:false` 仍忽略，结束状态继续由既有 `turn_done` → `refreshSessions()` → `observeSessionStates` 收敛，避免破坏“运行结束未查看”绿点/失败/中断标记。
   - 当前会话（或无 `session_id`）：`running:true` 时更新 `view.running`、优先使用 payload 的 `turn_started_at_ms` 设 `turnStartedAt`、同步该会话行 `running=true`；`running:false` 维持现有行为；随后 `updateChrome()`（内部会 `renderSessions()`）。
3. 不通过新增轮询或 `session_catalog_changed` 来刷新运行指示；这是回合开始这一离散事件的状态推送。
4. 测试与文档：UI DOM 回归测试模拟后台会话 `state running:true`，断言会话行出现 spinner 与 `运行中…`；Rust 侧为开始通知 payload 提供可测构造/断言；`plugins/agent/README.md` 会话运行状态说明补充后台回合开始推送。真实部署后验证 WebXUI 重试/后台 chat 启动时列表指示更新。

## 取舍

- 选择新增 `state running:true` 而不是让前端在收到 `agent_event turn_started` 时自行推断：`agent_event` 只发给当前 UI/事件消费者，且后台会话结束事件已经依赖 `turn_done`/sessions 刷新；统一用已有 `state` 通道更小、语义清晰。代价是回合开始多一条本地 UI 通知（不轮询、不落盘）。
- 后台 `running:false` 不在 `state` 处理里直接改未读状态，避免与既有 `turn_done` 刷新顺序竞争导致丢绿点；这是有意保留的不对称。
- 不改变 `sessions_list` 的后端计算，也不改 WebXUI 重试逻辑；根因在 agent UI 状态推送与接收。

## Implementation

- 实施分支 `fix/132`（#132），agent 版本 0.41.140。
- `plugins/agent/src/plugin/pump.rs`：新增 `turn_started_state_message(session_id, turn_started_at_ms)`；`pump_run` 在读取 `turn_started_at_ms` 后、进入事件循环前 emit `notifications/message` `{type:"state", session_id, running:true, turn_started_at_ms}`；宿主事件 `agent.session.state_changed` 与结束顺序不变。
- `plugins/agent/package/payload/web/agent.js` `handleMessage case 'state'`：后台会话 `running:true` 更新 `sessionRunningStates`、清理 unread 并持久化、更新 `view.sessions` 行 `running=true`、`renderSessions()`；后台 `running:false` 仍忽略。当前会话更新 `view.running`、会话行 running、优先使用 `turn_started_at_ms` 设 `turnStartedAt`，`updateChrome()`。
- 测试：`plugins/agent/src/plugin/tests.rs::turn_started_state_message_reports_session_running_and_start_time`；`plugins/agent/tests/ui-dom.test.mjs` 新增 `ui-dom background session running indicator test`（放在 suite 前部，避免被既有 md 基线失败遮住），初始 idle 的后台 `session-2` 收到 state running:true 后断言行 spinner + `运行中…`，当前 `session-1` 仍 idle。

## Verification

- 修复前回归红：隔离运行新增 UI DOM 测试（取 `ui-dom.test.mjs` 头部 harness + 新测试块）输出 `backgroundrunning expected true, got: <body data-backgroundrunning="false" data-backgroundmeta="false" data-currentidle="true">`；修复后同一测试输出 `ui-dom background session running indicator test passed`。
- `agent`：`cargo test` **183 passed**；`turn_started_state_message...` 单测通过。
- 完整 UI DOM suite：新测试输出 `ui-dom background session running indicator test passed`；随后在既有 `md expected true`（文件预览 markdown 测试，`data-md="false"`）失败，已在未修改 `main` 复现同样失败（基线既有问题，与本票无关）。`node tools/size-lint.mjs` 在 main 即有 9 项既有违规，本次未新增违规项（`agent.js` 存量超限行数 9883→9906，需在后续存量治理中处理）。
- 真实宿主：部署 agent 0.41.140 后 `agent.sessions_list`/`state` 返回的后台会话 running 状态正确；当前环境无法稳定用 headless 连接真实 agent UI（插件 UI 需认证），后台会话 state running:true 的实时 UI 渲染由 UI DOM 桩测试覆盖，真实 UI 观察列为限制。
- 合并前已回写最终验证结果与本 ADR 状态。
