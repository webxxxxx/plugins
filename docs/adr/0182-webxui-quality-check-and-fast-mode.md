# ADR-0182：项目质量检查设置与极速模式（含失败流程重启自愈）

- 状态：Accepted（2027-01-01）
- 关联 issue：#267
- 关联 ADR：ADR-0051（完成核对与 skip_review）、ADR-0160（串行开发共享会话）、ADR-0179（项目设置收口）、ADR-0180（自带 UI）、ADR-0181（失败恢复与发布修复）
- 关联代码：`plugins/webxui/src/workbench/{store.rs,requirements.rs,dev.rs,progress.rs,mod.rs,tests.rs}`、`plugins/webxui/src/project_bundle.rs`、`plugins/webxui/package/payload/web/{workbench.html,workbench.js,workbench-model.mjs}`、`plugins/webxui/package/manifest.json`、`plugins/webxui/scripts/workbench-ui-test.mjs`、`plugins/webxui/README.md`、`skills/webxui/REFERENCE.md`。

## 背景与当前事实

1. **“快速交付”实际是反向的 skip_review 开关**
   - 工作台“项目设置”弹框当前标签为“快速交付”，绑定 `#wb-settings-skip-review`，勾选即 `skip_review=true`。用户口中的“极速交付”指这一设置。
   - `Project.skip_review` 存于项目注册记录和 `.workbench/project.json`；`true` 时：
     - `dev_prompt` 的 `code_review_instruction` 改成“跳过完成核对与 code review”，不加载 code-review；
     - 主 pipeline 的 `dev_check` 走 `complete_skip`，由 `wb_requirement_skip_complete` 在票全部完成后自动关闭 spec，不进入完成核对；
     - 手动 `wb_requirement_completion_start` 直接关闭 spec 并返回 skipped。
   - `false` 时 dev prompt 要求 code-review，pipeline 走 `complete_open/complete_check` 完成核对确认。用户要求界面改为“质量检查”：**勾选=保留 code review 与确认，不勾选=跳过**。后端字段语义不需要改写；改的是界面标签与勾选方向。

2. **没有“极速模式”，需求实施默认从需求拆解开始**
   - `wb_requirements_implement` 对新需求创建 map/spec 文档并启动 `webxui.workbench.pipeline`，`start_stage=requirement`；之后依次经过需求拆解、G1、可选原型/G2、规格复核，才进入 `dev_run`。
   - 现有开发票由 `wb_work_item_create` 手动创建，或规格阶段 Agent 拆票；新需求并不会自动生成实施票。
   - `workbench.serial_development` 是全局配置：`dev.rs::ticket_start` 和 `dev_tick_for` 读取它，同一需求/effort 内按票串行并共享 worktree/Agent 会话。项目对象目前没有极速模式字段，也没有“极速模式强制串行”的路径。
   - 标准开发票提示是 `dev-ticket*.md`，首行即 `/implement ...`，票据标题和说明直接来自 tracker；因此“直接使用 implement”可以复用现有开发票派发链路。

3. **现场 GridCraft 的“重新启动流程”仍失败（用户截图）**
   - 2027-01-01 01:03（本地）用户点击“重新启动流程”后，WebXUI 创建了 `run-1798736601696-9`，它从开发阶段启动，但 0.4 秒后失败：`开发阶段仍有未完成票据：10`。
   - 当前事实：需求 `req-0001` 为 `stopped_failed`；票据 10 状态 `doing`；执行记录 `exec-8914d5f240ec` 状态 `failed`、`dispatched=false`、`dispatch_attempts=20`、`last_dispatch_error="agent.retry_turn 失败：没有可重试的用户输入"`、`session_running=false`、`session_pending=false`；待处理 Decision 为 0。
   - `dev_tick_for` 对串行/并发模式都明确不派发“doing 且 execution 已 failed/completed”的票据，等待失败恢复 Decision；但该票据的旧 Decision 已解决且当前无 pending Decision。`wb_requirements_implement` 只检查 pending failure Decision 后便从开发阶段重跑，没有把这种孤儿 `doing + failed` 票据重新排队，于是 `wb_dev_run` 立即 stalled，flow 再次失败。
   - 这个缺口不是“0 页发布检查”的复发；它发生在开发阶段的自愈/重启路径。若不修复，用户每次点“重新启动流程”都会复现同一错误。

