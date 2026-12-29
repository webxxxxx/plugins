# ADR-0130：开发失败恢复 Decision 的标题与原因分离并采用 Agent 提问标题

## 背景与事实

- 开发阶段用户看到 Agent 会话里有一条明确提问：“主工作区 releases/pending.json 未提交导致 finish 被拦，如何处理？”，四个选项是提交/丢弃 pending.json 后重试、让 Agent 处理、先取消本票。
- WebXUI 待办抽屉里同一时间只显示一条 `agent.failure` Decision `dec-d727779304f9`，选项是工作台固定恢复动作“重试当前票据 / 交给 AI 分析/修复后重试 / 退回上一阶段 / 取消”；标题前半段是“票据 1 失败：如何处理？原因：”，后面直接拼接了整段失败回复。
- 实际项目数据（2026-12-30）：
  - `D:\test\.scratch\todo\decisions\dec-d727779304f9.json`：`source=agent.failure`、`status=pending`，`question` 长 2010 字符、`question_reason` 长 1994 字符；两者都包含“实现已完成…待用户决定…附带说明…”的完整长文，只有前缀不同。该 Decision 由 `dev::ticket_fail` 在创建时按 `format!("票据 {ticket_id} 失败：如何处理？原因：{reason}")` 生成。
  - `exec-db8d61f5feea.json`：`status=failed`、`session_id=session-1798580696438442401`、`ticket_id=1`；其 `error` 是同一段 `reason`。
  - Agent `session-index/session-1798580696438442401.json` 的 `pending_questions` 里仍有同一题，`title` 是“主工作区 releases/pending.json 未提交导致 finish 被拦，如何处理？”，`options` 是 Agent 给出的四个选项；transcript 最后的 assistant 消息包含该 ```question``` 围栏。
- `plugins/agent/src/interactions/question.rs::pending_questions_json` 与 WebXUI `agent.rs::interaction_check` 能从 Agent 取得待回答问题；但 `interaction_check` 当前定义 `skip_questions = execution_terminal || development_ticket_done(...)`，而 `wb_dev_ticket_fail` 已把 execution 标为 `failed`，所以这条真实提问被跳过，未生成 `agent.question` Decision；待办里只剩失败恢复 Decision。
- `workbench-view.mjs::renderDecisionItem` 直接以 `decision.question` 作为待办标题；待处理卡片不显示 `question_reason`，只有历史详情展开后才显示。历史折叠标题同样使用原始 `decision.question`。
- ADR-0018 原决策要求“失败原因写入 Decision question 与执行记录 error”，这是长文进入标题的根源；ADR-0062 又要求收尾（execution 终态/票据已 done）的 Agent 提问不复制进待办。两者叠加导致本次标题错误，同时 Agent 提问标题没有可展示的承载位置。

## 决策

1. **失败恢复 Decision 的标题与失败原因分离**
   - `dev::ticket_fail` 创建 Decision 时 `question` 固定为简洁问题“票据 {ticket_id} 失败：如何处理？”，完整 `reason` 继续写入 `question_reason`、execution `error` 和 deck `workbench failure:` 评论。
   - 失败恢复的选项 `retry/ai/back/cancel`、`handle_failure_decision` 的票据重排队与 flow 恢复语义、`allow_free_text`、`links` 均不变。
2. **待回答的 Agent 问题只丰富失败恢复 Decision 的标题，不复制第二条待办**
   - 对 `status=failed|interrupted`、票据未 done、同一 session 存在 pending `agent.failure` Decision 的失败 execution，如果 Agent 侧恰好只有一条非空待回答 question，则该失败恢复 Decision 的 `question` 采用该 question 的 `title`；失败原因仍保留在 `question_reason`。
   - 这只改变展示标题，不把 Agent question 的选项并入失败恢复选项；待办仍是 `source=agent.failure` 的恢复入口，回答仍走 retry/ai/back/cancel 处理，避免回答 Agent 问题与恢复 flow 产生两条互相等待的 Decision。
   - 多条待回答问题、标题为空、已有 resolved/cancelled/skipped Decision、或当前标题不是自动生成的失败标题时不覆盖；保留简洁兜底标题。
   - 触发点：
     - `agent::interaction_check` 收集到待回答问题后，即使因 execution 终态跳过创建 `agent.question` Decision，也在清空前尝试更新失败恢复标题；
     - `agent::reconcile_approvals` 对带 pending `agent.failure` Decision 的失败/中断 execution 也调用 `interaction_check`，这样旧记录在插件重启、事件重置或下次待办列表刷新时能被补齐；
     - `agent::question_event` 继续走同一 `interaction_check`，新问题事件到达时立即更新。
3. **前端展示保留失败原因并兼容旧数据**
   - `workbench-model.mjs` 新增纯逻辑 `decisionQuestionTitle(decision)`：对 `agent.failure` 的旧格式 `票据 … 失败：如何处理？原因：…` 只返回标题部分，不把原因当标题；`decisionFailureReason(decision)` 优先返回 `question_reason`，缺失时从旧格式的 `question` 提取原因。
   - 待办列表的待处理标题、历史折叠标题和历史详情里的“问题”使用该标题 helper；待处理失败恢复卡片增加默认折叠的“查看失败原因”，用现有 Markdown 渲染展示 `question_reason`。
   - 已 resolved 的旧 Decision 文件不改写；新生成的失败 Decision 使用短标题，尚未迁移的 pending 记录由后端同步或前端 helper 兜底。
