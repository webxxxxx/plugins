# ADR-0184：WebXUI 专属 Agent 预设、缺陷分诊与问题事件闭环

- 状态：Accepted（2027-01-01）
- 关联 issue：#269
- 关联 ADR：ADR-0119（Deck 常驻工具）、ADR-0179（项目设置）、ADR-0182（质量检查与极速模式）、ADR-0183（串行门禁实时状态）
- 关联代码：`plugins/agent/src/plugin/{mod.rs,runtime.rs,session_profile.rs,session_addressing.rs,sessions.rs,session_ops.rs,state.rs,presets.rs,host_tools.rs}`、`plugins/agent/package/manifest.json`、`plugins/webxui/src/workbench/{agent.rs,dev.rs,host_events.rs,mod.rs}`、`plugins/webxui/package/{manifest.json,payload/web/workbench*.{js,mjs,html}}`、`plugins/webxui/src/workbench/tests*`、`templates/webxui/common/prompts/triage-ticket.md`。

## 背景与事实

1. **手动实施的 Agent 问题事件没有执行 watcher**
   - 用户点击票据“实施”后，Workbench 通过 `wb_work_item_implement` 启动 Agent 会话；成功派发后只调用 `workbench.notify_wake()`，没有为该 execution 启动 `workbench.approval-watch`。
   - 现场 GridCraft 票据 #11 的 Agent 发出 `agent.question.requested` 后，Workbench 在同秒创建 `dec-b270ed277fcb`；由于项目问题自动审批开启了 `development` 阶段且 Agent 推荐了选项 A，Decision 直接变为 `resolved`。但该 execution 没有 watcher，自动答案没有回写 Agent；Agent 面板继续等待，用户随后手动填了自由文本，Agent 才继续。Decision 仍记录推荐 A，`interaction_audit` 为空，审计与实际回答不一致。
   - 恢复/启动扫描只在插件启动时对 open execution 补 watcher；host 事件处理只创建/检查 Decision。手动实施后没有事件驱动的 watcher 兜底。

2. **缺陷票有 `needs-triage` 标签，但实现入口不检查**
   - `wb_work_item_create(kind=bug)` 创建 Deck bug，默认带 `needs-triage` + `bug` 标签；`wb_work_item_implement` 与“实施”按钮只检查 `status=todo` 与 `ready`，不检查 triage 标签。
   - 现场缺陷 #11（混合了 UI 入口修复与七牛上传凭据）因此直接进入实现，Agent 做了一部分实现后才停下来问凭据/范围问题。缺少“实施前分诊”阶段。

3. **WebXUI 工具仍在搜索面，Agent 顶层工具上限已用满**
   - Agent 内置 coding 预设顶层宿主工具为 12 个（`svcd.services` + 11 个 Deck 工具）；`HOST_RESIDENT_TOOL_LIMIT=16`。WebXUI 共 145 个 capability，绝大多数走 `tools_search`/`tools_call`。
   - WebXUI 提示词实际直接引用的工具（去掉前端/后端模板非工具字样）：
     - Deck：`deck_context`、`deck_issue_list`、`deck_issue_create`、`deck_issue_patch`、`deck_map_link`、`deck_map_snapshot`（6）。
     - WebXUI：`webxui.publish_workspace`、`webxui.svelte_build`、`webxui.svelte_file_read`、`webxui.svelte_file_write`、`webxui.svelte_files_list`、`webxui.wb_dev_ticket_fail`、`webxui.wb_dev_ticket_finish`、`webxui.wb_project_get`、`webxui.wb_project_resources`、`webxui.wb_prototype_pages_list`、`webxui.wb_prototype_source_status`、`webxui.wb_requirements_get`、`webxui.wb_tickets_list`（13）。
   - 19 个超过现有 16 上限；全部 145 个 top-level 会造成固定前缀和 schema 膨胀。Agent 当前全局预设是 `standard`，WebXUI 会话没有自己的 preset，故无法稳定获得顶层工具。

## 决策

