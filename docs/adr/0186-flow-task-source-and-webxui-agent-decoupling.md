# ADR-0186：flow 为工作单元唯一事实源，WebXUI 与 Agent 解耦

- 状态：Accepted（2027-01-01；需求经逐轮确认并进入首期实现）。flow 引擎侧只做向后兼容的增量能力；WebXUI 可以重构；术语采用最小扩展，现有 IR/引擎术语沿用原定义，只补充缺失的新概念。flow 引擎侧的接口契约须在 plugin-manager 另落 companion ADR。
- 实现切片（2027-01-02）：flow 引擎侧见 plugin-manager ADR-0083（`flow.worker.*` / `flow.requests.*` 已落地）；Agent 侧 managed-turn worker、托管会话、问题/审批上抛与 prompt 版本固定见 [ADR-0187](0187-agent-managed-turn-worker.md)（票 #276，已实现 Agent 侧）；WebXUI 领域动作 worker 见 [ADR-0188](0188-webxui-domain-action-worker.md)（票 #277）；WebXUI Request/恢复待办 UI 见 [ADR-0189](0189-webxui-flow-request-ui.md)（票 #278，已实现）；真实宿主端到端与旧路径退场仍见 #279，未在本 ADR 状态里宣称完成。
- 关联：`plugins/webxui`、`plugins/agent`、plugin-manager 的 flow 引擎（ADR-0055/0057/0065/0070/0077）以及既有工作台 ADR-0017/0030/0037/0184/0181。
- 首期 WebXUI 领域动作实现事实见 ADR-0188（`docs/adr/0188-webxui-domain-action-worker.md`）。

## 范围边界（2027-01-01 复核）

- **flow 只增强，不重写**：不替换 journal、run/node/wait/human/on_pause/子流/SSE/控制面等现有语义，不迁移或改写已有用户 flow。新增 durable worker activity、动态 Request/RequestGroup、worker 协议/队列作为可选能力，由新 flow 定义或新节点/API 使用；现有同步 task/run 线程继续按原行为运行。
- **WebXUI 允许重构**：可以删除 watcher、dev-run、triage-followup、Decision、flow 定义自注册和旧恢复逻辑，并按阶段迁移到 flow 的新能力；这是 WebXUI 侧改造，不是 flow 引擎重写。
- **Agent 只加接口**：新增 managed-turn worker API、prompt 解析/版本固定和问题/审批上抛；直接 Agent 聊天、旧 pending 交互和 active session 行为保持不变。
- **术语采用最小扩展**：flow 现有 IR 与引擎术语（`flow/2.0`、`Node`、节点 `kind`、`Run`、`Revision`、`wait_id`、`worker 释放` 等）沿用原定义，不改名、不重定义；只补充新任务模型缺少的 WorkUnit / Attempt / Request / RequestGroup / Worker 等标准词。flow 引擎行为按上一条保持增量兼容。

## 背景与当前事实

- WebXUI 当前同时维护多套执行事实：flow 的 run 与 wait，WebXUI 的 execution 记录、Decision、后台任务（`workbench.dev-run`、`workbench.triage-followup`、`workbench.approval-watch`）和票据标签。流程推进依赖 watcher/followup 回查 Agent 状态并补发 flow 信号。#271–#273 的 watcher 世代、重启中断 followup、分诊会话收口问题，以及 ADR-0037 的 dev-run 恢复，都是这套多源状态对账的补丁。
- Agent 的 question 是回合级语义：助手消息中的 question 被解析成 `pending_interactions`，回合结束后会话空闲；用户在下一回合通过 `interaction_responses` 回答。WebXUI 目前用 Decision、approval-watch 和自动审批回写把这段回合语义桥接进流程。
- flow 引擎本身已有 journal 权威、run 定义快照与 revision 固定、`wait_id` 幂等、human/gate/wait、事件信箱、子流、重试/超时、SSE 重放、effect/idempotent 未知结果安全门。当前缺口是长时间运行调用仍主要由插件后台任务/调用作业承载，flow 没有作为一等对象的持久 worker activity；没有跨 run 的全局等待请求/待办索引；`on_pause` 只是失败的 best-effort 回调；daemon 重启会把运行中的 call job 标为 `interrupted`。已有用户应用 flow 必须继续兼容。
- 现有 WebXUI prompt 由 plugin-tools 模板组合并在插件内渲染；本次确认 prompt 改为插件 SPK 携带的数据目录，按插件 id + prompt 文件名引用，由插件版本发布。

## 决策

### 1. 角色与唯一事实源