4. **分类与限制**
   - `Project::skips_prototype()` 当前表示“不使用 WebXUI 管理的 Svelte 原型/G2”（headless、self_hosted_ui），也被 `project_bundle::source_usage` 用来判断是否需要 Node/pnpm 与前端目录。极速模式同样不使用原型/G2，但标准 Svelte 前端工程仍然存在，不能简单把它并入“无前端”判断。
   - 项目设置的 `start_stage` 与 `skip_review` 的 flow 完成核对输入在启动时固化；进行中的 flow 不重排阶段。`skip_review` 的新票开发提示、`headless`/`self_hosted_ui`/`fast_mode` 的跳过原型守卫和新票串行策略在后续检查/派发时读取当前项目设置；已有 execution 保留记录的 worktree/会话模式（ADR-0160）。

## 决策

1. **“快速交付”改为“质量检查”，后端字段保持 `skip_review`**
   - 项目设置弹框的 checkbox 改为 `#wb-settings-quality-check`，标签“质量检查”，勾选值 = `!project.skip_review`；保存时写回 `skip_review = !qualityCheck`。修改影响之后的新票提示，以及之后启动或重启流程的完成核对分支；不追溯已完成步骤。
   - 现有 `skip_review` 的 backend/flow/dev prompt 语义完全保留：`skip_review=false`（质量检查开启）要求 code-review 并走完成核对确认；`skip_review=true`（质量检查关闭）跳过 code-review 与完成核对。API 仍接受/返回 `skip_review`，不新增迁移或第二份布尔存储。
   - 项目头部元数据与 README 明确显示“质量检查”或“跳过质量检查”，不再用“快速交付”描述该开关；历史 ADR 中的旧标签保留为历史事实。

2. **新增项目字段 `fast_mode`（极速模式）**
   - `Project.fast_mode` 布尔，默认 false；复杂项目专用。保存到项目注册记录与 `.workbench/project.json`；`wb_project_create`/`wb_project_rename` 接受 `fast_mode`，simple 项目不能开启（创建时按 false 处理，重命名时拒绝 true）。项目设置弹框增加 `#wb-settings-fast-mode`，仅复杂项目可见。创建表单不新增该字段，保持项目设置收口（ADR-0179）。
   - `Project::skips_prototype()` 增加 `fast_mode`：极速模式不进入原型/G2，工作台隐藏原型页签，项目设置中 G2 自动禁用并强制清空；G1 不单独禁用（极速实施直接从开发阶段开始，不再经过 G1）。已启动 flow 不重算 `start_stage`；之后的新票派发按当前极速模式，已有 execution 保留记录的串行/独立模式。
   - 为打包说明区分“是否由 WebXUI 管理 Svelte 前端”：新增 `Project::has_managed_frontend()`（`!headless && !self_hosted_ui`），`project_bundle::source_usage` 改用它；极速模式标准 Svelte 项目仍列出 Node/pnpm 与前端目录，不因跳过原型而误报无前端。
   - 进度投影：极速模式下只要 spec 已存在且已有一张票，requirement/spec 阶段按已完成投影，prototype 视为跳过，当前阶段进入 development；新增可检查的 `fast_mode` 字段，避免项目头部错误显示“需求拆解”。

3. **极速模式的调度与实施行为**
   - 串行：`ticket_start` 和 `dev_tick_for` 的串行判定改为 `workbench.serial_development() || project.fast_mode`。极速模式即使全局未开 `serial_development`，同一需求/effort 仍使用现有共享 worktree + 共享 Agent 会话的串行车道；不改全局配置、不跨需求新增调度队列。
   - 需求实施：`wb_requirements_implement` 在 `project.fast_mode` 时：
     1. 与普通实施一样校验阻塞、完成状态、pending failure Decision、活跃 flow，并清理空的需求会话；已写入 recovery prompt 的恢复目标会话保留，其它空会话照常清理；
     2. 确保需求 effort、map/spec 文档存在；新建 spec 的正文写入需求正文，供完成核对读取；
     3. 若该 effort 还没有实施票，自动创建**一张** `spec-ticket`，标题/正文取需求标题/正文（`parentKey=effort/spec`），已有票则复用且不重复创建；
     4. `start_stage` 固定为 `development`，启动现有 pipeline；`dev_run` 用现有 `dev-ticket` 的 `/implement` 提示派发这张票。后续 G3/G4、完成核对/跳过质量检查与发布完全沿用现有流程；
     5. 生成响应带 `fast_mode` 与 `ticket_created`（或等价字段）便于审计。
   - 极速模式不改变质量检查开关：开/关质量检查仍分别决定 code-review 与完成核对；也不修改 Agent 的 `/implement` 技能要求、验证、提交和合并流程。