1. **事件驱动确保手动实施的 approval-watch**
   - 在 `host_events` 处理 `agent.approval.requested` / `agent.question.requested` 后，按 session 找到当前 execution 并确保已有 `workbench.approval-watch`；使用 `watch:{execution_id}` 幂等键，避免重复任务。
   - 不改为每次 `wb_work_item_implement` 立即无条件长驻 watcher；只在真正出现审批/问题时启动，减少空闲任务。host 事件丢失时仍保留启动恢复/待办刷新补查。
   - 扩展 question Decision 对账：当 `agent.question.resolved` 后 transcript 中已有手工 `interaction_responses`，不仅处理 pending/cancelled 旧 Decision，也处理“已 resolved 但 resolution.source=ai 且答案与 transcript 手工回答不同”的记录；重开并以 human source/`在 agent 界面直接回答（覆盖自动审批）`写入实际答案和 history。

2. **缺陷票实施前分诊门禁与自动续跑**
   - 后端 `wb_work_item_implement` 对 `kind=bug` 且仍有 `needs-triage` 标签的票据拒绝直接实施，返回“缺陷票需要先分诊”；简单票/规格票不受影响。UI 对有该标签的 bug 显示“分诊”操作，后端同样校验，不能只靠前端。
   - 新增 `wb_work_item_triage`：只接受 complex 项目的 todo+ready bug 且带 `needs-triage`；创建 `stage=triage` 的后台 Agent execution（工作区为项目主工作区，不建开发 worktree），通过 WebXUI 专属 Agent 预设派发分诊提示。triage execution 不修改票据 doing、不占用开发串行车道。
   - 分诊提示要求：只读分析 bug 的复现/影响/预期/依赖/凭据/是否拆分；不得改代码、不得改 spec/requirement。信息不足或需要用户决定时输出 `question` 围栏并结束，不标 ready；确认可独立实施时调用 `deck_issue_patch`（WebXUI 预设顶层工具）移除 `needs-triage`、添加 `ready-for-agent` 并写分诊 comment，然后结束。
   - `wb_work_item_triage` 启动 `workbench.triage-followup` 幂等后台任务（键 `triage-followup:{project}:{effort}:{ticket}:{triage_execution}`）：等待 triage execution 的 Agent 实时会话变为 Idle；若票据标签已变为 ready 且在实现前无未回答交互，自动调用同一内部实现入口启动开发；若 triage Agent 在没有 ready 标签的情况下空闲/结束，则任务记为未通过并保留 `needs-triage`，等待用户重新分诊。
   - 自动续跑期间 `wb_work_item_implement` 对同一票据拒绝重复点击（检测 running 的 triage followup 任务）；真正开始开发后由正常串行门禁和 execution 幂等键兜底，最多一张开发票/一个开发 execution。triage 阶段不在项目自动审批的 `questions.stages` 合法值内，因此分诊问题不会被推荐答案自动放行；由 question 事件 + watcher 进入待办并回写人工回答。

3. **Agent 增加内置 `webxui` 预设，支持按会话传 preset**
   - Agent 新增内置 preset id `webxui`，名称“WebXUI 开发”；复用编码工具集（`read_file`/`write_file`/`edit_file`/`grep`/`glob`/`exec`/`batch`/`session_note`/`subagent`/`jobs`），`auto_approve=None`（沿用项目/会话策略），`tool_groups=[]`，`host_tools=None`；顶层宿主工具固定 16 个：
     - Deck（4）：`deck_context`、`deck_issue_list`、`deck_issue_create`、`deck_issue_patch`；
     - WebXUI（12）：`webxui.publish_workspace`、`webxui.svelte_build`、`webxui.svelte_file_read`、`webxui.svelte_file_write`、`webxui.svelte_files_list`、`webxui.wb_dev_ticket_fail`、`webxui.wb_dev_ticket_finish`、`webxui.wb_project_get`、`webxui.wb_prototype_pages_list`、`webxui.wb_prototype_source_status`、`webxui.wb_requirements_get`、`webxui.wb_tickets_list`。
     - 长尾/低频工具（`wb_project_resources`、`wb_work_item_*`、`deck_map_link`、`deck_map_snapshot`、`deck_issue_get`、`deck_issue_report`、`deck_work_route` 等）继续 `tools_search`/`tools_call`；不改变 16 项上限，也不把 145 个 WebXUI capability 全塞进顶层。
   - `agent.session_new` 接受可选 `preset`（仅 `active=false` 的后台会话；WebXUI 创建会话时传 `"webxui"`）。Agent 按该 preset 构建独立 Core 打开会话；不切换全局 active preset。SessionOverride 持久化 `tool_profile`，显式恢复/切换/聊天续接时按该 profile 构建 Core；全局新会话仍用 active preset。
   - WebXUI `agent.rs::execution_open` 的 `session_new` 参数固定加 `"preset":"webxui"`；所有 WebXUI 启动阶段（需求/原型/规格/开发/triage）的 Agent 会话统一使用它。preset 可在 Agent UI 查看/自定义；用户改了 webxui 预设后，新 WebXUI 会话按其定义构建。

