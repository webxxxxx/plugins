# 工作台流程：matt 技能路由、合并提问 Decision 与并发一票一会话开发

## Status

Accepted（2026-12-26；delivery-workbench-v1 流程改造，后续开发以本 ADR 为准）。**tracker 部分已被 [ADR-0027](0027-workbench-deck-tracker-single-source.md) 取代**：deck 是唯一 tracker，工作台不再禁止 `deck_*`，改用 deck 映射；matt 技能路由、合并提问 Decision、并发一票一会话和提示词集中管理仍按本 ADR。

## Context

工作台 v1 虽然物化了 matt-pocock-skills，但实际会话与流水线里存在四个偏差：

- 需求阶段 prompt 只直接调用 `wb_artifact_put` / `wb_tickets_set`，没有加载任何 matt 技能；初始需求与后续新增需求也没有区分技能路线。
- `agent.question` 按每个 `question` 围栏各建一个 Decision、各自回写一次 `chat.interaction_responses`，一轮多个问题要用户多次提交，也会产生多条用户消息。
- 开发阶段只有一个 `dev_chat` 会话串行处理全部 ticket；`wb_dev_ticket_start` 虽然按票建了执行记录/后台会话，但 flow 没有真正用这些会话，也没有并发调度。这不符合“一票一会话、只做已解锁票”的目标。
- 后台会话虽然有独立 transcript，但会话标题/可见性没有专门保证，用户在 agent UI 中不容易确认所有阶段、所有 ticket 的对话记录。

## Decision

### 1. 需求阶段：按初始/后续选择 matt 技能，最终必须建票

- **初始需求**：项目还没有完成过一次需求阶段（deck 中没有 spec 且没有实施票）时，走 `wayfinder`。flow 的需求聊天以 `/wayfinder` 显式加载技能；prompt 按 ADR-0027 使用 deck tracker 作为唯一 tracker（`wb_artifact_put` 只保留 requirement 原文/摘要，spec/map/实施票由 deck 维护）。
- **后续新增需求**：已有需求产物的项目再次进入需求阶段时，由 AI 自行判断规模：跨多个会话/需要共享地图时用 `wayfinder`，否则用 `grill-with-docs`。判定发生在同一次需求聊天里，AI 通过 Skill 工具加载选中的技能。
- **两种路线最后都要出票**：`grill-with-docs` 与 `grilling` 本身只负责追问（前者还写 ADR/GLOSSARY），`wayfinder` 产出的是决策地图与决策票；它们都不产出开发实施票。需求阶段在技能使用完后必须继续加载 `to-spec` 和 `to-tickets`（或按技能内容产出同等结果），把结论落到 `wb_artifact_put`（requirement/spec）与 `wb_tickets_set`（带 `blocked_by` 的实施票）。后续新增需求需先读取既有 requirement/spec/tickets，用完整票据集写回，保留未受影响的既有票。
- **技能可调用性**：在工作台随包/物化的技能副本中，移除 `wayfinder`、`grill-with-docs`、`to-spec`、`to-tickets` 的 `disable-model-invocation`，让后续需求的 AI 判定和技能串联可以通过 Skill 工具完成；其余 matt 技能保持上游行为。初始需求用显式 `/wayfinder`；开发票会话用显式 `/implement`，由 implement 技能再加载 `tdd` 和 `code-review`（这两个技能本来就是模型可调用的）。
- ~~需求阶段的工作台产物/票据是唯一写入目标；不要求模型使用 deck 或本地 `.scratch` 跟踪器，prompt 明确禁止另起一套 tracker。~~ 已被 ADR-0027 取代：deck 是唯一 tracker，工作台映射 deck 的 spec/map/tickets，不再保存 spec.json/tickets.json。

### 2. 一轮对话中所有 question 合并为一个 Decision，一次提交

- agent 侧仍按“一个 `question` 围栏一条 pending interaction”上报（`pending_interactions`）；工作台在 `wb_agent_interaction_check` 中把**同一 session 当前全部未答 question**聚合为一个 `source=agent.question` 的 Decision。
- Decision 新增 `questions` 数组（题目标题、描述、单选/多选、选项、`interaction_id`、`source_message_index`、`ordinal`、`kind`、稳定 key），并保留 `links.interaction_group_key` 与 `links.interactions` 作为幂等和回写的权威映射；单个问题时同时保留旧的 `links.interaction_*` 字段以兼容既有调用方。
- 幂等键是 `session + 排序后的全部 interaction 引用` 的哈希：同一轮重复检查不重复建 Decision；问题集合变化（新问题出现/旧问题已被回答）才是新的 Decision。
- 工作台 UI 对 `questions` 渲染多题表单（每题单选/多选），**一次“提交”按钮**收集全部题目的选择。`wb_decisions_resolve` 的复合答案形如 `{ "answers": [ { "key": "...", "selected": ["..."] }, ... ] }`；后端逐题校验选项、单选/多选和必答。
- 回写时 `wb_agent_apply_decision` 只调用一次 `agent.chat { session_id, prompt: "", interaction_responses: [全部题目的响应] }`；agent 后端一次校验并写入同一条用户消息的 metadata。`interaction_audit` 记录 decision 与全部 response；同一 Decision 重复 apply 返回 `already_applied`。
- agent UI 继续从用户消息的 `interaction_responses` 元数据重建已答状态：所有题目的控件禁用、选中项保持勾选、用户气泡显示全部摘要（如 `Q1:A;Q2:AB`）。这属于历史/重载回显；不存在模拟点击。

