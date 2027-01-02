# ADR-0190：WebXUI 全链路交付 flow（创建需求 → 发布）

- 状态：Accepted（2027-01-02）。取代 [ADR-0186](0186-flow-task-source-and-webxui-agent-decoupling.md) 中“首期只迁移分诊→实施→验证、其余阶段继续走旧编排”的范围；ADR-0187 的 Agent Worker 协议继续有效，本 ADR 在此基础上增加可强制的人工门和完整阶段。plugin-manager 侧配套见 ADR-0084。
- 关联事实：新实现位于 `plugins/webxui/package/workbench-flows/workbench.delivery.json`、`plugins/webxui/src/workbench/{delivery,flow_actions,requirements,flows,prompts,host_events,diagnostics}.rs`、`plugins/webxui/src/flow_domain.rs`、`templates/webxui/common/prompts/delivery-*.md`、`plugins/webxui/package/payload/web/workbench.js`；Agent/plugin-manager 侧见 `plugins/agent/src/plugin/managed/**` 与 ADR-0084。旧编排事实原位于 `workbench.pipeline.json`、`workbench.complete.json` 与 `workbench/{dev,decisions,agent,prototype}.rs`；#283 已删除这些 flow 定义与旧执行/Decision/原型确认模块，`release.rs` 保留为发布准备/历史/附件能力。实现票由本 ADR 对应的 tracking issue 统一跟踪。

## 背景与事实

### 旧工作台编排

- `webxui.workbench.pipeline` 是一张不使用 durable activity 的平铺 DAG：`req_open(req_watch)` → `req_check` → `gate1(human/on_pause → wb_decisions_open)` → `requirement_route` → 可选 `proto_*` → `spec_*` → `dev_run(wb_dev_run)` → `dev_check` → 可选 `complete_*` → `gate3_rule` → `gate4`。Agent 回合由 `agent.chat` 同步任务驱动，阶段完成靠 watcher、wait 和 Working 记录投影，人工门靠旧 Decision。
- `webxui.workbench.complete` 另起一张 flow 做完成核对；`dev.rs` 再按票启动旧 `wb_dev_run`/watcher 后台任务。这些路径与 flow 的 WorkUnit/Attempt/Request 不是同一套事实源。
- 现有 WebXUI flow 领域动作（ADR-0188）已经提供 `wb_flow_worktree_prepare`、`wb_flow_worktree_integrate`、`wb_flow_ticket_project`、`wb_flow_verify`、`wb_flow_build`、`wb_flow_publish`，并有 flow Worker、资源锁、取消与恢复声明。
- flow/2.0 的根 run 不能成环；durable activity 只能位于根 run 顶层平铺图，同一 run 同时最多一个活跃 activity，region/subflow/recursion 内的 activity 在加载期或运行期明确拒绝。

### 旧路径为什么不够

1. 旧 pipeline 只走到开发/发布确认，不包含新的构建、发布与发布记录闭环；发布仍由工作台旧任务/手动发布完成。
2. 旧 G1/G2/G4 是 flow `human` 节点 + Decision，不进入 RequestGroup；新工作台待办无法把人工门作为唯一待办源。
3. 旧阶段 watcher 和 `dev_run` 在重启后需要额外恢复线程，且不满足“一个 WorkUnit 一个可恢复 Attempt”的新恢复契约。
4. 用户明确要求从创建需求到发布是一整条链路，并明确不考虑旧数据/旧 run 兼容；保留旧编排只会形成第二套事实源。

## 决策

### 1. 一条根 flow 覆盖完整交付

新增随包 flow `webxui.workbench.delivery`（`ir: flow/2.0`），版本 `1.0.0`。根图无环，节点按以下顺序推进；同一时刻只有一个 durable activity：

