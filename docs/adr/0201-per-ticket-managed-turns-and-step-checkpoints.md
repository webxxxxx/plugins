# ADR-0201：串行开发按票分回合与步数检查点

- 状态：Accepted（2027-01-02）。票 #296。
- 关联事实：`plugins/agent/src/plugin/managed/*`（`managed_turn`、Attempt 循环、worker 输入白名单）、`plugins/webxui/package/workbench-flows/workbench.delivery.json`（`dev` 节点）、`plugins/webxui/package/prompts` 对应的 `templates/webxui/common/prompts/delivery-development.md`、`plugins/webxui/src/workbench/delivery.rs`；相关 ADR-0187（flow 托管回合）、ADR-0190（delivery flow）。

## 背景与事实

- delivery flow 的 `dev` 是根图上的单个 `managed_turn` activity：prompt 一次要求读取全部实施票、逐票实现，`max_model_steps` 为 128。所有票共享同一个 Agent 会话、同一个 Attempt 和同一个步数预算。
- 2027-01-02 当前 DeckCraft 需求的 dev Attempt `att-wu-run-1798861256506-3:dev:1:2` 在约 239 次工具调用后用尽 128 个模型步骤，已提交票 1/2/4/6，仍在继续票 2～8 的实现与测试；失败文案 `turn exceeded max model steps (128); aborted to stop a retry loop`，但日志是持续的真实编辑/测试不是空转。步数上限把“全部票的总工作量”当成了“单次调用的防循环保护”。
- 宿主 flow 引擎当前只允许 activity 位于根 run 顶层平铺图（`src/flow/engine/activity.rs` 拒绝 region/subflow/recursion 内 activity），因此不能直接把 dev 改成包含 `managed_turn` 的 map/region 循环；调大 128/1024 只会推迟上限再次命中，1024 仍不是合理边界。
- 共享 worktree 是串行开发的必要条件（避免多 Agent 抢同一票据/文件），但“共享 worktree”不等于“所有票必须共享一个回合和一份步数预算”。Agent `managed_turn` 已支持同一 WorkUnit 跨 Attempt 复用 session/worktree，也支持每次调用传入 `max_model_steps`。

## 决策

1. **Managed turn 支持 `segments`**：`managed_turn` 输入新增可选 `segments` 数组；每项是 prompt 变量覆盖对象。Agent 以 `vars` 为基础，逐项合并后渲染同一固定 prompt 模板，在一个 Attempt 内为每个 segment 启一个独立模型回合；同一 session、同一 worktree 保持串行。没有 `segments` 时保持旧的单回合行为。
2. **WebXUI 按票生成 segments**：新增 `wb_flow_dev_segments` flow 任务，读取 effort 的未完成实施票，按 `blocked_by` 做稳定拓扑排序（同层按票号顺序），为每张票调用既有 prompt 渲染得到 `task`，返回 `segments: [{ticket_id, ticket_title, task}]`；`dev` 节点用该数组替代原来的单一 `dev_prompt`，并保留项目/需求/effort/workspace 变量。没有可开发票时明确失败，不让 Agent 以空列表启动。
3. **每票独立回合和步数检查点**：`dev` 每张票仍配置 `max_model_steps=128`，但上限只作用于该票当前模型回合。Agent 检测到 max-model-steps 失败时，比较回合前后的 worktree 指纹（HEAD、`git diff HEAD --binary`、`git status --porcelain -z --untracked-files=all` 及未跟踪文件内容）；指纹变化视为真实进展，允许同一 Attempt 内带系统续跑上下文开始下一段，最多 4 次自动续跑；无变化或达到续跑上限则按 `turn_failed` 交回 flow recovery，不自动重试。
4. **保持共享 worktree 与旧行为**：不提高 flow 的 128 上限，不引入无限回合；不改变 pending question/approval/gate 的既有恢复路径；不要求在 flow 图中嵌套 activity，因此不改宿主 flow 引擎。

## 取舍

- 文件/提交进展是启发式：它不判断改动质量，只证明该回合确实改动了工作区或产生了提交；重复改写同一文件也可能算进展，所以用每票 4 次自动续跑作为上界。没有工作区变化时仍会及时停在 recovery，不会因“模型想继续”而无限跑。
- ticket 关闭本身不在 worktree 指纹中；开发票按 prompt 先实现/验证再关票，若有代码改动仍会推进。若 Agent 只关票不改文件，仍可能停在 recovery，由人判断，这是安全侧。
- `segments` 是 Agent/flow 协议扩展，仍由 WebXUI 生成每票任务；Agent 不读取 deck 票据、不写业务代码决策。
- 每票仍可能需要人工 recovery（例如长时间无文件变化），但不再让“票数多”本身耗尽整个开发阶段的预算。

## 验证方式