### 3. 开发阶段：matt 标准流程 + 并发 + 只做已解锁票 + 一票一会话

- 开发会话的 prompt 以 `/implement` 开头，显式加载 `implement` 技能；技能正文要求调用 `tdd` 并在完成后调用 `code-review`。ticket prompt 只包含当前 ticket 及其上下文，并指示加载 `tdd`、使用 red-green 循环、完成后加载 `code-review` 做 Standards/Spec 双轴审查并修复；最后用 `wb_dev_ticket_complete` 提交验证结果。
- `wb_dev_ticket_start` 以**稳定票据键**（项目 + ticket id）创建执行记录与后台 agent 会话，不再把工作区 revision 放进幂等键（票据状态更新本身会改 revision）。同一票据全程只有一个会话。
- 新的 `wb_dev_run` 代替 flow 里的单个 `dev_chat`：
  - 每轮读取票据，只为 `status=todo` 且所有 `blocked_by` 已 done 的**已解锁**票据启动会话；
  - 工作台不再维护自己的并发上限；每轮尝试派发已解锁票，遇到 agent 的 `max_concurrent_sessions` 拒绝即停止本轮派发，下一轮重试；已启动的会话不重复启动；
  - 轮询每个活跃会话的审批、待答问题与运行状态，复用审批/提问 Decision 与一次回写路径；
  - 会话等待用户回答时保持轮次运行；已解锁票据可并行，阻塞票不会启动；
  - 全部票据 done 才返回成功；没有运行中会话且没有可启动的已解锁票（仍有 todo/doing/blocked）时返回失败信息，由 `wb_dev_check` 拦截；
  - 会话结束但票据仍未 done 时不会无限重试，交由失败分支/人工处理。
- flow 删除 `dev_open`/`dev_chat`/`dev_watch`/`dev_wait`，由 `wb_dev_run` 直接驱动开发阶段；失败/阶段检查语义不变。
- 所有工作台创建的 agent 会话（需求、原型、每个 ticket）都是项目下的独立后台会话，并带稳定、可读的标题（例如 `T1 基础实现：...`、需求/原型阶段标题）。agent UI 的会话列表展示这些会话，打开任一即可查看该阶段/该 ticket 的完整对话记录；不把它们合并成单一大对话。

### 4. 提示词统一管理（webxui 插件内，不散落）

- 阶段提示词统一放在 `plugins/webxui/package/prompts/*.md`（随 webxui 插件包分发）：`requirement-initial.md`、`requirement-added.md`、`prototype.md`、`dev-ticket.md`。flow JSON 不再硬编码长段提示词，Rust `dev.rs` 也不再拼提示词字符串。
- 新增工作台只读能力 `wb_prompt_render {name, variables}`：按 name 读取随包模板，替换 `{{变量}}`；模板缺失、路径非法或存在未替换变量时直接报错。flow 用 `wb_prompt_render` 节点取 prompt，再传给 `agent.chat`；`wb_dev_ticket_start` 在 Rust 内复用同一 renderer 生成 `dev-ticket` 提示词。
- 模板变量只承载项目/票据/feedback 等运行时数据；matt 技能仍是独立技能包（由 agent 的 Skill 工具加载），工作台业务提示词不塞进 matt skills，也不依赖 agent 侧 `file.read` 跨仓读取。
- 模板随插件版本发布：改提示词需要重新打包/安装 webxui（或更新安装目录 `prompts/` 后重启），v1 不做热更新/在线编辑。

### 5. agent UI 可见性

- 不新增隐藏会话；工作台创建的会话都通过 `session_new active=false` 绑定到工作台项目，并写显式 title，保证 agent UI 的项目会话列表能列出所有阶段和所有 ticket 的会话。
- 同一 ticket 的追问/回答续轮仍落在该 ticket 会话；不同 ticket 的对话互不混合。需求阶段的多轮问答也留在需求会话。

## Verification