| 节点 | 类型 | 作用 |
| --- | --- | --- |
| `agent_prompt` | task | 调 `agent.prompt_resolve` 固定 Agent 的通用托管回合提示词引用 |
| `delivery_policy` | task | 读项目 `auto_approval` 设置，作为 Agent 托管策略 |
| `require_prompt` / `require` | task / activity | 渲染需求提示词；Agent 托管会话分析需求并写 `.scratch/<effort>/map.md`、`spec.md`，完成 G1 |
| `require_check` / `route` | task | 校验需求/spec 产物；按项目无页面或自带 UI 设置决定是否跳过原型 |
| `proto_prompt` / `proto` | task / activity | 可选；Agent 托管会话生成/修改原型页面，完成 G2 |
| `proto_check` | task | 校验原型页面与组件清单 |
| `tickets_prompt` / `tickets` | task / activity | Agent 复核 spec 并创建实施票，不写业务代码 |
| `tickets_check` | task | 要求至少一张未完成的实施票 |
| `commit` | activity | 提交主工作区中需求/原型/拆票阶段产生的全部改动，保证后续 worktree 从包含这些证据的 HEAD 创建 |
| `dev_worktree` / `dev_prompt` | activity / task | 准备本需求共享的交付 worktree；渲染开发提示词 |
| `dev` | activity | 一个 Agent 托管会话在同一 worktree 内逐票实施、验证并把票据状态/证据写回 deck |
| `integrate` | activity | 提交并合并共享 worktree，发布到主分支（有 remote 时推送） |
| `dev_check` | task | 合并后要求本需求所有实施票均完成 |
| `quality_prompt` / `quality` | task / activity | Agent 在主工作区做代码/测试/构建质量检查与缺陷修复，完成 G4 |
| `quality_check` | task | 校验票据与工作区产物仍满足交付条件 |
| `build` | activity | `wb_flow_build` 做发布前完整构建 |
| `publish` | activity | `wb_flow_publish` 构建并发布，写入 `releases/<version>.json` |

`publish.success` 的 `releasePath` 作为 flow 终态输出的一部分保留；发布记录本身由既有 WebXUI `main.rs::publish_unified` 写入，不另造一套 release 事实。`route` 仍按 `project.skips_prototype()` 分支；无页面项目跳过 `proto_*`，但不跳过需求、票据、开发、质量、构建和发布。

### 2. 一个阶段一个 durable activity，阶段内不再造 watcher

1. 每个 `agent.managed_turn` activity 对应一个 WorkUnit；首次 Attempt 新建后台受管会话，后续问题/审批/人工门回答都在同一会话续跑。flow 只记录 WorkUnit/Attempt/Request，不再写旧 `execution`、Decision 或 watcher 状态。
2. 每个阶段由 WebXUI `wb_prompt_render` 先渲染阶段提示词，再作为 `vars.task` 传给 Agent 的通用 `managed-turn` 提示词。阶段提示词属于 WebXUI SPK，变量只包含项目/需求/effort 与小对象；Agent 仍只解析自己的 prompt 引用，不开放跨插件 prompt 读取。因此 prompt 版本随插件包固定，升级不会改变已开始的 Run。
3. 开发阶段不试图在一个根 run 里循环启动每票 activity。第一版明确为“一个需求一个开发 WorkUnit”：Agent 在同一共享 worktree 中逐票实现和验证。票级并发、每票独立 WorkUnit 不在本 ADR 范围内；若以后需要，必须先解决 flow 引擎的根图/嵌套 activity 约束，不能偷偷退回 watcher。
4. 阶段完成前由 Agent Worker 等待该阶段的 stage gate 批准（见 §3）。阶段输出后再由只读 `wb_flow_delivery_check` 检查硬产物（spec、原型页面、票据全部完成等），避免“模型自称完成”直接推进。`wb_flow_delivery_check` 不读取旧 execution/Decision/watcher。
5. 所有写操作（worktree、集成、构建、发布）都走 durable activity；读操作（prompt 渲染、策略读取、route、阶段检查）走 task。flow 暂停在 activity 时由 flow 负责恢复，WebXUI 调度线程不再维护自己的重试表。

### 3. 人工门是可持久的 gate Request，不依赖 Decision

1. Agent 插件新增 managed_turn 输入字段 `gate`：
   ```json
   {
     "id": "g1",
     "title": "G1 需求与规格确认",
     "description": "确认需求、spec 与验收范围",
     "approve": "approve",
     "options": [
       {"id": "approve", "label": "确认"},
       {"id": "rework", "label": "要求修改"}
     ]
   }
   ```
   `id` 在同一 WorkUnit 内稳定，`approve` 必须是 `approve`，`options` 恰有 `approve` 与 `rework` 两个 id（label 可自定义）。配置随 WorkUnit 输入固定并写入 Agent 的 `worker_context.managed` 快照。