1. **flow 拥有执行事实**：WorkUnit、Attempt、Worker 租约、等待 Request/RequestGroup、回答结果、重试、取消与恢复；流程定义只归 flow 注册表。
2. **WebXUI 拥有领域事实**：项目、页面、需求、票据正文、工件、附件、发布记录和编辑器；它提供领域动作 worker 与 UI，不再拥有执行状态、流程待办、后台调度、flow 信号或恢复逻辑。
3. **Agent 拥有对话事实**：turn、transcript、工具调用、token、会话；它通过 Agent worker 执行 flow 的 Attempt，不能决定 workflow 状态。
4. 用户直接与 Agent 聊天、编辑器 AI refine 不属于工作台 workflow，保持现有交互机制；WebXUI 不再切换 Agent 的 active session。
5. 不复用或另造第二套 Job/流程引擎；在现有 flow 上增量补齐任务能力。现有 flow/2.0 同步 task、wait/human、on_pause、事件信箱、子流、SSE 等语义和已起 run 保持兼容，新的 durable activity/worker/动态 Request/全局查询作为增量能力引入；不重写现有执行核心，两条执行路径并存。

### 2. 标准词汇

flow 现有 IR 与引擎术语沿用原定义：`flow/2.0`、`Node`、节点 `kind`（含 `task`）、`Run`、`Revision`、`wait_id`、`worker 释放` 等不重定义、不改名。以下只补充新任务模型此前没有的定义：

- **WorkUnit（工作单元）**：flow 中持久化的逻辑工作单元；一次 flow run 是根 WorkUnit，run 的节点或子流程对应子 WorkUnit。WorkUnit 创建时固定 Revision，状态只由 flow 修改。`kind: task` 仍是 IR 的节点类型，与这里的 WorkUnit 概念不同。
- **Attempt**：Worker 对 WorkUnit 的一次有界执行，可结束为 `completed` / `needs_input` / `failed` / `cancelled`。等待 Request 时 Attempt 已结束并释放 Worker；Agent 的一次 turn 是一次 Attempt；回答后由新的 Attempt 继续同一 WorkUnit。
- **Request / RequestGroup**：工作流中等待人工输入的持久请求；一次原子提交对应一个 RequestGroup，一次校验、一次提交、一起解决。pending Request 是流程待办的唯一事实源。
- **Worker**：从 flow 领取 Attempt、执行 WorkUnit 的工作并上报结构化结果的执行者；Agent worker 执行 Agent turn，WebXUI 提供领域动作 worker。Worker 不拥有 WorkUnit 状态。`worker 释放` 沿用原定义，指 run 进程的释放/唤起，不是这里的 Worker。
- **托管 Agent 会话**：由某个 Agent WorkUnit 独占的后台 Agent 会话，跨该 WorkUnit 的多个 Attempt 复用，不切换用户的 active 会话，终态后保留 transcript。
- **Prompt 资源**：插件 SPK 内 `payload/prompts/<name>.md` 的只读 prompt 文件，按插件 id + 文件名引用；内容随插件版本发布，WorkUnit 创建时固定插件版本与 prompt hash。

### 3. 流程定义与版本

1. workflow 定义是 flow 注册表中的带版本运行时数据。新 run 默认使用所选 flow id 的最新已发布 revision；API 支持显式固定 version/revision；运行中的 WorkUnit 永远固定起跑 revision。修改定义不影响在飞 run。
2. WebXUI 不再把工作流定义随插件打包并启动线程自注册；不再在 WebXUI 里重复做流程编辑器。第一阶段用现有 flow console/API + JSON 定义；WebXUI 只启动标准 flow id、传参数和选择版本。项目级自定义流程选择/覆盖留到后续。
3. “不改代码”的边界：增删/重排阶段、条件、重试、超时、人工门、表单、模型与技能参数通过新的 flow revision 完成；节点使用通用活动类型（Agent 回合、验证/命令、人工 Request、子流程）。新增一种从未有过的副作用或外部系统仍需 worker/provider 代码。
4. prompt 不是 flow revision 内容：见第 7 条。

### 4. Agent question、Agent 会话与自动审批

