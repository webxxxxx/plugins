# ADR-0131：工作台主区洁净、失败恢复与 Agent 提问分层

## 背景与事实

- 主工作区被工作台自己弄脏并阻塞 worktree 集成（用户截图与项目数据）：
  - `ensure_pending_record` 由 `wb_releases_list`（工作台每次加载项目都会调用）和 `wb_release_prepare` 调用，会在 G3 成立后写 `<workspace>/releases/pending.json`；该文件当时被 Git 跟踪，写入没有对应提交。
  - `store::git_commit` 使用 `git add -A`，所以 pending 文件会被后续任意工作台提交（例如 `a16ab44 chore: start ticket 1`、`b6fc016 chore: fail ticket 1`）顺带提交；但在下一次写入后、下一次工作台提交前，`wb_dev_ticket_finish` 的“主工作区有未提交改动”检查会拒绝集成。当前项目 Agent 的真实失败记录是 `M releases/pending.json`。
  - `releases/pending.json` 是待发布候选快照，id/headCommit/commits/openTickets 会随 HEAD 和票据状态变化；它不应作为源码事实提交，真正需要保留的发布记录是 `releases/<version>.json`。
- 失败恢复选择后主工作区仍会脏：
  - `handle_failure_decision` 的 `tracker::mark_ticket_status_for_effort(..., "todo")` 会改 deck issue 状态，但函数没有立即 commit；后续只能碰巧被别的 Decision 提交扫走。本次项目在解决 `dec-d727779304f9` 后，`.scratch/todo-req-0001/issues/01-state.md` 出现未提交改动（随后被 `dec-cd325da808b5` 的打开提交扫入）。
  - `handle_failure_decision` 先 requeue 票据并唤醒 dev_run；dev_run 的 `dispatch_ticket` 在票据已 todo、执行记录已 failed 时走 retry_turn，Agent 在仍有 pending question 的会话上生成了一段没有工具调用的重复回复。约 4 分钟后 `interaction_check` 才在 execution 变为 running 后打开真正的 Agent question Decision。
- 失败恢复 Decision 借用 Agent 提问标题造成误选：
  - 项目 `dec-d727779304f9` 的选项顺序是 `retry / ai / back / cancel`，用户实际解析到的答案是 `ai`（“交给 AI 分析/修复后重试”），不是“退回上一阶段”。
  - ADR-0130 让失败恢复 Decision 使用 Agent question 的标题，但选项仍是工作台恢复动作；用户按截图里 Agent 提问的第三项（“让 Agent 在主工作区处理该文件并重试”）理解待办选项，点到了工作台恢复动作的另一项。Agent 的待回答问题 `ticket-1-finish-unblock` 仍留在 session `pending_questions` 中，未被写成交互回答，所以 Agent 不会按用户意图处理主工作区文件。
  - 当前项目后来生成了真正的 `agent.question` Decision `dec-cd325da808b5`，标题与四个 Agent 选项正确；但它是在失败恢复动作触发 retry_turn 之后才出现，已经造成“选了没反应”的体验。
- `package/prompts/dev-ticket.md` 第 6 条当前写“阻塞时调用 `wb_dev_ticket_fail`……需要用户决策时用提问/工作台 Decision”，同一回合里可能先 fail 再输出 question 围栏。两者分别生成失败恢复 Decision 与（被 execution 终态跳过的）Agent question，形成两套决策面。
- ADR-0062 的收尾边界仍有效：票据已 done 或 execution `completed/cancelled` 的收尾提问不进入待办；这里要修正的是开发过程中真正需要用户选择、但被 fail 先标成 terminal 的情况。

## 决策

1. **`releases/pending.json` 作为工作台临时元数据忽略，不提交**
   - 新 complex 项目的 `.gitignore` 模板加入 `releases/pending.json`。
   - 已有项目的 `ensure_pending_record` 在首次需要写待发布记录时执行迁移：如果 `.gitignore` 没有该项则补上；如果 `releases/pending.json` 在 Git index 中则 `git rm --cached`（保留磁盘文件，不删除内容）；随后提交 `.gitignore` 与取消跟踪变更。迁移后 pending 写入不再被 Git 跟踪或出现在主工作区脏检查里。
   - `releases/pending.json` 永远不由工作台主动提交；已发布版本记录、Decision、票据、规格等事实文件继续按原提交规则处理。
2. **工作台恢复动作必须原子提交自己改写的 tracker 状态**
   - `handle_failure_decision` 把票据从 blocked 改回 todo 后立即 commit（仅 requeue 成功时）；不能把 tracker 文件留给下一个无关提交顺手带走。
   - 该提交放在唤醒 dev_run 之前，避免流程读到“已 requeue 但文件未落盘/未提交”的中间态；测试和真实项目都以恢复后 `git status` 无该 tracker 改动为准。
3. **失败恢复 Decision 与 Agent 提问恢复分层（撤销 ADR-0130 的标题借用）**
   - `agent.failure` Decision 保持工作台自己的短标题“票据 {ticket_id} 失败：如何处理？”，选项固定 retry/ai/back/cancel；完整失败原因留在 `question_reason`。
   - 不再把 Agent question title 回填为失败恢复 Decision title；不再在 failed execution 上借标题/复用选项。`interaction_check` 继续按 ADR-0062 的 terminal 规则跳过终止执行上的提问，等执行状态恢复为 running 后，Agent 自己的 `agent.question` Decision 使用原始 title/options。
   - 这样用户在待办里看到的标题和选项属于同一个决策面：失败恢复动作是工作台恢复，Agent 提问是 Agent 的原始问题；不会出现“标题像 Agent、选项是工作台”的混合卡片。
   - 保留 ADR-0130 中“标题与完整原因分离、原因折叠展示、旧格式标题前端归一化”的部分；前端 helper 对历史上已借用 Agent 标题、但 `source=agent.failure` 的 Decision 统一回退显示为“票据 {ticket_id} 失败：如何处理？”（无 ticket 时为“失败恢复：如何处理？”）。