2. Agent 的模型回合正常结束且没有待答问题/审批时，若本 WorkUnit 的 gate 尚未批准，Worker 不把 activity 标成 completed；它结束当前 Attempt 并上报 `needs_input`，RequestGroup 的 `kind` 与唯一 Request 的 `kind` 都是 `gate`，schema 只允许：
   ```json
   {
     "type": "object",
     "additionalProperties": false,
     "required": ["decision"],
     "properties": {
       "decision": {"type": "string", "enum": ["approve", "rework"]},
       "feedback": {"type": "string", "maxLength": 4000}
     }
   }
   ```
   `approve` 必须是 `approve`，`options` 必须恰有 `approve` 与 `rework` 两个 id（label 可自定义并写入 Request description）；`decision=approve` 表示批准，`decision=rework` 表示返工。`feedback` 随答案保留。RequestGroup 不设 deadline，不参与 Agent 的推荐答案自动回答，不被工具自动审批绕过。
3. 操作员回答后 flow 创建一个新 Attempt，`input` 只有 `{answers: {request_id: ...}}`。Worker 从 `worker_context`/本地映射解析答案：
   - approve：记录该 gate 已批准，给同一会话发一条“已批准，若无需修改请结束并给出摘要”的续跑输入；模型结束回合后 Worker 才允许完成。
   - rework：不修改已提交成果，把 `feedback` 作为新用户消息送入同一 session，要求修改后重新结束回合；Worker 清除批准状态，模型再次结束后重新产生 gate Request。
   - gate 未批准前 Worker 绝不上报 completed；模型跳过任何“询问”也不会绕过人工门。gate 的 pending/approval 状态都随 `worker_context` 跨宿主/插件重启持久化。
4. 该协议需要 plugin-manager 的 Worker finish 允许 `gate` RequestGroup（配套 ADR-0084）。operator 的列表/查询/回答 HTTP、CLI、MCP 与 WebXUI Request 待办已有，不改其语义。
5. 人工门与 Agent 的普通问答/工具审批使用同一个 RequestGroup 机制，但语义独立：问题/审批可以在同一回复内一次提交，gate 只在本轮模型结束且没有其他等待项后打开；gate 的批准/返工不消耗 Attempt 重试预算。

### 4. 开发 worktree 与票级证据

1. 开发 worktree 之前由 `wb_flow_main_commit` 提交主工作区全部改动，避免 spec/ticket/原型只存在于未提交工作树而从 worktree 消失。扩展 `wb_flow_worktree_prepare` / `wb_flow_worktree_integrate` 的可选 `scope`：
   - 缺省 `scope: "tickets"` 保持现有按票语义；
   - `scope: "effort"` 使用本需求共享的 `serial-session` worktree（不再读取项目/工作台串行开关），`ticket_id` 可省略，输出统一的 `worktree_key`/`branch`/`path`。
   该扩展只服务全链路 flow；旧的每票调度删除后，ticket scope 仍留给显式调用方/后续 flow。
2. `dev` 的 Agent 输入 workspace 固定为共享 worktree 的绝对路径。提示词要求所有修改、测试、提交、deck 票据状态更新都只在该 worktree 中进行；`deck_issue_patch` 是票据状态写回的唯一路径，不再经过 `wb_dev_ticket_finish` 的 execution/Decision 路径。
3. `integrate` 提交剩余改动、合并到当前主分支、在有 remote 时推送并清理 worktree。合并后的 `dev_check` 必须看到本需求实施票全部完成；不满足时 run 进入失败，由操作员修复/重试或 flow recovery 处理，不把未完成票当作发布候选。
4. 发布前质量阶段在主工作区进行；任何修复必须在主工作区提交（Agent 自己用 git），`wb_flow_delivery_check stage=quality` 会拒绝仍有未提交文件的工作区，G4 批准后直接使用当前 HEAD 构建和发布。全链路不依赖旧的待发布 `pending.json`、G3 自动门或旧发布任务。

### 5. 入口与 UI