1. 一个逻辑 Agent WorkUnit 独占一个项目后台 Agent session，跨它的多个问题回合复用同一个 session；flow/WebXUI 从不把工作流会话设为 active，也不因流程要求切换或归档 active session。WorkUnit 终态后 transcript 保留供审计；归档/删除只是保留策略或操作员清理，不是流程步骤。
2. 每个 Agent Attempt 是一个 turn。遇到问题时，该 turn 结束并以结构化 `needs_input` 返回问题组；Agent 的 `pending_interactions` 保留为对话/恢复材料，不是流程待办。flow 将 WorkUnit 置为等待并持久化 RequestGroup；用户经 flow 提交回答后，flow 启动同一 session 的下一 turn。
3. 一次用户提交回答一个 RequestGroup，组内原子提交；一个问题组内可有多个问题。flow 的 Request 保存问题/选项/自由填写/引用等结构化数据，不解析模型 question 围栏。
4. 工作流中所有人工等待统一为 flow Request：Agent 问题、需要人工的工具审批、G1/G2/G4 人工门、失败后的重试/放弃人工选择、未知副作用的恢复裁决。人工暂停/继续/取消/重试是操作员控制命令，不是 Request。直接 Agent 对话和编辑器 refine 的交互不进 flow。
5. 自动审批/推荐答案和工具 auto-approve 的策略归 Agent worker：worker 在提交 flow 前能自动回答/批准的直接继续，不产生人工 Request；只有确需人工时才创建 Request。项目级配置仍由 WebXUI 领域数据保存并传给 worker；flow 不理解推荐选项或问题语义；G1/G2/G4 默认仍是人工门，除非 flow 定义显式配置自动门。保留既有阶段策略（如分诊问题不参与自动审批）。
6. flow 托管的 Agent 会话在 Agent 面板中不能绕过 flow 直接回答：只读跳转或通过 flow 提交；否则 flow 与 Agent 会出现两份待办。

### 5. Worker 协议、并发与资源隔离

1. flow 的 WorkUnit/Attempt 状态是唯一执行事实；新的 durable worker activity 不得让 flow 线程阻塞等待 Agent/构建/发布长任务，现有同步 task 节点和 run 线程行为保持不变。worker 认领 Attempt，带租约、心跳、取消和结构化结果上报；复用现有 `svcd.job_*` 只能作为底层执行句柄或传输，不能成为第二套流程状态。
2. Agent worker 在 Agent 插件执行 Agent turn；WebXUI 提供领域动作 handler（worktree/workspace、验证、构建、发布、票据投影等）。作为 WebXUI 侧的重构，WebXUI/Agent 的新流程路径不再创建 watcher、followup、dev-run 或独立恢复循环；未迁移的旧路径按第 8 节继续运行，不改变 flow 引擎旧语义。
3. 首期要求单宿主多 worker 可靠并发；worker 槽按类型配置，不使用 `flow_max_runs` 代替任务并发控制。等待 Request 的 WorkUnit 释放 worker 槽；flow 提供队列/背压、Attempt 认领与 fencing，避免同一 Attempt 被重复执行。
4. 多票可并行；同一项目保留可配置的串行开发车道，并行票必须独立 worktree；合并、发布、推送等共享资源用 flow 资源租约串行；LLM provider/模型限制属于 worker/配额层。首期自动化至少覆盖 4 个并发 Agent Attempt、排队、等待释放槽和共享资源锁串行；真实宿主冒烟至少 2 个并发任务（含待回答问题与恢复）。
5. 默认恢复策略：只读或声明幂等的 activity 自动重试；写入、发布、推送等有副作用但结果未知的 activity 默认暂停等操作员裁决，除非活动声明安全可验证的恢复方式。Agent turn 中断时先查 session/租约和已产生输出，能安全恢复则恢复，否则先验证工作区/git/产物再决定；绝不盲目重跑。所有 Attempt/Request 有稳定身份，重试、重复事件和重复回答幂等。
6. 人工 Request 默认不自动超时；flow 定义可按 Request/Activity 配置 deadline，超时由该 activity 的恢复策略决定失败或转 recovery Request；取消 WorkUnit 关闭所有 pending Request 并通知 Agent 取消当前 Attempt；Request 关闭后的迟到回答幂等拒绝，不重新启动 worktree/turn。
7. 不可自动恢复时，flow 以 `recovery` Request（或至少查询可见的等待态）暴露，WebXUI 通用待办显示并可提交 retry/fail/mark-success/cancel 等 flow 恢复命令；首期支持这个通用恢复待办，不做每阶段自定义恢复 UI。

### 6. 数据、待办与领域投影

1. flow 只保存执行状态的引用/快照（blob refs、输出、证据、prompt 引用等），不成为项目/页面/需求/票据正文/工件/发布记录的通用数据库；领域存储仍是这些内容的权威。
2. 票据标签、doing/done 等只能作为领域展示或由 flow 结果生成的最终投影，不能反过来驱动流程或用作 watcher 判断依据。
3. WebXUI 待办列表、Agent 面板问题卡片是 flow Request 的视图；WebXUI Decision 不再承担 workflow 待办。
4. 首期单用户本地使用；Request 预留 owner/role 引用，但不做 assignee/candidate group/claim/角色 ACL/多用户分配 UI。