4. **开发提示词按决策类型分流**
   - `dev-ticket.md` 改为：若本票还能继续、只差用户做一个选择，直接在回复里输出 question 围栏并结束本回合，不要先调用 `wb_dev_ticket_fail`；只有本票确实无法继续（例如环境/权限阻塞且没有可由用户直接回答的问题）时才调用 `wb_dev_ticket_fail`，调用后不要再输出 question 围栏，待办由失败恢复 Decision 代表。
   - 这样新的失败流程不会再同时出现失败恢复 Decision 和 Agent question；用户回答 Agent 问题后回到同一会话继续，不再需要先选一次工作台恢复动作再回答 Agent 问题。
5. **保留的语义**
   - 不把 Agent question 的自定义选项并入 retry/ai/back/cancel；不自动替用户回答 Agent 问题；不改变 Agent question 协议、回写路径、worktree 隔离和 finish 门禁。
   - 已存在的 failure+question 记录不做破坏性合并；前端仍用标题/原因 helper 展示，新的执行状态恢复后由现有 `interaction_check` 生成真正的 Agent question Decision。

## 取舍与边界

- pending 文件迁移会生成一次工作台提交（`.gitignore`/取消跟踪）；这是为了保留工作区文件并停止后续自我污染。历史提交里已经存在的 `releases/pending.json` 不重写历史。
- 迁移提交沿用工作台现有 `store::commit`（含工作区修订记录）；它只在该旧路径被跟踪或 `.gitignore` 缺项时执行，之后不再触发。
- 失败恢复 Decision 的选项与 Agent 提问选项不同是正确的分层；唯一剩下的两步交互是历史上同时存在 failure+question 的旧记录，新提示词不再产生这种组合。
- 不改变 `wb_decisions_resolve` 的既有失败恢复答案语义；本次只让 requeue 状态落盘提交，并撤销有害的标题/选项混合展示。

## 验证方式

- Rust：新 complex 项目 `.gitignore` 包含 `releases/pending.json`；手工把旧 pending 加入 index 后调用 list/ensure，断言迁移后 `git ls-files` 不再跟踪、文件仍存在、`.gitignore` 含该项、工作区无 pending 改动。
- Rust：失败恢复 requeue 后立即产生 `chore: requeue ticket ...` 提交，真实 tracker 文件不再脏；失败 Decision 的 title 不借用 Agent question title、不会新增第二条 pending agent.question（terminal 时）。
- Prompt 测试：`dev-ticket.md` 含“先 question、不要先 fail”“fail 后不要复述 question”约束，并保留既有编辑器约束/无 Tailwind 断言。
- 全量 Rust 与前端测试、语法/diff 检查、构建替换安装；真实项目 `D:\test` 核对 pending 已取消跟踪、恢复后 tracker 提交干净，以及 `dec-cd325da808b5` 是带 Agent 原始选项的待办。

## 验证结果

- 新增/更新的 Rust 回归通过：`legacy_tracked_pending_release_is_ignored_without_deleting_the_file` 验证新项目模板包含忽略项，模拟旧 tracked pending 后在 `wb_releases_list` 触发迁移，`.gitignore` 追加 `releases/pending.json`、`git ls-files` 不再列出该文件、本地文件仍存在、`git status` 不再出现 pending；`resolved_failure_retry_requeues_ticket_without_new_run_when_active` 增加断言，失败恢复 requeue 后最新提交为 `chore: requeue ticket 1`；`failed_ticket_question_does_not_rewrite_failure_title` 验证失败 execution 的 pending Agent question 不会改写 `agent.failure` 标题或生成重复待办；prompt 测试验证 `dev-ticket.md` 的 question/fail 分流约束。
- WebXUI 串行全量 **198 passed**；`workbench-ui-test.mjs` **41 passed**；`node --check`、`git diff --check` 通过；`size-lint` 仍只有既有 5 条，无新增。
- Edge/CDP 实页冒烟（真实工作台前端资产 + 内存桩宿主，0 failures）：失败恢复卡片显示“票据 1 失败：如何处理？”、选项仍为 retry/ai/back/cancel、默认折叠的原因保留完整文本；历史等待条/按钮禁用/连点防重/删除确认/附件移除确认检查继续通过，无浏览器运行时错误。
- 部署：构建并替换安装 WebXUI **0.3.211**（PID 30264，running）；安装的前端资产、`webxui.exe` 与源码 SHA-256 一致，安装的 `prompts/dev-ticket.md` 包含新的 question/fail 分流规则。
- 当前项目状态：`D:\test` 的真实 Agent question `dec-cd325da808b5` 已回答 `discard-main`，execution `exec-db8d61f5feea` 已完成，票据 1 及后续票据 2–6 已完成、票据 7 已启动；说明真正的 Agent question 路径可以恢复任务。由于 `releases/pending.json` 的历史 tracked 状态仍在，旧项目 `.gitignore` 迁移将在下一次工作台加载调用 `wb_releases_list` 时触发；本轮未在活动票据运行期间手工改写其 Git index。迁移行为已由临时仓库回归覆盖。
