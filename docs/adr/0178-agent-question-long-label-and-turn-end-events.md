# ADR-0178：Agent question 长选项标签渲染与回合结束事件发布

- 状态：Accepted（2026-12-31）
- 关联 issue：#263
- 关联 ADR：ADR-0029、ADR-0030（宿主事件契约与事件丢失兜底）、ADR-0062（已记录 question.requested 只在 transcript 发出时发布）、ADR-0176（question 推荐与自动回答）
- 关联代码：`plugins/agent/src/interactions/question.rs`、`plugins/agent/package/payload/web/extensions/question/index.js`、`plugins/agent/src/plugin/{question_events.rs,pump.rs,chat.rs,mod.rs,lifecycle.rs,runtime.rs}`、`plugins/webxui/src/workbench/{host_events.rs,agent.rs}`

## 背景与现场事实

用户反馈两个连贯问题：Agent 界面里个别 `question` 围栏没有渲染成交互卡片，仍显示原始 JSON；同时 WebXUI 待办中的 question 在用户不打开待办页面时不会推送到 Agent，切到该页面后才发现问题并自动回答。

现场会话 `session-1798723715138704602` 的证据：

- 截图原始块对应 `effect-declaration` 问题。该题在 assistant 消息中的首个选项标签长度为 **317–321 字符**（消息 41/47/52/54 分别为 320/321/317/317），其余字段合法。
- Agent 核心 `plugins/agent/src/interactions/question.rs` 的 `MAX_OPTION_LABEL_CHARS = 300` 拒绝这道题；`parse_questions` 对畸形围栏静默忽略，因此该题也从未进入 `pending_interactions`，模型连续多轮都收不到回答。
- 前端 `extensions/question/index.js` 的 `MAX_OPTION_LABEL = 300` 同样返回 null，扩展桥只能回退渲染原始代码块；同一条消息后面的其他合法问题正常渲染（截图中显示为 `Q1 MCP 子进程会话生命周期`）。
- 两个实现还存在另一类“核心接受、前端不渲染”的差异：前端把选项 id 也按题目 id 的 `SLUG` 校验（只允许小写字母/数字/`_`/`-`），而核心 `valid_option_id` 允许大写字母、`.`、`+`（核心已有 `version`/`0.2.0`、`changelog+comment` 用例）；此外前端用 JS UTF-16 `length` 计数，核心用 Unicode `chars().count()`，含较多非 BMP 字符的标签可能一边接受一边拒绝。
- WebXUI 日志在多个回合里只收到 `agent.question` 之外的审批/状态事件，**完全没有** `agent.question.requested`。Agent 的 `publish_question_transition` 只在 `runtime.rs::emit_transcript` 中调用；`pump.rs` 在普通回合结束时只发出 UI 的 `turn_done`、状态通知和 `agent.session.state_changed`，没有发布 question 过渡事件。ADR-0062 已记录“question.requested 只在 transcript 发出时发布，等待回答期间可能不会触发”。
- WebXUI 按 ADR-0029/0030 订阅 `agent.question.*`，收到后经 `question_event` 调 `interaction_check` 创建/按推荐自动定案，watcher 再回写 Agent；事件丢失的兜底是 `wb_decisions_list` 对账、启动/Reset 补查和 `session_audit`。`wb_decisions_list` 只在打开/刷新待办页面时触发 `reconcile_approvals`，因此在没有 question 事件时，自动回答只能等到用户切到待办页面。
- 真实宿主复验还发现一个相邻竞态：`interaction_check` 自动定案时先 `notify_wake()`，再保存自己开头读到的旧 execution record；watcher 被唤醒（或其定时轮询恰好醒来）后，可能已把 interaction_responses 审计写入同一记录，随后被这次旧记录保存覆盖。自动回答成功，但审计偶发丢失，后续可能误判未回写。

## 决策