1. 工作台保存新需求的入口给 `wb_requirements_create` 传 `start_flow: true`：同一调用先保存需求，再分配 effort 并启动 `webxui.workbench.delivery`；API 未传该字段时只保存，不隐式产生 flow。显式重试/启动入口是 `wb_delivery_start`，存在 active/parked run 时返回已有 run，不重复启动；被未完成前置需求阻塞或已完成的需求拒绝重新启动。旧的 `wb_requirements_implement` 已在 #283 删除。
2. 需求详情展示新的步骤条：需求与 G1、原型与 G2、拆票、开发与集成、质量与 G4、构建、发布；状态由最新 delivery RunView 的节点状态投影（parked 投影为等待中，route 跳过原型时原型步骤标 skipped）。旧 `FLOW_STEPS` 节点名、旧完成核对/重开开发按钮、旧 Decision 待办区已在 #283 删除。
3. Flow 请求待办（#278）是人工门、Agent 问题、工具审批、recovery 的唯一 UI；gate 按已有通用 schema/recovery 视图展示。`workbench.html?todo=1` 与 Agent 受管会话只读跳转保持；首页是唯一项目入口，待办专用视图关闭回首页并打开对应项目、列表卡片精简按 ADR-0191 收口。
4. 发布页仍可使用现有发布历史/工件查看；全链路成功后的 release 记录通过 `wb_releases_list` 可见。

### 6. 删除清单（不考虑旧 run / 旧数据兼容）

清理票 #283 已按“全新链路真实宿主验收并行执行”的方式完成以下删除（真实宿主验收继续由 #284 跟踪），不以“兼容历史”为由保留。实际删除范围还包含与新链路无消费者的旧待发布 `pending.json`、原型逐页确认/需求级确认、项目级 G1/G2/G4 自动审批开关与 `skip_review`，详见文末 #283 实现事实：

- 删除 `package/workbench-flows/workbench.pipeline.json`、`workbench.complete.json` 及旧 flow 同步、诊断中对应的注册检查；新 flow 只保留 `workbench.delivery.json`。
- 删除旧 `wb_pipeline_start`、`wb_requirements_implement` 的旧实现路径、`wb_requirement_completion_start`、`wb_requirement_reopen_dev`、`wb_requirement_skip_complete`、`wb_completion_check`、`wb_stage_check` 及只服务旧 pipeline/complete flow 的 Rust 函数与测试。
- 删除旧 watcher/Decision/Agent execution 编排：`wb_agent_execution_*`、`wb_decisions_*`、`wb_dev_run`、`wb_dev_ticket_*` 的后台执行路径、`wb_requirement_mode`/`wb_requirement_route` 中仅供旧 pipeline 使用的字段、`workbench/wake.rs`、`workbench/stop.rs` 与旧 `agent.rs` 执行/恢复路径中不再被引用的部分。
- 删除只在旧 pipeline/complete flow/Decision 中使用的 prompt 模板（`requirement-added*`、`spec-complete*`、`spec-review*`、`dev-ticket*` 等中无调用者者）与旧 UI 分支（Decision 列表、旧流程完成核对、旧启动/暂停按钮、旧 stage 控件）。保留项目、需求、附件、deck/票据投影、原型页面操作、编辑器、发布历史、flow 引擎、flow 编辑器/控制台及用户旧 flow/2.0 应用能力。
- 删除前用 `git grep` 证明无生产调用；删除后全量 WebXUI/Agent Rust 测试、UI 测试与 size-lint 通过。任何仍被直接 Agent 聊天或编辑器使用的能力不因“看起来旧”而删除。

本清单是对旧 WebXUI 工作台编排的删除，不是删除用户自己的 flow/2.0 定义、flow 引擎或 DSH 其他插件能力。

## 验证方式

- plugin-manager：`cargo test --offline -- --test-threads=1`，新增 Worker gate Request finish/回答/恢复测试；现有 flow 语义回归。
- Agent：全量 `cargo test --offline --bin agent -- --test-threads=1`；新增 gate 等待、批准、返工、多轮 gate、请求答案校验、重启/中断恢复、未批准不完成、gate 与问题/审批并存测试；prompt pin 与现有 managed worker 测试保持通过。
- WebXUI：全量 `cargo test --offline -- --test-threads=1`；新增 flow 文档结构/绑定检查、开始入口、scope=effort worktree 幂等、delivery_check 各阶段、发布记录关联测试；工作台 UI 与 Request 待办测试。
- 真实宿主：release svcd（含最新 flow 能力）+ Agent/WebXUI SPK，真实登录态/CSRF、真实模型配置；临时项目从创建需求开始，经操作员回答 G1/G2/G4，完成实施、合并、质量检查、构建、发布，核对 Release record、flow Requests、Agent transcript；至少覆盖一次 gate 返工、一个问题等待、宿主重启恢复和取消。
- 旧 flow/2.0 应用流程回归：其他 flow 定义/编辑器/运行能力不受影响。