- Agent 单测：`segments` 预检/变量覆盖；同一 Attempt 两个 segment 各启一个回合且顺序正确；使用临时 git worktree 验证有文件变化时自动续跑、无变化时不续跑并进入失败/恢复；prompt 无残留变量。
- WebXUI 单测：`wb_flow_dev_segments` 过滤已关闭票、按依赖拓扑排序、重复调用稳定、提示词带 `ticket_id/ticket_title`；flow 定义回归断言 dev 节点使用 `segments` 且不再有单票之前的总开发 prompt 依赖。
- 真实宿主：部署 Agent 与 WebXUI；先让当前 pending recovery 重试，确认旧 run 在同一会话内跨过 128 步继续；再用新 flow/新 run 确认每票一个回合、已关闭票不重复、无进展时停在 recovery。不能把 fixture 通过当作真实完成。

## 实现事实（#296）

- Agent：`ManagedWorkUnit` 新增持久化 `segment_index` 与 `segment_prompts`；`managed_turn` 输入支持可选 `segments` 数组，`attempt.rs` 逐项合并 `vars` 后渲染同一固定 prompt 模板，回答 Attempt 只带 `answers` 时从 WorkUnit 的已渲染 prompt 恢复，不重发原任务。`managed_turn` 预检同样接受 segments。`runner.rs` 在同一 WorkUnit/session 内按 segment 逐回合执行，段完成后持久化下一段下标。分段 prompt 必须在 `mark_attempt_running` 覆盖本地快照前写入传入的 `ManagedWorkUnit`，否则会用旧空快照把已持久化的 prompts 冲掉；该竞态由“分段中途提问后回答并继续下一张票”的回归测试覆盖。
- Agent 步数检查点：新增 `progress.rs`，用 git HEAD、`status --porcelain=v1 -z --untracked-files=all`、`diff HEAD --binary` 和未跟踪文件内容计算 worktree 指纹。收到 `turn exceeded max model steps` 且前后指纹均为有效值且发生变化时，以隐藏系统上下文 `STEP_CONTINUATION_CONTEXT` 继续同段，最多 4 次；无变化、git 指纹不可用或耗尽次数时按原 `turn_failed` 路径交回 flow recovery。flow 的 `max_model_steps=128` 未改。
- WebXUI：新增 `wb_flow_dev_segments` 能力（`delivery.rs`）；读取当前 effort 未完成实施票，过滤 `done`，按 `blocked_by` 做稳定拓扑排序（同层按票号），环依赖明确报错；逐票调用既有 prompt 渲染生成 `segments[{ticket_id,ticket_title,task}]`。`workbench.delivery.json` 用 `dev_segments` 替代 `dev_prompt`，`dev` 节点传 `segments`；`requirements.rs` 的步骤条节点同步为 `dev_segments`。提示词 `delivery-development.md` 改为只处理当前票；关闭票不进入 segments，若回合中已关闭则由 prompt 要求直接结束。
- 测试：Agent 全量 **257 passed**（新增 `managed_turn_runs_one_model_turn_per_segment_and_continues_after_progress`：真实 worker/临时 git worktree，两票两回合、各一次 1 步上限续跑、跨段继续；`managed_turn_step_limit_without_workspace_progress_opens_recovery`：无文件进展不续跑并打开 recovery；`segmented_turn_answer_attempt_keeps_remaining_segments`：分段中途 question 的回答 Attempt 只带 answers，仍从持久化 prompts 恢复并继续第二张票；`progress` 两项指纹测试）；WebXUI 全量 **203 passed**（新增 `dev_segments_order_open_tickets_by_dependencies_and_render_one_prompt_per_ticket` 覆盖 done 过滤、拓扑顺序 2/4/3/5、逐票 prompt、环依赖报错；flow 定义与 prompt 回归通过）；`flow.exe validate` 通过。
- 真实宿主（2027-01-02，部署 Agent 0.41.153 与 WebXUI 0.3.211，宿主 flow 已同步 `dev_segments`/segments 绑定）：`wb_flow_dev_segments` 对当前 DeckCraft effort 返回 7 张未完成票（2,3,4,5,6,7,8），每票 task 约 1.7 KB；旧 run 的 dev recovery 提交 retry 后，Attempt `att-wu-run-1798861256506-3:dev:1:3` 在同一会话 `session-1798861737964481702` 中继续推进到第 3 个 turn 并完成（该 turn 记录 101 个模型步骤），8 张票全部关闭、开发 worktree 提交干净。该旧 run 的 flow 定义仍是单回合 dev，且本轮恢复未再次撞到 128 步，因此真实宿主只验证了同会话续跑，没有触发/证明自动续跑；自动续跑有 Agent 真实 worker 的 1 步上限测试覆盖。
- 随后真实 `integrate` 因主工作区票据元数据未提交失败，手工提交 8 个票据文件（DeckCraft `552fdfb`）并 retry 后进入 `quality`；该问题按 ADR-0202/#297 在后续 flow 中增加 `dev_commit` 节点。当前 run 最终停在 G4 gate 待人工确认。Agent 带“分段 prompt 回答 Attempt 持久化”修复的 SPK 在 dev 空闲后替换部署；WebXUI 的 `dev_commit` flow 也已部署。**新 flow 的每票分段 + 回答后继续下一票 + 自动续跑尚未在一个新 run 上做完整真实端到端验证**，目前由 Agent 257 项测试、WebXUI 203 项测试、flow validate、真实宿主 segments 生成与旧 run 续跑共同覆盖。