### 7. Prompt 资源与插件版本

1. prompt 作为插件 SPK 中的只读数据目录（建议 `package/payload/prompts/<name>.md`，与 Agent 的 `payload/skills` 类似），通过 `pluginId + prompt 文件名` 解析；插件可自带变量渲染/模板组合能力。
2. 修改 prompt 需要重建/升级/安装新的插件版本，不再通过 flow revision 或 WebXUI 代码热改；flow revision 只决定引用哪个 prompt。这修正了“提示词只改 flow revision”的原设想。
3. run/WorkUnit 建立时固定解析到的 plugin version + prompt hash，之后升级插件不影响旧 WorkUnit；prompt 解析失败（插件/文件/版本缺失）时明确暂停/失败，不静默回退。
4. 首期不做独立 prompt 编辑器或 prompt 管理服务；现有 WebXUI prompt 模板可以打包进 WebXUI SPK 的 prompt 目录，由插件自己的渲染器处理变量/模板组合。

### 8. 迁移与首期切片

1. 按阶段切流：主流程（分诊→实施→验证）切换后，该阶段新任务绝不走旧 WebXUI 路径；尚未迁移的需求/原型/规格/完成核对/发布阶段暂时继续走旧编排，直到各自迁移完成。各阶段迁移完成后删除该阶段旧入口/定义；所有阶段完成后删除旧后台任务、Decision、watcher 和旧接口。同一个阶段的同一个任务绝不双写两套状态。
2. 不做旧数据迁移：正在跑的旧 flow run 继续按旧快照收口（或人工收口）；旧 WebXUI execution/Decision/task 不再启动新流程；旧接口只在对应阶段迁移前/后做临时兼容，主流程稳定后删除，不长期双写。
3. 首期必须包含：
   - flow：durable WorkUnit/Attempt/Request/Worker、队列/租约、动态提问、全局请求查询、旧 flow 兼容；
   - Agent：managed-turn worker、问题/审批上抛、自动审批策略、prompt 解析/版本固定；
   - WebXUI：主流程领域动作、flow Request 待办与通用恢复 UI，`分诊→实施→验证` 在真实宿主临时项目端到端跑通；
   - 单宿主多 worker、失败/重复/租约/重启验收。
4. 首期明确不做：需求/原型/规格/完成核对/发布的迁移，flow 编辑器，prompt 编辑器，多用户分配，项目级流程选择 UI。其它阶段按第 1 条暂时共存。

## 验收标准（实现后回填）

- 任一组件（WebXUI、Agent、宿主）重启后，flow 的 WorkUnit/Request 不丢；安全可重试 Attempt 自动恢复；不可确认副作用停在人工/recovery Request；重复事件、重复答案、重复 worker 不产生重复副作用。
- WebXUI 启动不再靠扫描 watcher/followup/dev-run 补状态；流程托管会话不切换 Agent active session；Agent pending 不作为流程待办。
- 自动化覆盖：至少 4 个并发 Agent Attempt、排队、等待 Request 释放槽、worktree/合并/发布的资源锁串行；重复 Attempt 认领/租约过期/迟到结果；Request 组原子提交、超时/取消与迟到回答；prompt 版本固定/缺失失败；旧 flow/2.0 应用流程回归。
- 真实宿主（临时项目）端到端：分诊提问经 flow Request 回答 → 同 session 下一 turn → 自动进入实施 → 验证通过；无 WebXUI 重建的 watcher/Decision/followup。
- 增加/删除一个阶段仅注册 flow 新 revision，不改 WebXUI/Agent 代码；修改 prompt 通过插件版本发布；旧 run 的 flow revision 和 prompt 版本不随新版本变化。

## 后果与未决项

- flow 引擎成为工作台可靠性的核心，必须先补 worker/Request/全局查询等基础设施；WebXUI/Agent 的编排代码会大量删除，但领域动作和编辑器保留。
- WebXUI 仍负责领域数据和领域动作 worker，不能把它简化为只读查询层；它只是不再拥有执行/待办状态机。
- 复用 `svcd.job_*` 的具体方式、worker 租约/心跳/重试参数、全局 Request 查询 API 形状、flow 订阅/索引实现，作为 plugin-manager 侧 companion ADR 和实现票的内容；本 ADR 只锁定需求边界。
- flow 引擎的改动需要向后兼容用户应用 flow；新增的 prompt 目录/版本解析需要定义跨插件读取权限与错误语义。
