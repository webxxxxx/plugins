# WebXUI workbench 领域基础与能力面

## Status

Accepted（2026-12-26，主线票 07）。**tracker 存储部分被 [ADR-0027](0027-workbench-deck-tracker-single-source.md) 取代**：不再使用 `.scratch/<slug>/tickets.json`（及 spec.json）作为事实源；spec/map/实施票来自 deck tracker 映射，`wb_tickets_set`/`wb_ticket_update` 已移除；`wb_artifact_put kind=spec` 被拒绝。其余项目/工作区/Revision/Decision/编辑器/发布领域不变。

## Context

交付工作台落在顶层 `webxui` 插件内部（不新开仓库/插件），需要在现有 WebXUI 页面/表/发布能力旁新增交付领域能力。约束：

- 工作区文件 + git revision 是唯一事实源；插件 data 只放可重建索引/任务记录。
- simple 项目保持现有 WebXUI 用法，不进流水线；complex 项目有需求/规格/票据/Decision/原型/开发/发布工件；simple 可升级 complex，不降级。
- flow 编排全部在 flow（票 11）；工作台只做领域能力与 UI 事件来源。
- 后台自动处理用 S2 `BackgroundRuntime`（页面关闭仍运行、幂等、持久化）。
- 插件自有 flow 的权限/归属由 S1（ADR-0075）保证；工作台只负责启动幂等注册/升级/清理。

## Decision

