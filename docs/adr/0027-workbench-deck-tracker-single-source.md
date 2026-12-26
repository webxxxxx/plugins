# 工作台以 deck tracker 为唯一 tracker 事实源

## Status

Accepted（2026-12-26；部分取代 [ADR-0026](0026-workbench-matt-process-and-concurrent-dev.md) 中“工作台自有 tracker、禁止 deck_*”的部分）。

## Context

工作台此前自己保存 `.scratch/<slug>/artifacts/spec.json` 与 `tickets.json`，而 agent 侧已经有 deck tracker（`.scratch/<effort>/spec.md`、`map.md`、`issues/*.md`）和 agent UI 的「任务面板」。两套 tracker 会产生以下问题：

- wayfinder/grill 的 map、决策票、spec、实施票和阻塞关系在 deck 中，而 workbench 的 G1、开发调度、进度与票据列表读另一套 JSON；
- 同一张票的状态、评论、阻塞边要写两次，agent UI 任务面板与工作台可能不一致；
- 禁止 `deck_*` 只是提示词约束，并没有让模型真正按 wayfinder 的 tracker 语义工作。

用户确认：**deck 是唯一 tracker 事实源；工作台直接把 tracker 数据映射过来；不做历史数据迁移；requirement 原文仍留在工作台 artifact；待办角标只统计工作台自己的 pending Decision。**

## Decision

### 1. 唯一事实源与映射

- 复杂项目的工作区即 deck 的 workspace，effort 固定为项目 slug（`.scratch/<project.slug>/`）。
- deck 的 `spec.md`、`map.md`、`issues/*.md` 是唯一 tracker 数据；工作台不再读写 `artifacts/spec.json`、`tickets.json`。
- 映射规则：
  - `map.md` 与 `wayfinder:*` map-ticket → 需求视图的探索地图/决策票；**不**进入开发实施票列表。
  - `spec.md` → 需求规格；`wb_artifact_get kind=spec` 映射为 deck spec 文本，`wb_artifact_put kind=spec` 明确拒绝。
  - effort 下非 wayfinder 的 issue（典型为 `part_of=<effort>/spec` 的 spec-ticket）→ 工作台实施票；ticket id = deck issue key（number 字符串，如 `1`、`2`）。
  - `blockedByIds`/`blockedBy` → `blocked_by`；`ready` 直接按阻塞方 issue 是否仍 open 计算。
  - deck issue 状态映射：isOpen=false（closed/resolved/done）→ `done`；`claimed`/`doing`/in-progress → `doing`；`blocked` → `blocked`；其余 open → `todo`。
- 工作台通过宿主桥调用 **deck 能力**完成读写：`snapshot`、`issue_get`、`issue_update`、`issue_patch`（不复制 Markdown 解析/写入逻辑，本地与远端 tracker 后端都走同一路径）。
- `wb_tickets_set`、`wb_ticket_update` 与本地 `tickets.json` 读写从能力面移除；不做历史迁移，旧文件即使存在也不被读取。

### 2. 工作台能力变化

- `wb_requirement_mode`：只在 deck 中判断初始/新增——没有 spec 且没有实施票为初始（wayfinder）；已有 spec 或实施票为后续（AI 选 wayfinder/grill-with-docs）。返回 `effort` 供提示词渲染。
- `wb_tickets_list` / `wb_dev_next_ticket` / `wb_dev_run`：从 deck 映射实施票；未解锁票不启动；一票一会话仍按 `dev:<ticket key>` 幂等。
- `wb_dev_ticket_start`：写 deck status `claimed`（并提交工作区），再返回 `/implement` 提示。
- `wb_dev_ticket_complete`：校验 doing、verification 和工作区干净后，通过 deck `issue_patch` 关闭 issue（closed；映射为 `done`）并写入验证 comment，再提交；返回的 progress 从 deck 重新计算。
- `wb_dev_ticket_fail`：deck issue 标 `blocked` 并写失败原因 comment，保留工作台 `agent.failure` Decision。
- `wb_stage_check`：requirement 检查工作台 requirement artifact + deck spec + deck 实施票；development 要求 deck 实施票全部完成。
- `wb_progress_get`：规格/票据从 deck 映射；其余工件、Decision、发布元数据仍来自工作台。
- 新增 `wb_tracker_snapshot` 只读能力，返回映射后的 spec/map/实施票/地图票，供工作台 UI 与测试使用。
- requirement 原文仍保存在工作台 `requirement` artifact；待办角标仍只统计工作台 pending Decision（G1/G2/G4、agent 审批/提问、失败处理）。deck 的开放票在开发 tab 与 agent UI 任务面板中展示，不计入该角标。

