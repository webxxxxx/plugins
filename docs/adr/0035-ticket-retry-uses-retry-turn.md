# ADR-0035：开发票据重试复用 retry_turn，不再重复追加 implement 消息

- 状态：Accepted（2026-12-27；实施票 [#133](https://github.com/webxxxxx/plugins/issues/133)，已本地与真实宿主验证）
- 关联：ADR-0032（开发失败恢复入口）、ADR-0034（后台会话运行状态）、`plugins/agent/README.md`、`docs/workbench-runbook.md`

## 背景

用户在工作台待办里对失败票据选择“重试当前票据”后，发现会话里同一条 `/implement ...` 用户消息出现两次；随后该回合报错 `模型提供方协议错误：turn exceeded max model steps (64); aborted to stop a retry loop`。需要确认从待办继续是否走了 `/retry`，以及为什么会重复发消息并撞上 64 步保护。

## 事实（当前代码与本次真实运行）

- 会话 `session-1798320430142436702` 的 `user_prompts` 有两条内容相同的 `/implement ...`，时间分别为 `1798320430461`（首次派发）与 `1798365453357`（本次重试）；WebXUI execution `exec-c2837fadc455` 的 `started_at_ms=1798365433354`，与第二条消息同一窗口。
- **failure Decision 的重试路径**：`plugins/webxui/src/workbench/mod.rs::handle_failure_decision` 对 retry/ai/back 先把票据 `blocked -> todo`；有活跃 run 则只重排队并唤醒，否则 `start_run`。随后 `dev.rs::dev_tick_for` 调 `dispatch_ticket`；`ticket_start` 通过幂等键 `execution_open` 复用已有 execution/session，返回重新渲染的 `/implement ...` prompt。`dispatch_ticket` 与 `work_item_implement` 都调用 `agent.chat`（`{"session_id", "prompt", "max_model_steps": 64}`）。
- **agent `chat` 与 `retry_turn` 语义**：`chat.rs::chat_inner` 在 `retry=false` 时把 prompt 作为新 user 消息持久化到同一会话；现有 `retry_turn` 调 `chat_inner(..., retry=true)` → `session.retry_last_step()`，不追加 user 消息，但当前：
  - `retry_turn` 只接受空对象/`session_id`，且要求 `session_id == active_session_id()`，否则报“请先切换到该会话再重试”；
  - `retry_turn` 调 `chat_inner` 时没有传 `session_id`，实际总是重试 active 会话；
  - `retry_last_step` 固定传 `max_model_steps=None`，不受 workbench 的 64 步预算约束。
- **64 步保护**：workbench pipeline 各 agent.chat 节点和 `plugins/webxui/src/workbench/dev.rs` 两个派发点都传 `max_model_steps: 64`；`plugins/agent/core/src/session/run.rs` 在 `model_steps > limit` 时以 `CoreError::Model(ModelError::Protocol("turn exceeded max model steps (64)..."))` 结束回合并发 `error` 事件。本次 turn-2 在 64 步后触发该保护（`10:01:09`），随后 `sync_execution` 因票据未完成创建 pending `agent.failure` Decision `dec-cd929bd4b1ab`。这不是模型服务协议错误，而是模型步数护栏。
- **Agent 能力契约**：`plugins/agent/package/manifest.json` 的 `retry_turn` inputSchema 目前为空（`session_id` 未声明）；`chat` 的 schema 已声明 `session_id`/`max_model_steps`。`plugins/agent/src/plugin/chat.rs::retry_turn` 用 `self.chat_inner` 的 retry 分支。
- **真实宿主当前状态**：`agent 0.41.140`（#132）、`webxui 0.3.170`（#131）；`session-1798320430142436702` 仍为 active，`running=false`，有 pending failure Decision；`exec-c2837fadc455` status=`failed`、`dispatched=true`。

## 决策

1. **开发票据再次派发时走 retry_turn，而不是再次 chat 完整 implement 提示。**
   - WebXUI 在 `dev.rs` 判断 execution 是否已有派发历史（`dispatched==true` 或 `started_at_ms` 存在）：
     - 首次派发：`agent.chat {session_id, prompt, max_model_steps: 64}`（保持现状）；
     - 已有派发历史（失败/中断/重跑/手动实施已存在会话）：`agent.retry_turn {session_id, max_model_steps: 64}`，不追加 user 消息。
   - 覆盖 `dev_run` 的 `dispatch_ticket` 与 `work_item_implement` 两个入口；`ticket_start` 返回的 `agent_call_hint` 同步反映实际能力（首次 chat、重试 retry_turn），保持 hint 与真实派发一致。
   - 不改 `handle_failure_decision` 的重排队/启动 run 逻辑，也不改 `agent.failure` Decision 选项。
2. **agent retry_turn 支持后台会话与 max_model_steps：**
   - `retry_turn` 接受可选 `session_id`（active 或后台已有会话）与 `max_model_steps`；移除“必须当前 active 会话”的限制；UI `/retry` 仍不带参数 → 默认 active 会话、max 缺省（行为不变）。
   - `chat_inner(..., retry=true)` 把解析到的 `session_id` 和 `max_model_steps` 传入；`retry_last_step` 接受 `max_model_steps: Option<usize>` 并传给 `run_with_context(..., persist_user=false, ...)`，重试回合重新获得 64 步预算，仍受保护。
   - 要求该会话已有用户输入（现有 overrides 检查保留），无输入时报“没有可重试的用户输入”。
   - 更新 `manifest.json` 的 `retry_turn` schema/desc，补 `session_id`、`max_model_steps`。
3. **保留 64 步护栏与错误语义，不在本票提高上限或重写 core 错误分类。** 本次报错的直接触发是 retry 新建一个 chat 回合重复发送 prompt；改走 retry_turn 后不重复用户消息、续接原历史并获得新的 64 步预算。`模型提供方协议错误`前缀是该护栏当前对外文案，若后续需要更友好的用户提示另行处理。
4. **测试：**
   - agent：`retry_turn` 对后台/非 active 会话成功、不新增 user 消息、`user_prompts` 长度不变；`max_model_steps` 在 retry 回合生效（可复用 `session_addressing_tests` 的本地 SSE mock）。
   - webxui：`dev_run`/`work_item_implement` 首次派发仍调 `chat`；已有失败 execution 重试调 `retry_turn {session_id,max_model_steps:64}` 且不调 `chat`，记录 status 回到 running；`ticket_start.agent_call_hint` 两种分支断言。
   - 真实部署后核对：解决/重试时 `user_prompts` 不增加、会话续跑、execution 状态正确；若无法稳定用真实模型复现失败，记录限制。

## 取舍

- 采用“已有派发历史 → retry_turn”，避免重复 user 气泡和重置整段对话；代价是重试续接的是上一回合历史，不再把重新渲染的 `/implement` 全文作为新指令。票据/规格/Spec 已更新时，新指令不会自动注入重试回合；重新开始完整 `/implement` 的入口仍可通过新会话/手动新票处理（本票不改会话归档/幂等键）。
- 重试仍带 64 步上限（每个回合单独计数），不会无限续跑；长任务仍可能再次得到 `agent.failure` Decision，由用户再次恢复。
- 不修改 core 的 `ModelError::Protocol` 文案；错误分类美化为后续独立事项。

## Implementation

- 实施分支 `fix/133`（#133）；agent 0.41.141 + webxui 0.3.171（部署顺序先 agent 后 webxui）。
- agent：
  - `plugins/agent/src/plugin/chat.rs::retry_turn` 接受可选 `session_id`、`max_model_steps`；移除仅 active 限制；校验通过后把 `session_id` 传给 `chat_inner`，`chat_inner` retry 分支调 `session.retry_last_step(max_model_steps)`；UI `/retry` 无参数仍走 active、max 缺省。
  - `plugins/agent/core/src/session/handle.rs::retry_last_step(max_model_steps)` 把上限透传给 `run_with_context(..., persist_user=false, ...)`。
  - `plugins/agent/package/manifest.json` 的 `retry_turn` schema 增加 `session_id`/`max_model_steps` 并更新描述。
- webxui：
  - `dev.rs` 新增 `execution_has_prior_dispatch`（`dispatched==true` 或 `started_at_ms` 存在）与 `call_agent_turn`：首次派发 `chat`，已有派发历史 `retry_turn {session_id,max_model_steps:64}`；`dispatch_ticket` 在重置 record 前计算 retry；`work_item_implement` 同样分支；`ticket_start.agent_call_hint` 同步返回 `retry_turn` 或 `chat` 的实际参数。
  - `dev.rs` 重试成功路径记录 `session_pending=false`、status=running、dispatched=true、started_at_ms=now；失败路径仍走 `ticket_fail`。
- 测试：
  - agent `session_addressing_tests::background_session_retry_turn_reuses_history_without_new_user_message`：后台会话首次 chat 后 `user_prompts=1`；`retry_turn {session_id,max_model_steps:8}` 接受并完成，`user_prompts` 仍为 1、`messages_total=3`，active 会话不变。
  - webxui `dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat`：首次 `work_item_implement` 仅 `chat`；失败重排队后 `ticket_start.agent_call_hint.capability=retry_turn`，`work_item_implement` 与 `wb_dev_run` 都调 `retry_turn {session_id,max_model_steps:64}` 且不再增加 `chat`。
  - 既有 `retry_turn`/chat max steps 测试与全量套件保留。

## Verification

- agent `cargo test`：**184 passed**。
- webxui `cargo test`：**224 passed**（含新增重试测试）。
- 真实宿主（2026-12-27；agent 0.41.141 / webxui 0.3.171，部署顺序先 agent 后 webxui）：新建后台会话 `session-1798366929458859800`，`agent.chat {session_id,prompt:"只回复：ok",max_model_steps:8}` 完成（messages_total=2、user_prompts=1）；随后 `agent.retry_turn {session_id,max_model_steps:8}` 完成（messages_total=3、**user_prompts 仍为 1**），active session 前后均为 `session-1798320430142436702` 未被抢走；临时会话已删除。用户当前 pending failure Decision `dec-cd929bd4b1ab` 保留原状，未替用户自动解决；真实模型下的 WebXUI 待办 retry 完整链路由单元测试覆盖，限制在此记录。
- 计数事实：对应用户会话 `session-1798320430142436702` 的 transcript 统计为 turn-1 `usage=1`（1 次模型调用）与 turn-2 `usage=64`（64 次模型调用；assistant=64、tool=77），用户消息仍只有两条（首次派发 + 本次重试）。64 是单回合模型请求步数，不是用户消息数/项目累计；每个回合从 0 计数。
- 已知既有基线：agent UI DOM 全套在 `md expected true` 失败（未修改 main 同样失败，见 ADR-0034）；`tools/size-lint.mjs` 在 main 已有 9 项违规，本票未新增违规文件。

## 修订（2027-01-01，ADR-0181 / #266）

- 现场 `session-meta.json` 的 `user_prompts` 最后一项为交互回答回合写入的空字符串，但会话实际存在 user 消息；`retry_turn` 只检查最后一条 prompt 文本而误报“没有可重试的用户输入”。Agent 改为以持久化 user 消息历史判断是否可重试，交互回答的空显示 prompt 不再阻断重试。
- WebXUI 保留 `retry` 的 `retry_turn` 语义；当 Agent 明确返回“没有可重试的用户输入”时回退为带当前票据渲染 prompt 的新 `chat`，并记录实际派发模式。`ai` 选项不再等同于 retry：解决时在 execution 上写入带失败原因的 `recovery_prompt`，派发强制使用新 `chat`，成功后清除。
