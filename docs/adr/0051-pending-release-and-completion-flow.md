# ADR-0051：待发布记录（固定 git 提交、发布按钮、spk 附件）与完成核对入口

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/src/workbench/release.rs`、`plugins/webxui/src/workbench/requirements.rs`、`plugins/webxui/src/workbench/agent.rs`、`plugins/webxui/src/main.rs`、`plugins/webxui/package/workbench-flows/workbench.complete.json`、`plugins/webxui/package/payload/web/workbench.js`、`plugins/webxui/package/payload/web/workbench-details.mjs`、`plugins/webxui/package/payload/web/workbench-model.mjs`、`plugins/webxui/package/payload/web/workbench.html`

## 背景

两项未收尾需求：

1. 发布阶段列表需要“待发布记录”：记录当前已完成的 git 提交，操作列有发布按钮；点击后按这些提交构建；完成后更新记录状态，并在附件中显示发布的 spk，可下载、可直接打开资源管理器。
2. `completion_check` 当前停在完成核对中，流程 G4 后结束且工作台没有完成核对入口；需要能在工作台自动继续完成核对并收尾。

## 事实

### 完成核对
- `completion_check` 是需求派生状态（票全 done、deck spec 未关闭）；pipeline 的 `complete_*` 节点因宿主 flow 禁止回边已移除（ADR-0028 更新）；`wb_completion_check` 能力还在，但流程不调用。
- 工作台 `wb_agent_execution_open` 支持 `stage="complete"`（标题“完成核对 · …”），但 `derived_watch_signal` 只有 requirement/prototype/spec；`spec-complete.md` 已存在并要求关闭 spec/建 bug/建 spec-ticket，说明完成后通知 `completion.checked`。
- `workbench-flows/*.json` 在启动/实施时同步进宿主；`wb_requirements_implement` 会在已有 spec 且有票据时从 development 起 pipeline；flow 图不能有回边。
- 界面需求列表/详情的实施/重试按钮复用 `implementRequirement` 与 `requirementRetryControl`；status=completion_check 时当前错误地从 development 重启，不关闭 spec。

### 待发布记录
- `releases/` 当前只存已发布 `<version>.json`（`workspace_publish::write_release_metadata` + `attach_completed_tickets`）；`release_rows` 跳过无 version 的 JSON；发布成功元数据含 `gitHead`、`result.packages`、`components`，但没有持久化 pending 记录或统一 attachments 列表。
- 当前 `D:\test` 已发布 0.1.0（gitHead `03e6a29…`），HEAD 相同，无待发布提交；工作区 git 根目录含 `webxui/current.json`、`.workbench/*`（tracked），`releases/` 为 untracked。
- 手动发布 `publish_workspace` 在当前工作区构建（会读工作区文件），不校验 HEAD 与某个记录提交一致；后台任务 `start_publish_task` 隔离 snapshot，当前没有任务前后更新 pending 状态的钩子。
- 工作台附件下载走 `wb_attachment_get` 返回 blob + `/api/v1/blobs/<id>`；该能力只允许项目附件目录；已发布 spk 在 catalog 路径（如 `d:\svcd\data\catalog\packages\todo-0.1.0-x86_64-pc-windows-msvc.spk`）不在项目附件目录。webxui 没有打开资源管理器能力（agent 的 `reveal_path` 限其工作区）。

## 决策

### A. 完成核对一键流程
1. 新增随包 flow `webxui.workbench.complete`（无回边）：`complete_open(stage=complete)` → `complete_prompt(spec-complete)` → `complete_chat(agent.chat)` → `complete_watch(signal=completion.checked)` → `complete_wait` → `complete_check(wb_completion_check)`；若返回 `continue_dev` 则转 `complete_dev` 任务调用 `wb_requirements_implement` 起开发 pipeline；否则流程结束。若 spec 已关闭 → `done` 结束；若 spec 未关闭且无新票 → 节点失败提示需人工。
2. `agent.rs` 的 `derived_watch_signal` 补 `complete` → (`completion.checked`, `-completion-checked`)；恢复 watcher 时也能补发。
3. 新能力 `wb_requirement_completion_start {project_id, requirement_id}`：校验 complex 项目、需求存在、spec 未关闭、无未完成非 wayfinder 票据、无活跃 completion run；同步 flow 目录后启动 completion flow；返回 `{started, requirement_id, effort, run}`（已有活跃 completion run 返回 `{started:false, run_id, ...}`）。
4. 工作台 UI：`requirementRetryControl` 对 completion_check 显示“完成核对”；`renderRequirementList` 的播放按钮 title 对应改为“完成核对”；`implementRequirement` 对 completion_check 调用 `wb_requirement_completion_start`（其余状态仍走 implement）；详情按钮复用同一 handler。完成后刷新列表，需求 status 由 deck spec 关闭自动变 completed；若完成核对建了新票，flow 启动 development pipeline 并显示开发中。
5. **完成核对接入主 pipeline（无回边）**：主 `workbench.pipeline` 在 `dev_check` 后按 input `skip_review` 分支：
   - `skip_review=false`（默认）→ `complete_open(stage=complete)` → `complete_prompt(spec-complete)` → `complete_chat` → `complete_watch(signal=completion.checked)` → `complete_wait` → `complete_check`；`done` → `gate3_rule`；`continue_dev` → `complete_reopen_dev(wb_requirement_reopen_dev)` 另起一轮 `development` pipeline，当前 run 结束（避免回边）。
   - `skip_review=true` → `complete_skip(wb_requirement_skip_complete)` 直接关闭 spec（仅票全完成时允许，附带跳过说明 comment）→ `gate3_rule`。
   - 所有 pipeline `start_run` 的 input 新增 `skip_review`（来自项目 `project.skip_review`；缺省 false）；独立 `workbench.complete` flow 仍保留供手动“完成核对”入口使用。
6. **项目勾选项**：`Project.skip_review`（仅 complex 生效）；项目创建表单/复杂项目重命名弹窗增加勾选项“跳过完成核对与 code review（快速交付）”（`wb_project_create`/`wb_project_rename` 接收 `skip_review`；`.workbench/project.json` 同步保存；项目头部 meta 显示）。
   - `skip_review=true` 时：flow 跳过完成核对并自动关闭 spec；`dev_prompt` 传入 `code_review_instruction`，`dev-ticket.md` 第 4 步不加载/执行 code-review（只保留验证与提交）；手动 `wb_requirement_completion_start` 直接关闭 spec 返回 `{skipped:true}`。
   - `skip_review=false`：保持完成核对与 code-review。

### B. 待发布记录与附件
1. `releases/pending.json`：`wb_releases_list`/`wb_release_prepare` 时自动 ensure：
   - HEAD 与最新已发布 release 的 `gitHead` 相同 → 删除 pending（若有）并返回空；
   - 计算 `baseCommit = 最新已发布 gitHead`（若在 git 历史中）到 `headCommit=HEAD` 的提交列表 `commits[] {sha,subject,author,time}`；记录 `completedTickets/openTickets` 快照、`platform`（应用首平台/宿主平台）、`mode:"fat"`、`packaging`（packaging_decision）、`target:{kind:"local"}`、`status:"pending"`；发布校验严格检查全部 tracked 文件（含 `.scratch/` 与 `.workbench/`，见 ADR-0060）；
   - HEAD 变化时替换旧 pending（publishing 状态不覆盖）；HEAD 不变保留 pending（failed 保留失败状态供重试）。
2. `wb_releases_list` 返回 `releases`（已发布行 + pending 行，pending 带 `status`；已发布行 status=published/带 attachments fallback）、`pending`、`latest/previous` 只取已发布行；`release_rows` 只取有 version 的行，旧记录无 attachments 时从 `result.packages`/`components` 推导。
3. 发布按钮：发布 tab 列表操作列对待发布行显示“发布”按钮；点击调用 `publish_workspace` 并带 `project_id`、`pending_id`、`workspace`、`platform/mode/packaging/target`（来自 pending 记录）。`start_publish_task` 在启动前 `begin_pending_publish`：校验 pending id、HEAD==pending.headCommit、tracked 工作区干净（`git status --porcelain -uno` 为空），标记 `status:"publishing"`；任务失败 `fail_pending_publish` 写 `status:"failed"` + error；成功 `finish_pending_publish` 把 `<version>.json` 的发布元数据合并到同一条记录（保留 id/commits/createdAtMs），写回 `<releases>/<version>.json`，删除 pending.json，`status:"published"`，并附加 `attachments`。
4. `publish_workspace` 写 release 元数据时增加 `attachments`：从 `result.packages`（最终 app spk）与 `components`（组件 spk）提取 `{name,path,platform,size,sha256,kind}`，去重；已发布记录列表 fallback 同样推导。
5. 附件操作：
   - 新能力 `wb_release_attachment_get {project_id, release_id, path}`：验证 path 属于该 release 记录的 attachments 且文件存在，读取并 `write_blob` 返回（下载用）。
   - 新能力 `wb_release_attachment_reveal {project_id, release_id, path}`：同样验证后按平台在资源管理器定位文件（Windows `explorer /select,`、macOS `open -R`、Linux `xdg-open` 父目录）。
   - 发布详情显示附件列表（文件名/平台/大小）与“下载”“打开资源管理器”按钮；pending 详情显示提交列表与状态。
6. 列表：pending 行显示“待发布/发布中/发布失败”徽标、发布按钮（发布中禁用）、提交短 sha 摘要；已发布行按 publishedAtMs 倒序（保持现状）；版本/时间/状态/操作列不变。手动发布弹框保留。

## 取舍

- 待发布按“最新已发布 gitHead..当前 HEAD”自动推导并随 HEAD 变化刷新；不额外维护手动快照。发布时强校验 HEAD 和 tracked 工作区干净，确保构建的就是记录的那些提交；新提交会先刷新 pending 再发布。
- 完成核对用独立无回边 flow，不把 `complete_*` 加回主 pipeline；通过 `wb_requirements_implement` 在发现新票时另起开发 pipeline，避免宿主回边限制。
- 附件能力按 release 记录白名单校验，不开放任意文件下载/定位；spk 路径可位于 catalog 目录。
- 不改变 agent spill/compact 机制（本票仅 webxui）；版本只升 WebXUI 0.3.185。

## Implementation

- 实施分支 `fix/150`（#149 票）；WebXUI 0.3.185。
- 完成核对：
  - 新增 `package/workbench-flows/workbench.complete.json`（open/prompt/chat/watch/wait/check；continue_dev 调 `wb_requirements_implement`）；`agent.rs::derived_watch_signal` 补 `complete -> completion.checked/-completion-checked`。
  - 主 `workbench.pipeline.json` 新增 `complete_open/complete_prompt/complete_chat/complete_watch/complete_wait/complete_check/complete_skip/complete_reopen_dev` 节点与绑定；`dev_check` 按 `skip_review` 分支到 complete_skip 或 complete_open；complete_skip -> gate3_rule；complete_check done -> gate3_rule、continue_dev -> complete_reopen_dev（`wb_requirement_reopen_dev` 另起 development pipeline，不回边）。
  - 新能力：`wb_requirement_completion_start`（校验状态/活跃 run，启动独立 completion flow；skip_review=true 直接关 spec 返回 skipped）、`wb_requirement_skip_complete`（票全完成后自动关 spec，带跳过 comment）、`wb_requirement_reopen_dev`（从 development 另起 pipeline）；全部加入 CAPABILITIES、dispatch、manifest。
  - 所有 pipeline start_run input 加 `skip_review`（implement/start_pipeline/artifact reconcile/failure action/reopen）。
- 跳过开关：`Project.skip_review`（store struct/parse/to_json/rename/`.workbench/project.json`）；`wb_project_create`/`wb_project_rename` 接收；workbench 创建表单、projects app 新建/重命名弹窗增加勾选项“跳过完成核对与 code review（快速交付）”；项目头部 meta 显示；`dev_prompt` 传 `code_review_instruction`，`dev-ticket.md` 第 4 步按项目开关决定是否加载 code-review。
- 待发布记录：`release.rs` 增加 git 读取/提交列表/HEAD、`releases/pending.json` 自动 ensure、begin/fail/finish pending publish、attachments 提取与旧记录 fallback、release attachment 白名单解析与资源管理器定位；`main.rs` `start_publish_task` 对 pending_id 在任务前 begin、成功 finish、失败 fail；publish_workspace 元数据写 attachments；新增 `wb_release_attachment_get`/`wb_release_attachment_reveal` 能力及 manifest；`wb_releases_list` 返回 pending 行与 published 行（latest/previous/total 只算已发布）。
- UI：发布列表渲染 pending（待发布/发布中/发布失败、提交摘要、发布/重试发布按钮）、已发布附件；发布详情渲染附件“下载/打开资源管理器”与待发布提交/错误；`workbench-details.mjs` 支持 handlers；实现/重试按钮在 completion_check 显示“完成核对”并调用 completion_start；`requirementRetryControl`/列表 title 同步。
- 测试：新增 completion_start、completion flow fixture、pending 发布提交/状态/附件/白名单、skip_review dev prompt、pipeline flow 节点/边断言；workbench-ui 增加 projectCreateArgs skip_review、requirementRetryControl 完成核对断言。

## Verification

- WebXUI 全量 `cargo test`：**243 passed**（含新增 5 个测试）；`workbench-ui-test.mjs`：**24 passed**；JS `node --check` 通过。
- 真实宿主（2026-12-27，webxui 0.3.185）：
  - 安装资产检查：`workbench.pipeline.json` 含完整 complete_* 节点（complete_open 5 处命中），`workbench.html` 含 `skip_review` 勾选项，`prompts/dev-ticket.md` 含 `code_review_instruction` 变量，`workbench-flows/workbench.complete.json` 已随包。
  - `wb_releases_list`（proj-7be8eac837a9）：`total=1`，0.1.0 为 published，`attachments` 返回 `todo-0.1.0-x86_64-pc-windows-msvc.spk`（路径存在、882688 字节）；`pending=null`（当时 HEAD 与已发布 gitHead 相同）。
  - 真实 `wb_requirement_completion_start`（req-0003，completion_check）：成功启动独立 completion flow（run-1798379706179-1）；agent 读取源码/测试证据后调用 deck.issue_patch 关闭 spec，审批由用户批准后需求状态变为 **completed**，flow 校验通过（同步后的 pipeline/complete flow 被宿主接受）；随后 `wb_releases_list` 自动生成待发布 `pending-1798379798461`（2 个提交：8c4bcb3、adaddff，completedTicketCount=5），说明 flow 与待发布自动记录真实生效。
  - 发布按钮/下载/打开资源管理器：核心逻辑由 Rust 单测覆盖（pending 提交→publishing→published、附件解析、白名单拒绝）；未在真实宿主重复点击发布（避免未经用户确认再发布 0.1.1）。
- 限制：完成核对发现新票时通过另起 pipeline run 实现自动回到开发（无回边）；若 agent 未关闭 spec 且未建新票，completion_check 节点失败提示人工；skip_review=true 自动关闭 spec 仅在票全完成时允许；待发布发布时要求 HEAD 与 pending 记录一致且 tracked 工作区干净，有新提交会刷新 pending；发布失败保留 failed 状态供重试。

## 更新：开发完成前的自动 pending 门禁（ADR-0128）

- 原实现只按 `最新已发布 gitHead..HEAD` 生成 pending，不判断阶段，导致原型和管理提交也显示为待发布；ADR-0128 增加 `gates.G3` 门禁（开发工件或全部实施票完成）后才创建/返回自动 pending，`publishing` 状态保留，手动发布入口不变。因此上面的“自动生成待发布”仅适用于开发完成后的项目。

## 更新：待发布按记录的 commit 构建（ADR-0135）

- ADR-0135 把“发布的是 pending 记录中的 commit”落到构建源码：待发布发布用 pending `headCommit` 的临时 detached git worktree 作为标准发布 `projectDir`，不再直接构建当前工作区；`gitHead/sourceRevision` 写该 commit。
- 因为源码来自不可变 commit 快照，`begin_pending_publish` 不再拒绝 tracked 工作区未提交改动，但仍要求 `HEAD == pending.headCommit`；手动发布仍构建当前工作区。上面“tracked 工作区干净”的旧校验仅属于 ADR-0051 当时构建工作区的实现，已被本条取代。
- 项目进度改为统计所有需求 effort 下的实施票；dev-run/最后一张票完成主动刷新 pending，`wb_releases_list`/`wb_release_prepare` 的 ensure 保留兜底。

## 修订（2027-01-01，ADR-0182 / #267）

- 项目设置界面把“快速交付（skip_review）”改为“质量检查”，勾选方向取反：勾选=质量检查开启=`skip_review=false`（执行 code review 与完成核对），不勾选=关闭=`skip_review=true`（跳过）。后端/flow/提示词中的 `skip_review` 字段与行为不变，已有项目无需迁移；旧“快速交付”标签仅作历史记录。
- 极速模式的项目实施从 development 启动，直接创建一张开发票并复用现有 `/implement` 开发链路；之后仍按 `skip_review` 决定完成核对还是 complete_skip，G3/G4 与发布流程不变。