## 后果与未决

- 第一版只有需求级串行开发 WorkUnit；票级并发、每票独立 worktree/验证与基于 flow 的票级 fan-out 明确后置。
- gate 复用 Agent managed session 的运行中续跑，不增加根 flow 的环；gate 返工期间活动节点保持 started，Flow UI 通过 gate Request 和 node state 展示等待。
- 旧数据不迁移；旧的 run 即使仍存在也不会被新 flow 接管。需要人工取消/忽略，不对其做兼容代码。
- 真实端到端依赖 Agent 模型可用与项目 Node/pnpm/构建工具；基础设施缺口（跨进程资源租约、能力幂等声明、跨插件 prompt 权限）不在本 ADR 中伪装完成。

## 实现事实（#281 Agent stage gate）

- plugin-manager #1194 已把 Worker `needs_input` 的 gate RequestGroup/Request 协议开放并合入 main（`1326e83b`）；flow 侧回答、幂等、重启恢复和过期答案规则继续复用。
- Agent `managed_turn` 新增强制 `gate` 输入，固定 `approve`/`rework` 选项（label 可自定义），配置与 `gate_approved` 写入 `worker_context`；`stage_gate.rs` 负责校验与 Request，`attempt_state.rs` 负责 Attempt 运行状态落盘，`finish.rs` 共享 needs_input/completed 结果构造。
- 模型正常结束且无待答 question/approval 时，未批准 gate 会打开 kind=gate 的 RequestGroup；rework 把 `feedback` 送回同一 session，approve 后仍要等模型结束回合。来自完整 transcript 的中断恢复同样不能越过未批准 gate；本地与 flow 快照 gate 配置不一致时显式 `gate_ref_conflict`。
- 验证：`cargo test --offline --bin agent -- --test-threads=1` 为 **250 passed / 0 failed**；`plugin::managed::` 针对性测试 21 passed，覆盖问题+gate、两轮返工、审批+gate 优先级、无效/缺失答案、gate 冲突、中断恢复后仍等待批准与既有 question/approval 回归。
- `node tools/size-lint.mjs` 仍有 5 项既有失败（`mcp_provider.rs`、`files.rs`、`agent-panel-host.js`、`agent.js` ×2 与 stale whitelist）；`attempt.rs` 生产行从 794 降到 687，不再是超限项，新文件均在预算内。

## 实现事实（#282 WebXUI 全链路 flow）