1. **模块与能力**：`webxui` 插件新增 `workbench` 模块（`src/workbench/{mod,store,artifacts,decisions,progress,flows,tasks}.rs`），manifest 暴露 25 个 `wb_*` 能力（项目/修订/工件/Decision/票据/进度/flow 注册清理/后台任务）。
2. **项目与工作区布局**：
   - 工作区必须是具体的项目目录：拒绝磁盘/文件系统根目录，以及 WebXUI 插件数据目录本身、其上级目录和子目录；`wb_project_create`、`wb_project_upgrade` 在写任何文件前校验，`commit` 对根目录再兜底。否则内容哈希与尽力 `git add -A` 会扫描整块盘或把插件 data（含配置与会话）卷进版本库，长到超过宿主 30 秒能力等待并堵住该插件的其他能力调用。
   - 项目登记在插件 data `<data>/workbench/projects.json`（可重建索引：id、workspace 绝对路径、title、kind、slug、时间）；工作区路径规范化（Windows 去掉 canonicalize 的 `\\?\` 前缀用于登记/比较）。
   - 工作区根：`<workspace>/webxui/current.json`（WebXUI 项目文件骨架）；complex 额外 `<workspace>/.workbench/project.json`、`.workbench/revision.json`、`.workbench/index.json`、`.scratch/<slug>/artifacts/<kind>.json`、`.scratch/<slug>/tickets.json`、`.scratch/<slug>/decisions/<id>.json`。simple 只有登记 + WebXUI 文件骨架，不创建 `.scratch`；`wb_project_upgrade` 只补建 complex 结构，不删已有文件；complex 不提供降级能力。
3. **修订与变更集**：
   - 每次写工作区（工件/票据/Decision、项目升级）后自动一次变更集：内容哈希（FNV-1a，按路径排序，忽略 `.git`/`target`/`node_modules`/`.workbench/revision.json`/`index.json`）+ 递增 seq 生成 `r<seq>-<hash>`；尽力 `git add -A && git commit`（工作区无 repo 时尝试 init + 本地 user 配置；git 不可用则 `git:null`，不阻断域能力）。
   - 写能力接受可选 `base_revision`；与当前不一致返回 `stale_revision`（旧 UI/旧流程提交不覆盖外部修改）；`wb_revision_get/check` 读/比较。
4. **工件与票据**：
   - 工件以 `(project_id, kind)` 存 JSON（`content` 可为 Markdown 字符串/对象），`wb_artifact_put/get/list`；每次写回生成修订。
   - 票据 `wb_tickets_set/list/update`：id 唯一、阻塞边必须指向存在票据、禁止自阻塞与环；状态 `todo/doing/blocked/done`；`doing/done` 要求阻塞项均 `done`；列表推导 `ready`（todo 且阻塞全 done）。
5. **Decision 一等工件**：
   - 字段：问题、选项（id/label/description）、允许自由文本、AI 推荐、resolver `{kind: human|rule|ai|capability, auto}`、来源、关联 `{run_id, wait_id, node, stage, gate, ticket_id, session_id, work_item, revision}`、状态、answer、resolution、revision、history、时间、可选 deadline。
   - `wb_decisions_open`：带 `run_id+wait_id` 时按二者幂等 upsert（已存在直接返回，不覆盖/不重开）；否则生成唯一 id（FNV）；每次真正新建写文件并生成工作区修订。
   - 状态机 `pending → resolved | cancelled`；`wb_decisions_resolve` 只允许 pending，选项匹配 id 或 label，自由文本遵守 `allow_free_text`，写 `answer {value,label?,free_text?}` 与 `resolution {source, rationale, at_ms}`；重开 `wb_decisions_reopen` 生成新 decision revision 回 pending、保留历史；`wb_decisions_cancel` 只取消 pending。
6. **进度/门**：`wb_progress_get` 从工件存在性、Decision 计数、票据计数、`releases/*.json` 推导四阶段与 G1–G4，不落库事实；阶段顺序 requirement（需求+规格+票据）→ prototype → development（dev 工件或票据全 done）→ release（release 工件或发布元数据）。
7. **flow 注册/清理**：`FlowHost` trait（生产实现走 `svcd.flow_def/flow_def_put/flow_def_delete`，测试用假宿主）；`wb_flows_register` 对每个 `{id, definition, revision?}` 幂等同步：已存在且内容一致 → `unchanged`，否则带现有 revision CAS `upserted`；`wb_flows_cleanup` 删除自有 flow（宿主清理 run）；插件 main 启动时尝试同步 `package/flows/*.json`（目录不存在为空操作，失败只记日志）。
8. **后台任务**：`Workbench` 持有 `BackgroundRuntime`（S2）；`wb_reindex` 以项目 id 为 idempotency key 提交索引重建任务，立即返回 `{accepted:true, task_id, state}`；`wb_tasks_list/get/cancel` 读/取消；任务写 `.workbench/index.json`（派生文件、不进内容哈希）。
9. **插件接线**：`Webui` 增加 `workbench` 字段；`call` 中 `wb_*` 经 `workbench::call` 分派，flow 宿主为 `PeerFlowHost`；测试构造用 `Workbench::for_tests`（无宿主 peer 也能跑域与假宿主测试）。

## 兼容性

- 现有 WebXUI 能力与 simple 项目路径不变；新增能力只在 manifest/CAPABILITIES 追加。
- 工作区文件格式为新增 `.workbench/` 与 `.scratch/<slug>/`；删除插件 data 只丢项目登记，工作区源文件仍在。
- git 不可用/非 git 环境仍可用内容哈希修订，只是 `git:null`。

## 验证

- `src/workbench/tests.rs` 8 项测试（临时目录真实文件系统 + 假 FlowHost + 真实 BackgroundRuntime）：complex 创建/复用/列表、工件修订与 stale 拒绝、票据阻塞/环/进度推导、Decision 幂等 open/resolve/reopen/cancel/自由文本规则、simple→complex 升级、flow 幂等同步/目录同步/清理、后台 reindex 接受/幂等/完成/取消/列表、workspace 修订与 git 尽力而为。
- webxui 全量 `cargo test`：**149 passed**（原 141 + 8）。

## 已知限制（后续主线票处理）

- flow 卸载/停用的宿主自动回调清理尚未接入（当前通过 `wb_flows_cleanup` 能力显式清理；宿主卸载钩子属后续）。
- Decision 的自动 resolver 执行（rule/AI/capability 自动定案并回写 flow）、审批轮询、flow 编排、UI、编辑器绑定、开发/发布均为后续票；本票只落领域与能力面。
- 项目索引 `projects.json` 依赖创建时写入；从工作区扫描重建索引的启动对账尚未实现。
- 票据/Decision/工件 JSON 是当前 v1 约定；若后续 UI 需要 Markdown 工件，可在不改事实源原则下投影/迁移。
- git 提交失败不重试不阻断；复杂工作区的大文件（>8MB 预算外）不进内容哈希。
- 每次修订仍会对整个工作区做内容哈希并尽力 `git add -A`；请把工作区指向项目目录，不要指向包含大量无关文件的上层目录。这个同步扫描可能超过宿主 30 秒的能力等待，期间该插件的其他能力会排队。