## 取舍与边界

- 分诊在 `workspace_write` 会话中运行但没有独立只读权限；只读约束由分诊提示词和“不得改代码”流程保证，Agent 需要调用顶层 `deck_issue_patch` 更新标签。真正的只读模式会阻止该写工具，因此不采用；若未来有细粒度“只允许写标签”的权限再收紧。
- triage 会话的主工作区不是独立 worktree；提示词禁止修改项目文件，标签/结论写入 Deck。自动续跑只在标签 ready 且会话空闲后开始开发，避免与分诊回合并发。
- `webxui` 预设 16 个顶层按“WebXUI 提示词使用的高频路径”选择；`wb_project_resources` 与几个地图/长尾 Deck 工具通过 search 仍完全可用。不修改 `HOST_RESIDENT_TOOL_LIMIT`。
- 现有活动 Agent 会话（用户在 Agent UI 中已打开的）不会自动换 preset；WebXUI 新创建/恢复的会话才带 `webxui` profile。旧 execution 的 session 若未记录 profile，按默认 active preset 恢复。
- 手动实施/问题对账只修复 WebXUI 项目内的 Decision/Agent 审计；不改 Agent 原生 UI 的提问交互和用户回答内容。

## 验证方式

- Agent Rust 测试：内置 webxui preset 列表含 16 项且无重复、不超过上限；`session_new` 传 `preset:webxui`（active=false）不改变 active preset，覆盖持久化/恢复路径；自定义 webxui preset 可被会话使用。
- WebXUI Rust 测试：question/approval requested 事件确保 watcher 并自动应用到 Agent；AI 自动 Decision 与 Agent UI 手动回答不一致时重开并回填 human 答案；bug 带 needs-triage 时 implement 拒绝、triage 创建 stage=triage execution、deck 标签变化后 follow-up 自动实施；普通票据/规格票不受影响。
- JS/UI：bug 行显示“分诊”而非“实施”，ready 后显示实施；必要时静态断言/真实浏览器验证。
- 真实宿主：用临时项目/会话验证 WebXUI 新会话由 webxui preset 启动且 hot tools 顶层可见；问题自动审批无 watcher 时能自动回写；bug 分诊->标签 ready->自动开发；不修改用户现有 GridCraft 数据。
- 合并 main、推送、关闭 issue、回写 main 验证与清理临时资源。

## 修订（2027-01-01）：分诊中状态可见性

- 现场：点击“分诊”后票据仍是 `todo`，列表按钮仍显示（后端拒绝重复分诊，但用户看起来像点击无效）。
- 修订：`wb_tickets_list` / `wb_work_item_get` 的票据行暴露 `triage_running`（按该票运行中的 `workbench.triage-followup` 任务判断）；工作台列表在分诊中显示“分诊中”状态并隐藏分诊按钮，详情页显示禁用的“分诊中…”并保留状态说明；triage 任务结束或等待用户回答后（任务仍运行则继续显示分诊中），按钮按 `needs-triage` / `ready` 规则恢复。后端 `wb_work_item_triage` 的重复拒绝保持不变。

## 修订（2027-01-01）：watcher 生命周期与重启恢复