- 新 flow 定义在 `plugins/webxui/package/workbench-flows/workbench.delivery.json`：25 个节点、25 条边，无环；`flow validate` 通过。阶段为 Agent managed-turn activity（G1/G2/G4 由活动内的强制 gate 请求）加 WebXUI durable activity（worktree、主工作区 checkpoint、集成、构建、发布）。
- 新入口为 `wb_delivery_start`（显式、幂等），`wb_requirements_create start_flow:true` 在工作台保存入口完成同一调用内的启动；内部用 active/parked run 检查避免重复。工作台 UI 的启动/重试按钮改用 `wb_delivery_start`，不再用旧 `wb_requirements_implement`。
- `wb_flow_delivery_check` 已接入：requirement 校验需求存在、deck map 与 spec；prototype 校验页面与组件清单；tickets 校验 spec 与未完成实施票；development 校验票全部完成；quality 另外要求主工作区没有未提交改动。
- 在开发 worktree 之前新增 durable activity `wb_flow_main_commit`，提交需求/原型/拆票阶段在主工作区的全部改动，确保 created worktree 看到 spec 与票据；质量阶段 Agent 修复提交后才能通过 quality check。`wb_flow_worktree_prepare`/`integrate` 支持 `scope=effort`（共享 `<effort>-serial-session` worktree，ticket_id 可省略，复用现有锁/取消）。构建、发布与 `releasePath` 输出使用现有 `wb_flow_build`/`wb_flow_publish` 与发布记录写入。
- 阶段提示词为 `templates/webxui/common/prompts/delivery-{requirement,prototype,tickets,development,quality}.md`；`wb_prompt_render` 能渲染并拒绝残留变量。manifest 与 main CAPABILITIES 的 155 项能力一致；`workbench::CAPABILITIES` 是其经测试的子集（构建/发布等由 main 直接分派）。旧 `wb_requirements_implement` 仍在代码中但新 UI 不调用，按 #283 的删除票清理。
- 验证（worktree `feat/282`）：`cargo test --offline -- --test-threads=1` 全量 **343 passed / 0 failed**；`delivery_*` 新用例 5 passed，`flow_worktree_effort_scope`、`declared_capabilities_match_the_manifest`、`pipeline_start_starts_requirement_once` 通过；`node scripts/workbench-ui-test.mjs` **65 passed**、`workbench-editor-test.mjs` **4 passed**、`workbench-requests-ui-test.mjs` **20 passed**；`node --check workbench.js` 与 manifest/flow JSON 解析通过。编译使用项目内 `target/test-tmp` 作为 TEMP/TMP（系统 TEMP 在本机对测试文件创建拒绝访问）。
- 尚未在 #282 完成：旧 flow/pipeline 定义与旧 UI 控制面/旧 handler 的删除、真实宿主端到端；分别由 #283/#284 跟踪。`wb_requirements_implement` 的持久旧 run 不会被新 flow 接管。

## 实现事实（#283 工作台全链路 UI 与旧编排删除）