4. **“重新启动流程”自愈：重新排队孤儿 `doing + failed` 票据**
   - `wb_requirements_implement` 在确定 `start_stage=development`（包括极速模式）时，调用新增的显式恢复助手：对当前 effort/requirement 下所有 `status=doing`、最新 execution 为 `failed`/`interrupted`/`cancelled`、Agent 实时会话不在运行且无待审批/待回答交互的票据，写入带原始失败原因的 `recovery_prompt`（复用 ADR-0181 的 AI 恢复提示结构），把票据 `doing -> todo` 并提交；随后启动 development run，`dev_run` 用 `agent.chat` 新提示恢复。
   - 只在用户显式实施/重新启动时执行，不在 `dev_tick_for` 每轮自动 requeue，避免失败票据无限自动重试；存在 pending failure Decision 时仍按现有规则拒绝启动并提示先处理待办。
   - 以 Agent 实时 `session_status`/待审批/待交互为准，不信任 execution 文件里的陈旧 `session_running`/`session_pending`（流程取消后可能是 true）；记录中尚未写入的票不重排。票据状态写回失败时清掉刚写入的 recovery prompt；状态已重排但提交失败时保留提示，下次显式启动仍可恢复。恢复提示成功派发后按 ADR-0181 清理。该助手不修改已完成/正常运行的票据。
   - 现场 `req-0001`/票据 10 在本轮不自动改用户数据；修复部署后用户再次点击“重新启动流程”即重新排队票据 10、带原失败原因启动新回合。

5. **UI 与文档**
   - 项目设置：质量检查（勾选=执行 code review 与完成核对，提示说明关闭即跳过）、极速模式（强制串行、直接 `/implement`、实施需求直接建一张开发票进入开发、跳过需求拆解/G1/原型/G2/规格复核）；G2 在无页面/自带 UI/极速模式时禁用清空；复杂项目头部 meta 显示质量检查状态与极速模式。
   - 同步 README、REFERENCE、runbook §147，修订 ADR-0051/0160/0179；新增 ADR-0182。

## 取舍与边界

- 质量检查只改界面呈现与保存方向，不改变 API 字段 `skip_review` 的名字或已有项目数据；旧项目无需迁移。极速模式是新的项目字段，不写全局配置，也不改变其他项目。
- 极速模式的一个需求只自动创建一张开发票，不自动拆成多票；需要多票时仍可在开发页手动新增，后续按串行车道执行。极速模式不新增跨需求抢占/全局队列，仍遵守现有项目并发与原型互斥约束。
- 极速模式跳过需求拆解、G1、原型/G2 与规格复核，因此不会生成这些阶段的工件；spec 文档用需求正文占位，票的 requirement_id 仍指向原需求。质量检查开启时的完成核对应以需求正文、spec 文档和票据/实现证据为准。
- 极速模式不改变“重新启动流程”对 pending failure Decision 的既有保护：用户仍须先处理失败待办，不能绕过 Decision 重跑。
- 恢复助手要求 Agent 能读取该 execution 的会话并确认不在运行、无待审批/待交互；会话记录已被外部删除时不自动重建 session/worktree，保留原状态避免盲跑。现场 GridCraft 的 `session-1798731318571463203` 仍存在，本次修复直接覆盖该故障。
- 本次不引入新的 Agent 能力或模板；`/implement`、code-review、完成核对、发布均复用现有链路。

## 验证方式

