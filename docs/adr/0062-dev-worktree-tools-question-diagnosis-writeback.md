# ADR-0062：开发 worktree 的项目级宿主工具、提问待办与诊断回写

- 状态：Accepted（2026-12-27；实施票 [#159](https://github.com/webxxxxx/plugins/issues/159)，待办边界补充见 #161）
- 关联：ADR-0039、ADR-0051、`plugins/agent/core/src/tools/host_projects.rs`、`plugins/webxui/src/workbench/{agent,dev}.rs`、`plugins/webxui/package/prompts/dev-ticket.md`
- 修订：ADR-0178（2026-12-31）修复了本 ADR 记录的“agent.question.requested 只在 transcript 发出时发布”的限制：现在普通回合结束也会按 pending question 变化发布 requested/resolved；question 选项标签上限同步放宽到 2000 字符。

## 背景

WebXUI 开发票据的 agent 会话在 `ticket/<key>` 的独立 worktree 里运行。用户新增 bug #6 后，agent 报告所有 `webxui.wb_*` 能力都被宿主拒绝；它在聊天里给出根因诊断和 4 个下一步选项，但 deck bug 票据仍停在 `doing`，webxui 待办只保留旧的一道 3 选项问题，最新问题的最后一个选项没有进入待办。

## 事实

- `agent/core/src/tools/host_projects.rs` 的 `project_name/applies_to` 只精确匹配已登记项目根或默认工作区根本身/直接子目录；`D:\test\.worktrees\test-req-0003-6` 是项目的孙级目录，因此 `HostToolCatalog::applies_to` 返回 false，所有项目级宿主工具被 `ensure_workspace` 拒绝，错误为“宿主工具未在当前项目启用；请切换到工作区根目录或已分配的项目后重试”。ADR-0039 原本约定项目归属按路径前缀匹配，宿主工具侧没有跟上。
- 开发执行记录状态是 `running`（`ticket_start`/`dispatch_ticket`），`open` 只用于非开发阶段 execution。`reconcile_approvals` 只遍历 `status == "open"` 的 execution，因此运行中的开发会话不会补查 agent 的 pending question；`agent.question.requested` 只在 transcript 发出时发布，等待回答期间可能不会触发。结果：最新 `ticket6-next-path`（4 个选项）没有决策，待办保留旧 `dec-9f4fc061b3dd`（3 个选项）。
- 诊断文本在提问前的 assistant 消息正文里；`interaction_check` 只把 `title`/`options` 写进 Decision，`question_reason` 为空，也不写 deck 评论。现有回写只有：`wb_dev_ticket_finish` 写验证 comment、`wb_dev_ticket_fail` 写 `workbench failure: {reason}` 并标 blocked；`dev-ticket.md` 只要求 finish，没有要求阻塞时调用 fail。
- 该 bug 的 execution `exec-c28378adc455` 属于 `proj-7be8eac837a9`、`req-0003`、`test-req-0003`、ticket `6`，session `session-1798383165229844600`，transcript 仍保留诊断 + `question` fence。

## 决策

1. **worktree 继承项目级宿主工具**：`host_projects` 对已登记项目按规范化后的路径前缀匹配，嵌套时取最长项目根；`applies_to` 同步允许项目根及其后代（含 `.worktrees/...`），默认工作区根/直接子目录行为保持不变。worktree 会话的 `wb_*` 不再被误判为“未在当前项目启用”。
2. **运行中的开发问题进入待办**：`reconcile_approvals` 处理 `open` 与 `running` 两类活跃 execution；待办刷新/状态事件会补查 pending question，创建新 Decision（含全部选项），旧的同会话待办按现有 stale 规则取消。
3. **诊断回写 deck**：`interaction_check` 在新建 question Decision 时从 `agent.session_view`（从持久化 transcript 读取，后台/未加载会话也可用）取对应 `sourceMessageIndex` 的 assistant 消息，截取 `question` fence 之前的诊断正文，写入 Decision 的 `question_reason`；若属于开发票据且有 `ticket_id`，同时以 `workbench diagnosis:` 追加 deck 评论（诊断逐行转为 Markdown 引用，避免正文里的 `##` 截断评论解析）并提交主工作区（worktree 锁内；失败只告警，不阻塞 Decision）。`dev-ticket.md` 补充阻塞时必须调用 `wb_dev_ticket_fail` 并将根因/证据/已提交改动写入 reason。
4. **测试**：host_projects 增加项目根/worktree/嵌套项目最长匹配用例；webxui 增加运行中开发 execution 的 question 对账用例，断言 Decision 含 4 个选项、`question_reason` 带诊断、deck 收到诊断评论。

## 取舍

- 不开放 agent 直接调用 `deck_issue_patch`；deck 写入仍由工作台在主工作区持锁完成，保持 ADR-0039 的 tracker 边界。
- 运行中提问会在 deck 留一条诊断评论，可能比只留聊天更啰嗦，但能保留根因和证据；若诊断正文为空则不写评论。
- worktree 路径继承项目规则也意味着项目级宿主工具对项目内任意后代目录生效；这是 worktree 约定需要的范围，不再新增路径白名单。

## Implementation

- 实施分支 `fix/159`；`agent/core/src/tools/host_projects.rs` 改为项目根路径前缀匹配（最长根）；`webxui/src/workbench/agent.rs` 对账覆盖 `open|running`，新增 `interaction_diagnosis` 通过 `session_view` 提取提问前诊断、写 `question_reason`，在开发票据新建问题 Decision 时追加 `workbench diagnosis:` deck 评论并持 worktree 锁提交主工作区；`dev-ticket.md` 增加阻塞时调用 `wb_dev_ticket_fail` 的步骤。
- 测试：host_projects 2 个单测；webxui 新增 `reconcile_tests::running_dev_question_creates_todo_with_all_options_and_deck_diagnosis`，扩展 FakeAgent/FakeTracker 支持 `state` 与评论捕获。

## Verification

- agent-core `cargo test --lib`：**37 passed**；agent `cargo test`：**186 passed**。
- webxui `cargo test`：**248 passed**（新增 1 个对账/诊断/4 选项测试）。
- 待部署后真实宿主补查 bug #6 的执行记录并确认 deck 诊断评论与待办 4 选项。

## 补充（2026-12-27，票 #161）：待办只接阻塞当前工作的问题

- 事实：票 #2 已关闭后，agent 在同一会话追问“接着做 #3 还是 #4？”，但工作台 flow/dev_run 已自动创建/调度 #3、#4；这类收尾后的流程性提问没有业务决策价值，不应阻塞 dev_run 或占用待办。对账若在票据刚关闭、会话仍 running 时命中，仍可能生成一条 pending question Decision。
- 决策：`interaction_check` 只同步**当前开发票据仍在 doing**的提问；execution 终态或开发票据已 done 时跳过并取消该会话遗留的 pending agent.question；`sync_execution` 在票据 done 时直接标记 completed、清 session_pending，不再等待收尾提问；dev-ticket prompt 明确 finish 后结束回合，下一张票由工作台自动调度，不要询问用户接着做哪张。
- 验证：webxui 全量 `cargo test` **249 passed**（新增 closed_ticket_question_is_cancelled_instead_of_entering_todo）；真实宿主旧收尾会话（票 #2 done）无 agent.question 待办。
- 取舍：完成/收尾阶段的 agent.question 只留在 agent 聊天界面，不复制到 webxui 待办；真正阻塞当前票据的提问仍会进入待办并写回诊断。

## 补充（2026-12-30，ADR-0130）：失败 execution 的提问标题回填

- 事实：开发 Agent 调用 `wb_dev_ticket_fail` 后 execution 变为 failed；它在最终回复里追加的 `question` 围栏被 `skip_questions` 跳过，但待办里的 `agent.failure` Decision 标题使用了完整失败 reason，和实际提问标题不一致。
- 决策：失败/中断 execution 仍不创建第二条 `agent.question` Decision；当同一 session 恰有一条待回答 question 且存在 pending `agent.failure` Decision 时，仅把该失败恢复 Decision 的 `question` 更新为 Agent question 的标题，失败原因保留在 `question_reason`。恢复选项和回答路径不变；`interaction_check` 与 `reconcile_approvals` 负责新事件和旧记录回填。

## 后续修正（ADR-0131）

- 上面的“失败恢复 Decision 标题回填”已撤销。失败恢复 Decision 保持工作台短标题与 retry/ai/back/cancel 选项；Agent 提问在 execution 恢复为 running 后按本文规则作为独立 `agent.question` Decision 进入待办，保留 Agent 自己的 title/options。`dev-ticket.md` 改为需要用户选择时先输出 question 围栏、不要先调用 `wb_dev_ticket_fail` 再提问；调用 fail 后不再输出 question 围栏。详见 ADR-0131。