- 工作台需求状态不再由 deck spec 关闭或旧 execution 派生，而是以该需求最近一条 `webxui.workbench.delivery` run 为唯一事实源：`pending`（未启动）、`blocked`、`queued`、`running`、`waiting`（run parked）、`paused`、`stopped_failed`（run failed/cancelled 并带 `flow_error`）、`completed`（run succeeded）。详情步骤条按节点状态投影 7 步（需求与 G1、原型与 G2、拆票、开发与集成、质量与 G4、构建、发布）；`parked` 是等待中，`route.out.next=spec` 时原型步骤为 skipped。
- 工作台 UI 移除旧 Decision 列表/旧完成核对/旧启动暂停按钮/旧 stage 控件与 triage/逐票实施入口；待办抽屉只剩 Flow 请求（`data-request-filter`），新步骤条、状态文案和 `wb_delivery_start`/`wb_requirement_run_action` 已接到新语义。需求详情/列表的启动按钮与 `wb_requirements_create start_flow:true` 一致；运行中、阻塞、已完成不可重复启动。
- 旧编排删除：`package/workbench-flows/workbench.pipeline.json`、`workbench.complete.json`；旧 `requirement-*`/`spec-*`/`dev-ticket*`/`triage-ticket` 提示词；`workbench/{agent,artifacts,decisions,dev,progress,stop,wake,prototype}.rs` 的旧执行/watcher/Decision/待发布/原型确认逻辑；旧能力 `wb_requirements_implement`、`wb_completion_check`、`wb_decisions_*`、`wb_progress_get`、`wb_requirement_mode`、`wb_pipeline_start`、`wb_agent_execution_*`/`wb_agent_approval_check`/`wb_agent_approve`/`wb_agent_apply_decision`/`wb_agent_interaction_check`、`wb_requirement_completion_start`、`wb_requirement_skip_complete`、`wb_requirement_reopen_dev`、`wb_dev_*`、`wb_work_item_implement`、`wb_work_item_triage`、`wb_artifact*`、`wb_prototype_page_confirm`、`wb_prototype_source_status` 及其 manifest/main/CAPABILITIES/UI 引用。
- 旧待发布（`releases/pending.json`、`wb_release_prepare` 的 `pending_release` 自动记录、`pending_id` 物化源码与失败/重试状态）删除；手动发布仍走 `publish_workspace` 异步任务并写发布历史，flow 发布走 `wb_flow_publish` 同步闭环。原型逐页确认/需求 G2 快照与 `.workbench/prototype-confirmations` 不再生成；原型页面保留 `wb_prototype_pages_list`/`wb_prototype_page_save`/`wb_prototype_page_delete` 与页面归属同步。
- 项目设置只保留 `headless`/`self_hosted_ui`/`fast_mode`；`skip_review` 与新链路无消费者，已移除。项目级 `auto_approval` 升到 version 2：只保留 `questions.stages`（值改为 `requirement`/`prototype`/`tickets`/`development`/`quality`）与 `tools.auto_approve`，G1/G2/G4 作为强制 gate 不再提供自动审批开关。读取已有 version 1 记录时按 v2 迁移：丢弃 `gates`，保留 `questions`/`tools`，`spec`→`tickets`、`complete`→`quality` 并去重；新保存仍只接受 version 2（拒绝 `gates` 与旧阶段名）。`workbench.max_model_steps` 随旧 pipeline 退役，但旧配置中的该键被忽略（不再报错，保留 `serial_development`）；`--check-config` 对其余非法键/类型继续拒绝。WebXUI Agent 预设的 16 个热路径工具改为 Deck 四件套 + `publish_workspace`、`svelte_build`、`svelte_file_read/write/delete/files_list`、`svelte_page_rename`、`svelte_page_screenshot`、`wb_project_get`、`wb_prototype_pages_list`、`wb_requirements_get`、`wb_tickets_list`。（#288/ADR-0193 修订：顶层改为 5 个 Deck（加入 `deck_issue_get`）与 11 个 WebXUI，移除 `publish_workspace`，总数仍 16。）
- 生命周期变化：`wb_project_delete` 只删除工作台项目登记，不再联动清理 Agent 会话、Agent 项目登记或旧 execution 记录；工作区文件、deck 历史、Agent 会话与 flow run 都保留（需要停止的 flow 由操作者在需求详情取消）。release 详情不再渲染已无生产写入者的 `commits` 历史字段与对应折叠样式。
- 测试：WebXUI Rust `cargo test --offline -- --test-threads=1` **199 passed / 0 failed**；`node scripts/workbench-ui-test.mjs` **48 passed**、`workbench-editor-test.mjs` **4 passed**、`workbench-requests-ui-test.mjs` **20 passed**；manifest/main 能力集一致（115 项），旧测试模块与旧用例随旧实现删除，保留并补充项目/需求状态派生、附件、编辑器、发布、flow 领域动作、票据投影、Flow Request UI 与 delivery 提示词测试。
- Agent 验证：`cargo test --offline --bin agent -- --test-threads=1` 在 96c7042 上 **250 passed / 0 failed**；`node plugins/agent/tests/produced-files.test.mjs` passed。复核阶段没有 Agent 代码改动；复跑时观察到既有提问用例对冷启动时序敏感（`interaction_questions_are_pending_by_session_and_answer_via_chat` 与 `question_events_are_not_published_without_host_bridge` 偶发 5s 等待超时），隔离重跑均通过，与 #283 改动无关，记录为既有不稳定。plugin-tools 验证：`cargo test --offline -- --test-threads=1` 的 lib **48 passed**、integration **35 passed**；两个 Cargo 集成用例（`quickjs_frontend_builds_a_standard_project_into_the_spk_stage`、`quickjs_headless_standard_project_builds_without_frontend_or_pnpm`）在此嵌套 worktree 环境中因 Cargo workspace 归属/系统临时目录权限失败，把临时目录放到非 Cargo workspace 祖先的临时根并临时移走 worktree 与主仓 `Cargo.toml` 后各自单独运行各 **1 passed**（测试脚本本身未改）。flow 校验：`flow validate package/workbench-flows/workbench.delivery.json` → `ok`。
- size-lint：`node tools/size-lint.mjs` **FAILED (5 violation(s))**，均为基线既有项，非本票引入：`core/src/tools/mcp_provider.rs` production 702 > 700；`package/payload/web/agent-panel-host.js` production 875 > 700；`package/payload/web/agent.js` production 9806 > 700 且 total 9806 > 1200；`src/plugin/files.rs` production 776 > 700；另有 stale whitelist entry `webxui/client/chat-controller.mjs`。本票未新增超限文件，也未通过改白名单掩盖。
- 浏览器冒烟：`plugins/webxui/scripts/workbench-smoke.mjs` 已改为项目页入口 → 创建复杂项目 → 保存需求自动启动 delivery flow → 检查 RunView 7 步与取消确认 → simple 升级确认，并移除旧 Decision 断言；本环境没有真实宿主 `PLUGIN_URL`，未执行，真实宿主验收继续由 #284 跟踪。

