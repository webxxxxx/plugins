# ADR-0124：交互回答启动回合时立即刷新 Agent transcript

## Context

- WebXUI 待办中的 `agent.question` 被用户回答后，`wb_decisions_resolve` → `apply_decision` 通过 `agent.chat({session_id, prompt:"", interaction_responses:[...]})` 回写 Agent；Agent core 把交互回答作为带 `metadata.interaction_responses` 的 user 消息持久化并启动新回合。
- Agent 插件的 `pump_run` 在回合开始时只发 `state running`，transcript 只在 `turn_done` 或切换会话时下发。Agent 前端自己的输入会乐观追加用户气泡，但 WebXUI 外部提交的答案不会经过这个乐观路径；因此用户要在 Agent 页面等到 AI 输出结束（`turn_done`）才看到自己的回答。
- Agent 前端已有 `transcript` 事件处理（设置 messages、interaction_responses、question_ordinals 并重绘，同时处理 running/turnStartedAt）；缺少的是回合开始时从后端推送包含新 user 消息的权威 transcript。

## Decision

- `pump_run` 在 `chat` 的 `interaction_responses` 非空时开启“回合开始刷新 transcript”：当收到 `AgentEvent::TurnStarted` 时先发送带 `running:true`、`turn_started_at_ms` 的 `state` 通知（附会话覆盖中的 `user_prompts`/`user_attachments`/`user_message_times`/`last_user_at`），再读取当前会话帧发送 `transcript` 通知（`messages`/offset/total/user_turns_before 与上下文用量）。
- Agent core 把 `AgentEvent::TurnStarted` 的发送移到 user 消息持久化（以及 history 更新）之后；它仍是回合的第一个事件，但保证 transcript 帧已包含用户的交互回答。`persist_user=false` 的重试/隐藏回合仍保持原有行为。
- Agent 前端 `applySessionState` 同步接收 state 中的用户提示元数据，既有 `transcript` 处理立即重绘消息；本地输入仍可乐观显示，收到权威 transcript 后用持久化状态替换，不重复；WebXUI 外部提交的答案在下一次模型输出前即显示。响应/存储校验不变。

## Verification

- Agent core/插件全量测试（含 TurnStarted 仍是首个事件、交互响应校验/过期/fork/rewind）；`transcript` 事件在 `Model` 事件前发出，前端可在 AI 文本流开始前显示用户答案。
- 前端 DOM 回归覆盖 running 状态收到 transcript 时立即显示带 interaction summary 的用户消息；`cargo test`、`node tools/size-lint.mjs`（既有违规不新增）、`git diff --check`。
- 验证结果（2026-12-30）：Agent core 全量测试通过；Agent 插件全量 209 passed；新增 `tests/session-state.test.mjs` 通过（state 事件即时写入 user_prompts/attachments/时间）；`node --check` 通过 `agent.js`/`agent-session-state.js`；`size-lint` 既有 5 条违规无新增；`git diff --check` 通过。完整 `tests/ui-dom.test.mjs` 在当前环境 Edge headless 返回空 DOM（“browser produced no DOM”，环境问题，未得到浏览器级回归结果）。

## 修订（2027-01-01，ADR-0181 / #266）

- 原决策把“回合开始刷新 transcript”限定为 `interaction_responses` 非空。串行开发后续票通过 `agent.chat {session_id, prompt}` 追加 user 消息时，Agent 页面没有本地乐观气泡，因而直到 `turn_done`/刷新才显示。
- 现在所有 `retry=false` 的 `chat` 在 `TurnStarted`（user 消息已落盘后）都推送带 `running:true` 的 `state` 和权威 `transcript`；`retry_turn` 仍不刷新、不追加 user 消息。交互回答的刷新语义保留。
