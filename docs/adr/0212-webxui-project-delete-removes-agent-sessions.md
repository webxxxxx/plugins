# 0212 删除 WebXUI 项目时同时删除对应的 Agent 会话

- 日期：2027-01-02
- 状态：Accepted
- 关联代码：`plugins/webxui/src/workbench/{mod.rs,agent_cleanup.rs,tests.rs}`、`plugins/webxui/package/payload/web/projects/app.js`、`plugins/webxui/README.md`、`skills/webxui/REFERENCE.md`

## 背景

用户反馈：在 WebXUI 中删除项目后，Agent 里仍有好多会话没有删除，被归到「未分组」。

当前事实：

- #305（ADR-0209）在删除复杂项目时只调用 `agent.project_delete {name, delete_scratch:false}` 移除 Agent 项目登记，明确保留 Agent 会话；项目登记消失后，`sessions_list` 中这些会话的 `project` 变为 `null`，Agent 界面把它们显示为「未分组」。
- 本机当前 `agent.sessions_list` 共 47 个顶层会话，其中 43 个 `project=null`（工作区分布在 `D:\test`、DeckCraft、GridCraft、WordCraft、zword 及其 `.worktrees` 下）；`agent.projects_list` 仅剩 pdfcraft-6fe534ae、plugin-manager、sr6110_rebuild、webxui。这些未分组会话来自此前已删除的 WebXUI/Agent 项目；其中包含用户可能仍在使用的会话（如 DeckCraft 的 PPT 会话），不能未经确认批量删除。
- Agent `session_delete {session_id}` 会级联删除根会话的子会话、清理后台任务与附件/上下文；会话（或子代理）运行中时拒绝删除。删除当前活动会话时 Agent 会自动切换到同项目其它会话，或按 `resolve_project_name` 回退到其它已登记项目/默认项目新建活动会话。
- Agent `sessions_list` 返回顶层会话的 `id/title/workspace/active/running/running_subagents/managed/project`；托管会话的工作区可能是项目根或 `<项目根>/.worktrees/<key>`，路径可能带 Windows `\\?\` 前缀。
- WebXUI 旧实现（#283 之前）在删除复杂项目时按工作区匹配 Agent 会话、检查非运行后 `session_delete`；activity 化后该逻辑被移除。WebXUI 复杂项目可能存在活跃 delivery/bugfix flow（queued/running/paused/parked），直接删除会话会破坏运行中的 flow。

## 决策

1. 删除复杂项目前先做预检，不通过则整个删除失败、项目登记保留：
   - 调用 `agent.sessions_list` 找到属于该项目工作区的会话；任一匹配会话 `running=true` 或 `running_subagents>0` 时返回可读错误，提示先停止会话/流程。
   - 用 `flows::active_runs_for_project` 检查 `webxui.workbench.delivery` 与 `webxui.workbench.bugfix`：存在 queued/running/paused/parked run 时返回错误，要求在对应需求/缺陷中取消流程后再删除。
   - `agent.sessions_list` 读取失败（Agent 不可用）不阻塞预检；后续清理会在 `agent_cleanup.errors` 报告失败（延续 #305 的 best-effort 语义）。
2. 工作区匹配规则：会话工作区规范化后（canonicalize、去 `\\?\` 前缀、Windows 大小写不敏感）等于项目工作区，或位于 `<项目工作区>/.worktrees/`（并兼容将来的 `.webxui/worktrees/`）之下。不按父目录 starts_with 全体匹配，避免误删工作区内嵌套的其他项目会话。
3. 删除 WebXUI 登记后清理 Agent（`agent_cleanup`）：
   - 再次读取 `sessions_list`，对匹配会话逐个 `agent.session_delete {session_id}`；非活动会话先删，当前活动会话最后删。
   - 再按工作区匹配调用 `agent.project_delete {name, delete_scratch:false}` 移除 Agent 项目登记；不删除 `.scratch`、工作区文件、deck 历史与 flow run。
   - 活动会话最后删除时，Agent 自动切换/新建到其它项目，不会在已删除项目中留下替代空会话；删除结果记录到响应。
   - 单个会话删除失败不阻塞其余清理，错误写入 `errors` 与 `sessions_failed`；运行中会话（竞态）写入 `sessions_skipped_running`，不伪造成功。
4. `agent_cleanup` 响应字段调整为：`matched`、`removed`、`errors`、`sessions_matched`、`sessions_deleted`、`sessions_failed`、`sessions_skipped_running`（移除 `sessions_kept`）。UI 删除确认/成功提示改为“工作区文件、deck 历史与 flow run 保留；Agent 中对应的项目登记与会话会一并删除”，失败时错误 toast。
5. 简单项目不触发 Agent 清理；已存在的未分组会话不自动清理，需用户明确确认后按工作区单独处理。

## 取舍

- 按用户要求，复杂项目删除会物理删除对应 Agent 会话（含托管会话），不可恢复；因此增加运行中会话与活跃 flow 的预检保护。
- 只匹配项目根与 `.worktrees` 子树，不包含任意子目录；若未来 WebXUI 增加其它会话工作区位置，需要同步扩展匹配规则。
- 预检与清理之间存在竞态（预检后会话开始运行、flow 新启动）；清理时仍按 `session_delete` 结果记录失败/跳过，不假定预检结论永远有效。
- 旧项目删除遗留的 43 个未分组会话不会被本次改动追溯删除；用户确认后可按工作区清理，避免误删仍需要的会话（如 PPT 会话）。

## 后续修订（#310：flow run 也随项目删除）

- ADR-0214 修订流程保留语义：主应用删除复杂项目时先通过宿主 operator API 取消并删除该项目全部 delivery/bugfix run，再调用 `wb_project_delete`；`wb_project_delete` 在任何 flow run 残留时拒绝。Agent 会话/项目登记清理与 `.scratch`、工作区文件保留不变。

## 验证方式

- WebXUI 单测：匹配会话（项目根/`.worktrees`）删除且无关会话不删；活动会话最后删；删除顺序先非活动会话、再项目登记、最后活动会话；运行中会话阻塞删除；活跃 flow run 阻塞删除；Agent 不可用 best-effort 报告；简单项目不清理。
- WebXUI Rust 全量、工作台 UI、`node --check`、JSON 与 `git diff --check`。
- 构建安装后真实宿主：临时 complex 项目在 Agent 中登记并创建 2 个后台会话（项目根 + `.worktrees` 子目录），删除 WebXUI 项目后核对 Agent 项目登记与会话均消失、工作区文件保留；不改动用户现有 pdfcraft 活跃流程和其它会话。

## 实现事实（#308）

- `agent_cleanup.rs`：新增 `preflight_agent_sessions`（匹配会话运行中/有运行中子代理时返回错误）；`cleanup_agent_project` 读取 `sessions_list`，按项目根或 `.worktrees`/`.webxui/worktrees` 子树匹配，先删非活动会话，再 `project_delete(delete_scratch:false)`，最后删活动会话；返回 `matched/removed/errors/sessions_matched/sessions_deleted/sessions_failed/sessions_skipped_running`。
- `workbench/mod.rs`：复杂项目 `wb_project_delete` 删除前先调用 `ensure_no_active_project_runs`（检查 delivery 与 bugfix active runs）和 `agent_cleanup::preflight_agent_sessions`，不通过则项目登记保持不变；删除后调用清理并写 `note`。
- UI：`projects/app.js` 删除确认与成功/失败 toast 更新为“Agent 项目登记与该工作区会话一并删除（.scratch、工作区文件与 flow run 保留）”。
- 单测：`workbench/tests.rs` 覆盖会话匹配/顺序（非活动 → 项目登记 → 活动）、无关会话不删、会话删除失败、运行中/子代理阻塞、活跃 flow 阻塞、Agent 不可用 errors 报告、简单项目不清理；FakeAgent 增加 `sessions_list`/`session_delete` 替身与错误注入。
- 版本/文档：WebXUI 0.3.218；ADR-0212、ADR-0209/0190 后续修订、README、REFERENCE、runbook、changelog 同步。
- 验证（分支 `feat/308`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **233 passed / 0 failed**；`node scripts/workbench-ui-test.mjs` **52 passed**；`node --check app.js`、`node --check workbench.js`、manifest/changelog JSON、`git diff --check` 通过。
- 部署与真实宿主（2027-01-02）：构建安装 WebXUI 0.3.218（`plugin list` running，PID 7460）；安装后的 `webxui.exe`、`projects/app.js` 与分支源码/构建 SHA-256 一致，manifest 版本 0.3.218。临时默认工作区 `target/verify-308/workspace-root` 下创建 complex 项目 `Verify 308`（`workspace-root\verify-308`），调用 `agent.project_open` 登记为 Agent 项目 `verify-308`，并用 `agent.session_new {active:false}` 在项目根和 `.worktrees\v1` 各创建 1 个后台会话（未切换用户活动会话）。调用 `wb_project_delete` 返回 `deleted=true, agent_cleanup={sessions_matched:2, sessions_deleted:[session-1798900027649442001, session-1798900027625855800], errors:[], removed:["verify-308"]}`；随后 Agent `sessions_list` 中两个会话均消失、`projects_list` 不再含 `verify-308`，Agent 会话总数回到验证前、活动会话仍为 `session-1798898971879545000`；用户 `pdfcraft-6fe534ae` 项目与其 delivery run `run-1798898971209-6` 仍为 `parked/require`；工作区 `.workbench/project.json` 与 `.scratch` 保留。验证后临时目录/登记已清理，活动配置按备份原字节恢复。真实宿主未覆盖运行中会话/活跃 flow 阻塞分支（由 Rust 单测覆盖）。