4. **不改变的范围**
   - 不修改 Agent question 协议、待回答状态、`question` 围栏、Agent side 的选项或回答流程；不新增/修改 manifest 能力；不调整失败恢复选项和 flow 等待/重试语义。
   - 不把失败恢复 Decision 的所有自定义问题选项升级为恢复动作；Agent 原始提问和选项仍留在 Agent 会话中。

## 取舍与边界

- 失败恢复 Decision 仍是开发失败的唯一待办入口（ADR-0032），Agent question 因 execution 终态仍不单独生成待办（ADR-0062）；两者合一仅体现在标题和原因展示上，避免出现两条互相等待的待办。
- 采用 Agent 标题只适用于单条待回答 question；多条问题或已经有人手工给出的标题不会被覆盖。标题更新只影响 `question` 与 `updated_at_ms`，不增加新状态，不重置 answer/history。
- `reconcile_approvals` 为旧的失败记录多做一次 Agent `pending_interactions` 查询，范围限制在项目内有 pending `agent.failure` Decision 的失败/中断 execution；查询失败时保持原 Decision 不变，不阻塞待办列表返回。
- 失败恢复选项仍是工作台固定的 retry/ai/back/cancel；Agent 在聊天里提供的更细选项不会变成失败恢复选项，这是恢复语义与展示标题分离的已知边界。
- UI 的旧格式前缀归一化只针对 `source=agent.failure` 且匹配“票据 … 失败：如何处理？原因：…”的历史文本；新的 Agent 标题即使包含“原因：”也不会被截断。

## 验证方式

- WebXUI Rust 回归：`ticket_fail` 的 `question` 为短标题、`question_reason` 保留完整 reason；失败 execution 推入单条 pending Agent question 后，`wb_decisions_list`/对账把同一失败 Decision 的标题更新为 question title，选项与原因不变，且不产生 pending `agent.question` Decision；多条问题不覆盖旧标题。
- WebXUI 前端回归：`decisionQuestionTitle` 对旧长标题返回短标题、对 Agent 标题原样返回、对其它来源不截断；静态断言待办待处理/历史标题和失败原因折叠块使用 helper。
- 运行 WebXUI 串行全量、`workbench-ui-test.mjs`、`node --check`、`git diff --check`；构建并替换安装 WebXUI，核对当前 `D:\test` 的 `dec-d727779304f9` 在恢复路径后标题变为 Agent 问题标题、原因仍保留。

## 验证结果

- Rust 回归：新增 `failed_ticket_question_title_replaces_reason_without_duplicate_todo` 与 `multiple_pending_questions_keep_short_failure_title` 通过；中断创建失败 Decision 的原有用例补充断言，`question` 为“票据 1 失败：如何处理？”且 `question_reason` 仍为原失败原因。失败 execution 的单条 pending Agent question 在 `wb_decisions_list` 对账后把同一失败恢复 Decision 的 `question` 更新为“主工作区 releases/pending.json 未提交导致 finish 被拦，如何处理？”，`question_reason`、retry/ai/back/cancel 选项不变，且没有产生 pending `agent.question` Decision；两条 pending question 时标题保持短兜底。
- 前端回归：`node plugins/webxui/scripts/workbench-ui-test.mjs` **41 passed**；新增标题 helper 与失败原因 helper 测试覆盖旧长标题、短标题、Agent 标题含“原因：”不截断、其它来源不处理、旧数据缺 `question_reason` 时回退提取；静态断言待处理/历史标题与折叠原因块接线。`node --check` 与 `git diff --check` 通过。
- WebXUI Rust 全量：`cargo test --offline -- --test-threads=1` **197 passed**；`node tools/size-lint.mjs` 仍只有既有 5 条 Agent 预算违规，没有新增。
- Edge/CDP 实页冒烟（真实 `workbench` 资产 + 内存桩宿主）：失败恢复卡片标题显示 Agent 真实提问，选项仍为 retry/ai/back/cancel，默认折叠的“查看失败原因”包含完整失败原因文本；此前等待条/禁用/连点/删除/附件确认检查继续全部通过，浏览器无运行时错误。
- 真实项目核对（2026-12-30）：替换安装并重启 WebXUI 后，`D:\test\.scratch\todo\decisions\dec-d727779304f9.json` 的 `question` 从 2010 字长文变为 48 字的真实提问标题，`question_reason` 仍为 1994 字，`source=agent.failure`、`status=pending`、retry/ai/back/cancel 选项不变；项目产生对账提交 `4d3b182 chore: title failure decision dec-d727779304f9`。插件版本 0.3.211（PID 25848）运行中，安装目录中 `workbench.js`/`workbench-operation.mjs`/`workbench.html`/`workbench.css`/`workbench-model.mjs`/`workbench-view.mjs` 与源码 SHA-256 一致。
- 未覆盖边界：真实带密码 svcd 宿主登录页面的手工点击未自动化；Agent 原始提问的自定义选项不并入失败恢复选项，仍只保留在 Agent 会话中。

## 后续修正（ADR-0131，2026-12-30）

- 本 ADR 第 2 条“失败恢复 Decision 采用 Agent 提问标题”已撤销：实际使用中标题来自 Agent、选项仍来自工作台，导致用户按 Agent 选项理解却点到另一条恢复动作，Agent 提问仍未回答。后续改为失败恢复 Decision 始终使用短标题“票据 {ticket_id} 失败：如何处理？”，Agent 提问在执行恢复为 running 后作为独立 `agent.question` Decision 展示原始标题/选项；同时 dev-ticket 提示词要求需要用户选择时先 question、不要先 fail 再 question。
- 第 1、3、4 条中与标题/原因分离、失败原因折叠展示、旧格式标题归一化相关的部分继续有效。详细事实与取舍见 ADR-0131。