- 现场：WordCraft 缺陷 #2 的分诊 Agent 先问“怎么推进”（用户已在 Agent 面板回答），随后再问“实施前前提”（用户在 WebXUI 待办里回答，Decision `dec-5566744bf106` 已 `resolved/human`）。同一 execution 的 `workbench.triage-followup` 仍在运行，但 `watch:exec-e2138c959ad9` 已在第一条问题后 `completed`（stopped=idle）；第二条问题不再有关联 watcher，Agent 仍 `pending_interactions=1`，看起来“待办已提交但 Agent 没动作”。
- 原因：事件 watcher 创建时固定使用 `watch:{execution_id}`；`svcd_plugin::BackgroundRuntime` 对同 kind+幂等键的 `Completed` 任务也会直接复用，导致新问题事件拿回旧任务、不会启动新 watcher。启动恢复 `recover_watches` 只扫描 `status=open`，遗漏了等待提问/审批的 `status=running` 执行（如 stage=triage）。
- 修订：
  1. `execution_watch` 先检查该 execution 是否有运行中的 `workbench.approval-watch`（按 `watch:{execution_id}` 前缀）；有则复用，正在运行的任务不被重复创建。若基础键已被 Completed 任务占用，新 watcher 使用 `watch:{execution_id}:{now_ms}` 这一代键启动；首个 watcher 仍保持 `watch:{execution_id}` 以兼容既有测试和任务。
  2. watcher 在把 `agent.question` Decision 回写前，检查 Agent session 当前是否仍有该交互待回答；已不存在（例如用户已在 Agent 面板回答并通过对账写回 Decision）则直接标记本轮已处理，不重复发送旧 interaction response。组合提问按 `interactionId` + `sourceMessageIndex` 只投递仍待回答的成员；`pending_interactions` 查询失败时本轮不投递，留到下一轮重试，避免在无法确认时重复发送。
  3. `recover_watches` 对 `open` 与 `running` execution 都执行启动恢复；重启 WebXUI 后会为运行中的 triage 及开发 execution 重新确保 watcher，已 resolved 但尚未回写的 Decision 会得到应用。
  4. `stop_execution_by_id` 按 `watch:{execution_id}` 前缀取消该 execution 的全部运行中 watcher（含带时间后缀的新一代），避免停止后 timestamped watcher 继续回写。
- 边界：修复不改变 Decision 的 source/history，不重新执行已消耗的交互；旧 execution 的 `running` 状态仍按原流程在 watcher 收到停止/完成信号时收口。

## 修订（2027-01-01）：分诊续跑恢复与结束后会话收口

- 现场：按上一修订部署并重启 WebXUI 后，`watch:exec-e2138c959ad9:1798748220677` 已恢复，但原 `workbench.triage-followup` 任务被后台运行时的重启收口标成 `interrupted`（`plugin restarted before the task finished`），不再有人等待分诊会话空闲并继续实施；所以票据虽已 `ready`，分诊任务却已丢失。另核实分诊本身按设计在主工作区运行、不建 worktree；用户继续在分诊会话中实施后，改动落在 WordCraft 主工作区未提交，分诊会话仍是 Agent 的 active 会话（`active=true, running=true`），并非“worktree 未清空”。
- 原因：`recover_watches` 只恢复 watcher，没有恢复 `workbench.triage-followup`；分诊结束 `finish_triage_execution` 只改 execution 记录，没有收口 Agent 会话；`session_archive` 按 Agent 契约拒绝归档 active 或运行中的会话。
- 修订：
  1. 抽出 `ensure_triage_followup`：同一票据已有运行中的 followup 时复用；基础键为 `triage-followup:{project}:{effort}:{ticket}:{execution}`，若基础键已是 Completed 则使用 `:{now_ms}` 新一代键。`recover_watches` 对 `stage=triage` 且 `status=running` 的 execution 调用该 helper，重启后重新确保续跑任务；`interrupted`/`cancelled` 按 `BackgroundRuntime` 规则用基础键重试。
  2. 分诊收口 `finish_triage_execution` 在保存终态后尝试归档分诊会话。自动续跑成功拿到新开发会话时，若分诊会话是 Agent 当前 active 会话，先 `session_switch` 到新开发会话，再 `session_archive` 分诊会话；分诊会话非 active 时直接归档。会话不存在、仍在运行、无开发会话可交接或归档失败时只记录 warning，不改变分诊/续跑结果；归档保留历史，不删除会话。
  3. 分诊仍不建 worktree，自动续跑通过既有开发入口在串行 worktree 中启动新会话；不自动提交、重置或迁移用户在分诊主工作区留下的未提交改动。
  4. 续跑恢复时若票据已不在 `todo`（例如分诊续跑任务丢失期间用户已手动点实施），不重复调用开发入口：存在同票开发 execution 时复用它，将分诊 execution 收口为 `completed/implemented` 并执行同样的会话交接与归档；票据非 `todo` 且找不到开发 execution 时收口为 `completed/already_handled`，不报 `implement_failed`、不恢复 `needs-triage`。
- 验证：Rust 回归覆盖重启恢复运行中的 triage execution 会自动启动 followup 并完成其未 ready 收口；分诊 ready 后继续实施并在分诊会话为 active 时切换到开发会话、归档分诊会话；原有 watcher 生命周期测试保持不变。部署后核对运行的 followup 恢复、最终开发 worktree 与新会话，以及分诊 execution 终态。