1. **放宽并统一 question 解析规则**：Agent 核心与前端扩展的选项标签上限都从 300 提到 **2000 字符**。前端拆分题目 id 与选项 id 两份校验，选项 id 改为与核心相同的 `[A-Za-z0-9][A-Za-z0-9_.+-]{0,63}`；前端文本长度改用 Unicode 码点计数，和核心 `chars().count()` 对齐。保留总 JSON 16 KiB、题目/描述/选项数量、题目 id、控制字符等其他校验；不截断标签，也不把问题降级成普通文本。前端已有 `overflow-wrap: anywhere`，超长标签按行折行显示。
2. **在回合结束时发布 question 过渡事件**：把 Agent 内部的 question 过渡状态收敛为命名的共享 `QuestionEventTracker`，由它根据当前 pending 和上次已发布集合计算 requested/resolved 事件并统一异步发布；即使宿主桥不可用，也先推进去重状态。`pump_run` 在 transcript/index 刷新完成、Agent 标记空闲并发布 idle 状态之后调用同一追踪器；`emit_transcript` 维持原入口。事件重复由共享集合消除，发布失败只记 warning，不影响回合、flow 通知或回调。
3. **保持 WebXUI 事件驱动并修正回写顺序**：WebXUI 不重新加 `interaction_check` 定时轮询，仍订阅 `agent.question.requested/resolved`，并保留 `wb_decisions_list`/启动/Reset 对账作为丢事件兜底。修复 Agent 的事件契约，而不是在消费方扩大轮询。另把 `interaction_check` 的 `notify_wake()` 移到 execution record 保存和 `agent.interaction.checked` 广播之后，并在保存前重读最新 execution record、只更新 `updated_at_ms`，避免 watcher 在自动定案后写入的审计被旧快照覆盖；不改自动审批策略。
4. **测试与文档**：Agent 核心增加 321 字符标签解析用例；前端 question 扩展增加同长度标签、带点号/加号/大写选项 id 和码点长度的解析/渲染用例；Agent 集成测试用 mock 模型验证回合结束发布 requested、提交 interaction_responses 后回合结束发布 resolved，并断言发布次数及 `state` 查询后不重复；另验证无宿主桥时不发布。同步 Agent README、ADR-0062 修订说明和 runbook §143。

## 取舍与边界

- 选择 2000 字符而不是无限长度：它覆盖当前模型实际产出的长选项清单并留有余量，同时仍受单题 16 KiB JSON 总量约束；更长内容仍会被判定为畸形围栏。选项 label 应简洁，详细说明应放 description，但本次不依赖模型完全遵守这一点来避免丢题。
- 历史消息中此前因长度被丢弃的 `effect-declaration` 围栏在部署后刷新会话索引时会重新变为合法题目，可能重新出现在待办/推荐自动回答中；这是恢复被误丢题目的预期结果，不迁移或删除历史消息。
- 回合结束事件是在 transcript/index 写入之后的迟到通知，不是持久化重放；插件无法连接宿主时仍按 ADR-0029 的刷新/启动兜底处理。
- WebXUI execution record 的保存仍是无显式锁的读改写；本次把通知移到保存之后并在保存前重读最新记录，消除了已复现的“watcher 被立即唤醒后审计被覆盖”路径，但不宣称与其它并发写完全原子。
- 不修改 WebXUI 自动审批策略、推荐校验、超长其他字段限制或 Agent 工具自动审批行为。

## 验证方式

- Agent 核心单测：321 字符选项标签解析成功并进入 `pending_questions_json`；原有畸形/推荐/权限用例不回归。
- Agent 前端 Node 测试：321 字符标签、`0.2.0` / `changelog+comment` / 大写选项 id 的 question 扩展解析，渲染为 `.agent-question` 并保留完整选项文本；确认原本可被核心接受的形式不再回退原始 JSON。
- Agent 集成测试：mock 模型回合结束无会话切换时发布 `agent.question.requested`；`interaction_responses` 回合结束发布 `agent.question.resolved`；断言 requested/resolved 各一次，`state` 查询后再断言计数不变；共享追踪器单测覆盖重复调用无新事件；另验证无宿主桥时不发布事件。
- WebXUI：现有自动回答/watcher 测试不回归；真实宿主额外核对自动回答后 execution 的 interaction_audit 保存为 applied=true，且在未打开工作台页面的情况下发生。
- 真实宿主：构建安装 Agent 后，用临时项目/会话让真实模型输出含超长选项标签、带点号选项 id 且带 recommendation 的 question；确认 Agent `pending_interactions` 注册该题、WebXUI 日志收到 `agent.question.requested`、在未打开工作台页面的情况下自动回答并回写、随后收到 `agent.question.resolved`；清理临时项目/会话并恢复原活动会话，记录版本、哈希、PID 与结果。