### 3. 提示词与 agent UI

- 删除需求提示词中“不要使用 deck_*”与“工作台 tracker 代替 deck”的口径；需求阶段明确调用 `deck_context`、`deck_issue_create`、`deck_map_plan_create`、`deck_issue_patch` 等 deck 工具，effort 固定为渲染变量 `{{effort}}`，实施票写到 `<effort>/spec` 之下。
- requirement 提示词只写工作台 `kind=requirement` 原文/摘要；spec 与票据全部由 deck 工具维护。
- dev-ticket 提示词仍通过 `wb_dev_*` 操作票据，工作台代写 deck；明确告诉 agent 不要自己调用 `deck_issue_patch` 改票状态。
- agent UI 的 deck「任务面板」（`deck` 插件 composer panel）读同一工作区同一 effort，因此 spec、实施票、阻塞、评论和状态自动与工作台一致，不需要同步任务或额外 agent UI 页面。

### 4. 其他

- `wb_diagnostics` 对复杂项目增加 `deck_tracker` required 检查（调用 deck `snapshot`）。
- ADR-0026 中“需求阶段用工作台 API 代替 issue tracker / 不要使用 deck_*”的两段被本 ADR 取代；matt 技能路由、合并提问 Decision、并发一票一会话和提示词集中管理仍按 ADR-0026 执行。

## Verification

- webxui：`cargo test` 全部 176 项通过（workbench 31 项）；workbench 测试用 `FakeTracker` 模拟 deck snapshot/update/patch，覆盖 spec/实施票/map-ticket 映射、blocked_by/ready、`wb_artifact_put kind=spec` 拒绝、requirement 初始/新增判定、stage_check/progress、dev start/complete/fail 写回 deck、并发开发调度与一组会话标题；后续 0.3.98 还覆盖移除 `max_sessions` 后多票派发及 agent 并发拒绝时停止本轮派发。`flow` JSON 经宿主 `flow_def_put` 接受（`wb_flows_register` upsert revision `e5f9fce7…`）。
- 真实宿主：本机部署 webxui 0.3.97；创建临时 complex 工作区，经 deck `issue_create` 建 spec 与 spec-ticket，验证：
  - `wb_tracker_snapshot` 映射得到 spec、实施票 id `1`、ready=true；`wb_requirement_mode` 返回 `ai_choice`、effort=项目 slug；
  - `wb_stage_check requirement` 通过，`wb_diagnostics` 的 `deck_tracker` required 检查通过；
  - `wb_dev_ticket_fail` 把 deck issue 写成 `status=blocked` 并追加失败 comment，工作台票据映射为 blocked；
  - 把票置为 claimed 并提交后，`wb_dev_ticket_complete` 关闭 deck issue（`status=closed`，映射 done，评论数增加）、progress done=1、`wb_stage_check development` 通过。
  - agent UI 的 deck「任务面板」读取同一 workspace/effort 的 deck snapshot（面板扩展已注册，本次未另开浏览器会话；数据一致性由 deck snapshot 验证）。临时项目/registry/agent project/临时目录已清理。
  - agent 0.41.130 拆分会话限制后，真实宿主再验 `wb_dev_ticket_start`：成功创建 agent 会话、deck issue 变为 `claimed`，并清理了会话/执行记录/项目登记；同时 `agent.status` 返回 `max_concurrent_sessions=4`、`max_loaded_sessions=0`。
- 旧 `spec.json`/`tickets.json` 不参与读取，不做迁移。

## Known limits

- 工作台依赖 deck 插件；deck 不可用时 `wb_diagnostics` 报 `deck_tracker` 缺失，需求阶段/开发票据相关能力明确失败（不会静默回退旧 JSON）。
- spec 已不是工作台 artifact，因此现有 artifact stale 传播图只覆盖 requirement/prototype/dev/release；deck spec 的直接修改不会自动触发 workbench stale 标记，后续可基于 deck snapshot 的 spec 内容 hash 补。
- 工作台只映射 deck 的 spec/map/实施票与状态；G1/G2/G4、agent 审批/提问、失败处理仍是工作台 Decision，不写进 deck tracker。
- 工作台写入 deck 后会在工作区做一次 commit（开始/完成/失败），以保证代码变更集干净；deck 自己在需求阶段写入的 tracker 文件由后续 Decision/阶段操作提交或由用户提交。
- 不做历史数据迁移：旧项目的 `tickets.json`/`spec.json` 即使存在也不读取；需要保留的旧项目应重新用 deck 建 spec/票。