- Rust 单测：`fast_mode` 创建/重命名/注册表/`.workbench/project.json` 往返；simple 拒绝；`skips_prototype()` 与 `has_managed_frontend()`；极速实施自动建一张票、标题/正文、`start_stage=development`、已有票不重复；极速模式强制串行（非全局 serial 配置下创建共享串行会话且第二张票被串行门禁拦住）；进度投影；显式重启将 `doing+failed` 票据 requeue 并写 recovery prompt，陈旧记录字段但 Agent 实际空闲可恢复，真实仍在运行/已完成票据不受影响；质量检查既有 skip_review 行为回归。
- JS/UI：`workbench-ui-test.mjs` 断言质量检查/极速模式 DOM、质量检查勾选方向、G2 在极速模式禁用、原型页签策略、创建表单仍不下发交付设置。
- 工程门禁：`node --check`、`git diff --check`、`size-lint` 无新增。
- 真实宿主：Edge/Playwright 验证项目设置保存/宿主读回/刷新读回、G2 禁用清空、原型页签隐藏；临时项目验证极速实施直接生成一张票并从 development 启动、`serial_session` 为真、全局 serial 配置不变；临时项目验证 `doing+failed` 票据点击重启后重新排队并收到 recovery 提示/新 Agent 回合；保持 GridCraft 用户登记/工作区不被本轮自动修改。
- 合并 main、推送、关闭 issue、清理 worktree/临时资源。

## 验证结果（分支）

- 全量 Rust `--test-threads=1`：**288 passed / 0 failed**；新增 6 项覆盖 fast_mode 往返、极速实施建票与 spec 正文、强制串行、已有 execution 模式保持、真实 effort 进度投影、孤儿票据恢复（含空会话保留与实时 Agent 空闲判定）。
- JS：`workbench-ui-test.mjs` **64 passed**，`node --check` 与 manifest JSON 解析通过；`git diff --check` 通过；`size-lint` 发布前既有 5 条违规，无新增。
- 分支构建安装：WebXUI 0.3.211 SPK **13,308,928 B**、sha256 `be5674bd…1c6dd472`；安装二进制 `467adb43…7df7b196` 与分支 `out/webxui.exe` 一致，WebXUI PID **20044**；Agent 保持 0.41.153 PID **19472**。
- Edge/Playwright 真实宿主 **28/28**：质量检查默认勾选、关闭保存/读回/刷新、项目头状态；极速模式保存/刷新回显、G2 禁用清空与说明、原型页签隐藏、需求实施入口；无 console/page error。
- 真实宿主极速实施 **15/15**：直接创建一张开发票并从 development 启动，票标题/正文取需求，`serial_session=true` 与共享 `serial-session` worktree，全局 `serial_development=false`，进度投影进入 development，真实 Agent 收到 `/implement` 提示。
- 真实宿主重启自愈 **12/12**：`doing + failed` 孤儿票据（陈旧 session 标志但 Agent 实时空闲）被重排队并保留恢复会话，不重复建票；新流程从 development 启动，execution 以 `chat_recovery` 运行并清除 recovery prompt，真实 Agent transcript 收到含原失败原因的恢复提示；无 pending failure Decision。
- 真实宿主验证后临时项目、流程、Agent 会话与 workspace 已清理；用户 GridCraft 仅只读检查，未自动修改；其现有数据仍需部署后由用户再次点击“重新启动流程”触发修复。

### 合并后 main（9b190da）

- main 全量 Rust `--test-threads=1` **288 passed / 0 failed**；工作台 UI **64 passed**；`node --check`、manifest JSON、`git diff --check` 通过；`size-lint` 仍仅既有 5 条，无新增。
- main 重建安装 WebXUI 0.3.211 SPK **13,284,864 B**、sha256 `e8357da8…d7ae382b`；安装二进制 `f8630f21…7e354f6f` 与 main `out/webxui.exe` 一致，WebXUI PID **16240**；Agent 保持 0.41.153 PID **19472**。
- main 安装后真实宿主复跑：项目设置 UI **28/28**、极速实施 **15/15**、重启自愈 **12/12**，覆盖质量检查保存/回显、G2 禁用清空、原型页签隐藏、自动建票、`serial_session=true` 共享 worktree/会话、进度投影、真实 `/implement` 提示与 `chat_recovery` 原失败提示。
- 临时项目、流程、Agent 会话、workspace 与浏览器 profile 已清理；活动运行与运行任务均为 0；项目登记仅余用户原有 GridCraft/todo/zword/test。GridCraft 的 `req-0001` 仍 `stopped_failed`、票据 10 仍 `doing`、`exec-8914d5f240ec` 仍 failed 且无 pending Decision；本轮未自动修改，部署后由用户再次点击“重新启动流程”触发。Agent 活动会话保持 `session-1798731318571463203`、`auto_approve=false`。
