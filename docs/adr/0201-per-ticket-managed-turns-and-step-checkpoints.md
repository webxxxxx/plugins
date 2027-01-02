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

- 待实现后回填。