## 修复事实（#285：新项目启动 delivery flow 前登记 Agent 项目）

- 真实现场（2027-01-02，本机 svcd 0.2.20 / Agent 0.41.153 / WebXUI 0.3.211）：新复杂项目 `DeckCraft`（`proj-c3013f809f1d`）保存第一条需求后，flow run `run-1798831779492-0` 在 `require` 节点进入 recovery Request；Attempt 错误为 `managed_project_required — workspace 不在任何已登记项目内：\\?\D:\learn\harmess_workspace\plugins\plugins\DeckCraft`。Agent `projects.json` 没有 DeckCraft，模型回合与 G1 尚未开始。
- 原因：ADR-0187 的 `managed_turn` 要求 workspace 位于已登记 Agent 项目根内（`.worktrees/<key>` 子目录会自动匹配主项目）。旧 `workbench/agent.rs` 在创建 Agent 会话前调用 `agent.project_open {path}`；#283 删除旧模块后，新 `delivery::start` 漏掉等价登记。
- 决策：`delivery::start` 在确认没有活跃 run 后、分配 effort 与 `start_run` 之前，用项目主工作区幂等调用 `agent.project_open {path}`；响应必须包含 `project.name`。登记失败则返回可读错误且不启动 flow，`wb_requirements_create start_flow=true` 将错误落在 `flow_start_error`，已保存的需求保持可重试。Agent `managed_project_required` 契约与 flow JSON 节点顺序不变。
- 测试：WebXUI Rust `cargo test --offline -- --test-threads=1` **201 passed / 0 failed**；用例覆盖 `delivery::start` 启动前用主工作区调用 `agent.project_open`、已有活跃 run 时只返回且不重复登记、project_open 失败或响应缺少 `project.name` 时不启动 flow（直接启动返回错误；保存需求时落 `flow_start_error` 且需求保留），以及解除登记故障后重试可启动 run。既有需求状态/自动启动/阶段检查测试使用支持 `project_open` 的假 Agent 通过。真实宿主恢复验证见 #285。
- 真实宿主恢复（2027-01-02，部署 merge `eaf99e2` 的 WebXUI 0.3.211；宿主 svcd 0.2.20 / Agent 0.41.153）：调用 `agent.project_open` 登记 DeckCraft（返回 `existing=false, name=DeckCraft`）后，对原 recovery Request 提交 `retry`（submission `fix285-retry-1`）；run `run-1798831779492-0` 的 `require` 启动 Attempt 2 `att-wu-run-1798831779492-0:require:1:2`，创建受管会话 `session-1798832404321888700` 并实际开始模型回合，原 `managed_project_required` recovery 已 resolved。随后该回合因模型请求 `exec` 打开正常的工具审批 Request（`att-wu-run-1798831779492-0:require:1:2-a1`），由操作员审批，不属于本次登记缺陷。

## 后续修订（#305：删除项目时移除 Agent 项目登记）

- ADR-0209 调整上文“wb_project_delete 不再联动清理 Agent 项目登记”的表述：删除复杂项目登记后，按规范化工作区路径匹配 Agent 已登记项目并调用 `agent.project_delete {name, delete_scratch:false}`，响应 `agent_cleanup`；不删除 Agent 会话、`.scratch`、工作区文件、deck 历史与 flow run。Agent 不可用或清理失败不阻塞 WebXUI 项目登记删除并写入 `errors`。简单项目仍不触发 Agent 清理。

## 后续修订（#308：删除会话并增加活跃流程保护）

- ADR-0212 进一步修订：删除复杂项目前若存在匹配的 Agent 运行中会话/子代理或活跃 delivery/bugfix flow，则拒绝删除并保留项目；否则按项目根与 `.worktrees` 子树删除对应 Agent 会话，再移除 Agent 项目登记。`.scratch`、工作区文件、deck 历史与 flow run 仍保留；简单项目不触发清理。