- plugins/webxui：`cargo test` **174 passed**（其中 workbench 29 passed）；`cargo test workbench::tests` 新增覆盖 `requirement_mode_uses_wayfinder_first_then_ai_choice`、`prompt_templates_render_and_reject_missing_variables`、`grouped_questions_become_one_decision_and_one_writeback`、`dev_tick_dispatches_unlocked_tickets_concurrently_one_session_each`；前端 `workbench-ui-test.mjs` 9 passed（新增组合提问一次提交测试）、`workbench-editor-test.mjs` 4 passed。
- plugins/agent：`cargo test --bin agent` **168 passed**；新增 `workbench_workflow_skills_are_model_invocable`，确认随包 `wayfinder`/`grill-with-docs`/`to-spec`/`to-tickets` 可见，`implement` 仍保持显式 slash 加载。
- flow：`flow validate` 通过；`webxui.workbench.pipeline` 已注册 26 节点（`req_mode`、`req_prompt_init/add`、`req_chat_init/add`、`proto_prompt`、`dev_run`），`proto_open`/`dev_run`/`req_watch` 使用 `join:"any"` 汇聚条件分支。
- 真实宿主（本机 `svcd 0.2.15` + `webxui 0.3.96` + `agent 0.41.129`）：
  - 空白 complex 项目 `wb_requirement_mode` 返回 `initial=true, mode=wayfinder`；写入 requirement/spec/tickets 后返回 `initial=false, mode=ai_choice`；`wb_prompt_render` 成功渲染并拒绝缺变量；`wb_dev_ticket_start` 生成以 `/implement` 开头、含 `tdd`/`code-review`/工作区的提示词。
  - 需求/原型/两张 ticket 的独立后台会话都出现在 `agent.sessions_list`，标题分别为 `需求拆解 · <项目>`、`原型生成 · <项目>`、`T1 <票题>`、`T2 <票题>`，项目归属与工作区一致。
  - 真实初始需求 run：`req_mode → req_prompt_init → req_chat_init → req_watch → req_wait` 按预期推进；`req_chat_init` 的用户消息以 `/wayfinder` 开头，会话内可见 `Skill` 加载调用（wayfinder 技能已真实注入）。
  - 以 `start_stage=development` 启动无票据项目：`dev_run` 返回 accepted，后台任务无票据时产生 `stalled`，经 `flow_run_signal` 唤醒 `dev_wait`，随后 `dev_check` 以“开发阶段没有票据”失败；证明后台调度→signal→wait→check 链路可用。
  - 单元测试验证并发调度：T1/T2 同时启动两个独立会话，T3（blocked_by T1）在 T1 完成前不启动；T1 完成后 T3 使用新会话；三张票会话标题/项目正确；全部完成后 `done=true, active=0`。
  - 测试用临时项目、会话与 run 已清理，workbench 项目注册表恢复为探测前状态。

## Known limits

- ~~多个 ticket 会话按需求同时写同一个工作区并各自 `git add/commit`，v1 没有工作区写锁/集成分支/worktree；并发提交可能互相竞争，后续若要强并发需引入串行提交或 worktree/分支模型。~~ 已由 [ADR-0039](0039-hard-isolated-ticket-worktrees.md) 取代：开发票据改为每票独立 worktree + 工作台带锁集成。
- 提示词来自随包 `package/prompts/`，不做热更新/在线编辑；改模板要重建/安装 webxui 插件。
- `to-spec`/`to-tickets` 原始技能面向一般 issue tracker；ADR-0027 之后由 deck tracker 直接承载，工作台通过 deck 能力映射，验收以 deck spec/实施票与门禁为准。
- agent UI 只保证后台会话在项目会话列表可见并带清晰标题；没有额外“按阶段/按 ticket 分组”的专用 UI 过滤。
- 初始/新增需求判定基于现有 requirement+spec+票据事实；清空这些事实会被视为初始需求。
- `wayfinder` 的原始 issue-tracker 语义映射到工作台工件/票据上，由 prompt 约束；不引入 deck 或本地 `.scratch` 跟踪器。
- 开发并发只由 agent 的 `max_concurrent_sessions` 控制；`wb_dev_run` 和 flow 不再有工作台侧的 `max_sessions` 参数/默认值。并发受限时后台调度停止本轮派发并持续重试，不把该错误计入失败。
- agent 插件另设 `max_loaded_sessions`（默认 0=不限）限制同时驻留内存的顶层根会话数；`max_concurrent_sessions` 只限制运行中的 chat 回合，不再映射成 core 的根会话上限（修复前 `max_concurrent_sessions + 1` 会让空闲后台会话占掉名额，导致建会话报“顶层会话数量已达上限”）。
- 一轮/一个 Decision 的问题数受 agent 单次 `interaction_responses` 上限（16）约束。
- 技能正文来自随包 matt-pocock-skills；修改的是技能可见性元数据（四个流程技能允许模型调用），不修改技能业务指令。
