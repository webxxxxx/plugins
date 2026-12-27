# ADR-0039：开发票据硬隔离（每票独立 worktree，工作台带锁集成）

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：ADR-0026（并发一票一会话及共享工作区已知限制）、ADR-0035（retry_turn）、ADR-0037（dev-run 恢复）、`plugins/agent/src/plugin/session_addressing.rs`、`plugins/webxui/src/workbench/`

## 背景

ADR-0026 的并发开发让每张已解锁票据一个独立 agent 会话，但所有开发会话共享同一项目工作区，存在互相覆盖文件、共享 git index/commit 竞争、一个票 `git add -A` 带入另一票改动等风险。用户明确选择硬隔离：每票独立 worktree，共享主分支只做集成；并确认 `wb_dev_ticket_finish` 为主入口，不考虑旧共享工作区 `complete` 的历史兼容。

## 事实

- 当前 `agent.session_new` 只接受 `project/title/active`；`session_new active=false` 用项目根路径创建会话。`execution_open` 用 `project_open` 的项目名 + 主工作区创建后台会话；所有开发 execution 的 `workspace` 是项目主工作区。
- `wb_dev_ticket_complete` 要求主工作区 clean，关闭 deck 票据、写 `verified`/`workbench verification` 评论，并在主工作区提交 tracker 状态。
- `dev::ticket_start` 的幂等键为 `dev:{ticket_id}` 或 `dev:{effort}:{ticket_id}`；一张票复用同一个 execution/session；`dev-ticket.md` 提示模型在主工作区 `git add/commit` 后调用 complete。
- agent 的 `project_for_workspace` 按路径前缀匹配项目（嵌套项目取最长根），项目根内的 `.worktrees/...` 仍可归属原项目；普通会话默认工作区为项目根。
- `D:\test` 是 `master` 分支的 git 仓库、无 remote；之前票据 3/4 曾共享主工作区并发运行。
- 宿主拦截/审批不提供 OS 级路径沙箱；文件工具按会话 workspace 限制路径，`exec` 以会话 workspace 为 cwd；`full_access` 按现有权限允许更宽访问。

## 决策

1. **每张开发票据一个自动管理的 worktree**
   - 工作台在 `ticket_start` 创建/复用 worktree，路径为项目目录下 `.worktrees/<key>`，分支 `ticket/<key>`；`key` 在默认 effort（`effort == project.slug`）用票号，其它需求 effort 用 `<effort>-<票号>` 保证同项目多需求不冲突。
   - 基线分支为创建时项目主工作区当前分支（如 `master`）；`.worktrees/` 自动写入仓库 `.git/info/exclude` 保证主工作区 git status 干净（项目 `.gitignore` 也可包含，但不强求）。
   - 票据执行记录保存 `worktree_path`、`worktree_branch`、`base_branch`、`workspace`（worktree 路径）；失败/中断/等待 Decision 时保留并复用；成功集成后删除。
2. **agent 会话工作区硬绑定到 worktree**
   - `agent.session_new` 新增可选 `workspace`（仅 `active=false` 后台会话）：必须是项目根内的已存在目录；会话的 `SessionOptions` workspace = 该路径，项目归属仍按原项目名/路径前缀；返回实际 workspace。
   - WebXUI `execution_open` 接收/传递 `workspace`（及 worktree 字段）给 `agent.session_new`；开发票据会话的文件工具与普通 `exec` cwd 落在 worktree，不能直接写主工作区（`full_access` 仍按现有权限允许更宽访问，但流程不提供主工作区合并入口）。
   - 非开发阶段（requirement/prototype/spec）仍用项目主工作区；不创建 worktree。
3. **关票入口：`wb_dev_ticket_finish`（`wb_dev_ticket_complete` 保留为不自动提交的薄入口）**
   - `wb_dev_ticket_finish {project_id,ticket_id,execution_id,verification,commit_message?}`：要求 execution 有 worktree（旧共享 execution 明确报错，不回落）；校验 `build_ok/test_ok`；若 worktree 有未提交改动则 `git add -A` + commit（`commit_message` 或默认提交消息）；若 clean 直接继续。
   - `wb_dev_ticket_complete` 保留同名能力，但走同一 worktree 集成路径且要求 worktree 必须已 clean（不自动提交），不再支持旧共享主工作区。
   - 工作台在进程内互斥锁中执行集成：确认主工作区在当前主分支且 clean → 将 `ticket/<key>` 以 `--no-ff` merge 到主分支 → 有 remote 时 push → 关闭 deck 票据并写完成评论 → 主工作区提交 tracker 状态 → 删除 worktree 和本地分支 → 再尝试 push tracker 提交（无 remote 跳过，push 失败返回状态/错误）。
   - 合并冲突：`git merge --abort` 保持主工作区干净，返回错误并保留 worktree/branch；agent 在 worktree 内合并当前主分支、解决冲突并提交后重试 finish。主工作区永远只由工作台集成锁写入。
   - 返回集成信息（`merged/pushed/remote/cleanup` 等）与 progress；不改变 deck 票据关闭语义（closing ticket + verified/workbench verification comment 仍由 workbench 写）。
4. **tracker 与 worktree 边界**
   - deck `.scratch` 与票据状态只在主工作区由 workbench 读写；worktree 只承载代码/项目文件；agent 不修改 deck 数据、不切换主工作区。
   - worktree 内 AGENTS.md/规则仍按分支内容读取；规则文件只作提示，不再承担隔离。
5. **清理与恢复**
   - 成功 finish/complete 自动清理；失败/中断/等待 Decision 保留供同票重试；
   - 显式取消流程/取消失败 Decision/删除票据时尝试安全清理：仅当 worktree 无未提交改动且分支没有未合并提交时删除 worktree 与分支，否则保留并记录 `cleanup_error`，不静默丢改动；已有工作区无 worktree 字段的旧 execution：新入口报错，不回落共享模式；
   - dev-run 恢复（ADR-0037）沿用，恢复的任务从 execution 记录拿 worktree 路径/会话；worktree 本身持久化在工作区，跨插件重启保留。
6. **不改 host、不改 flow 节点、不新增 merge 技能/flow 节点**（本轮按推荐 A；AI 只负责在 worktree 里开发、测试、解冲突和调用 finish；后续如需专门集成会话再另票）。

## 取舍

- 选择 worktree + 会话 workspace 绑定而不是仅规则文件：真正把并行写隔离在文件/命令层；代价是 agent `session_new`、execution_open、ticket_start/finish、清理与测试都要改。
- 集成放在 workbench 带锁能力而不是每个 ticket 会话直接 git merge：避免并发主工作区 git 竞争；代价是 AI 不能直接决定合并顺序，冲突时需回到自己 worktree 解决后重试。
- 不保留旧 `complete` 共享工作区兼容（用户明确不需要）：旧 execution 会得到清晰错误；新逻辑只支持 worktree。
- 多需求 effort 的 worktree key 加 effort 前缀（默认 effort 仍为票号），避免 `.worktrees/<票号>` 跨 effort 冲突；这是对规则示例的必要细化。
- 不做纯 browser/OS 级沙箱；workspace 绑定依赖 agent 文件/exec 工具的 workspace 边界，`full_access` 的既有能力不改变。

## Implementation

- 实施分支 `feat/137`（#137）；agent 0.41.142 + WebXUI 0.3.175。
- agent：`session_new` 新增 `active=false` 可选 `workspace`（项目根内已存在目录）；`create_background_session`/`open_background_session` 用该路径创建后台会话并返回实际 workspace；manifest/schema 更新；新增测试 `background_session_new_can_bind_workspace_inside_project`。
- WebXUI：新增 `workbench/worktree.rs`（worktree key、prepare 创建/复用、`.git/info/exclude` 自动忽略、commit、带锁 merge、push_main、安全 cleanup、冲突 abort）；`ticket_start` 为开发票据创建/复用 worktree，并将 `workspace/worktree_key/worktree_path/worktree_branch/base_branch` 写入 execution、以 worktree 路径创建 agent 后台会话；`dev_prompt` 的 `{{workspace}}` 改为 worktree 路径；非开发阶段保持主工作区。
- 关票：新增 `wb_dev_ticket_finish`（auto-commit worktree dirty + 集成/关票/清理）；`wb_dev_ticket_complete` 走同一集成路径但要求 worktree clean；manifest/CAPABILITIES/main 能力名单更新；`dev-ticket.md` 改为 worktree + finish；旧无 worktree execution 明确报错、不回落共享模式。
- 清理：finish 成功后自动清理；失败/中断保留；显式取消流程、取消失败 Decision（`source=agent.failure`）、删除需求按 `cleanup_if_safe` 清理（有未提交/未合并提交保留并记录 `worktree_cleanup`）；普通审批/提问 Decision 的取消不清理正在运行的 worktree（ADR-0060）；tracker `.scratch` 仍只在主工作区。
- 测试：agent 全量 **185 passed**（含 workspace override）；WebXUI worktree 单元 **4 passed**、workbench **81 passed**（含 `dev_ticket_finish_commits_worktree_merges_main_and_cleans_up`）；WebXUI 全量结果见下方验证记录（修了完整套件下 dev_run stop 测试等待窗口过短导致的偶发失败，等待从 2s 提升到 10s）。

## Verification

- agent 全量 `cargo test`：**185 passed**。
- WebXUI `cargo test workbench::worktree::tests`：**4 passed**；`workbench::tests`：**81 passed**。
- WebXUI 全量 `cargo test`：**237 passed**（原 232 + worktree 4 + finish 集成 1；修复完整套件下 `flow_run_stop_cancels_dev_run_task` 等待窗口过短后重跑通过）。
- 真实宿主验证（2026-12-27；agent 0.41.142 + webxui 0.3.175）：用临时 git 项目 + 本地 bare remote，真实 API 调用 `wb_project_create` → `wb_work_item_create` → `wb_dev_ticket_start` → `wb_dev_ticket_finish`：
  - 票据 worktree 创建在 `<项目>/.worktrees/iso-live-unassigned-1`、分支 `ticket/iso-live-unassigned-1`，`.git/info/exclude` 含 `.worktrees/`；
  - `agent.session_state.session_workspace` 指向该 worktree（带 Windows `\\?\` 规范前缀，路径一致），项目归属不变；
  - worktree 有未提交 `ticket-live.txt` 时 finish 自动提交并合入 `master`，主工作区文件存在、worktree 与本地分支清理干净；remote `master` 与本地 HEAD 一致（`pushed=origin`，tracker 提交也推送）；deck 票据状态为 done；
  - 临时项目已通过 `wb_project_delete` 清理、临时目录与 bare remote 删除。
- 限制：不做 OS 级沙箱；`full_access` 既有权限不变；无 remote 时跳过 push；无 worktree 记录的旧 execution 被新 finish/complete 拒绝；项目已有 `.gitignore` 时 `ensure_gitignore` 不会补 `.workbench/*` 忽略（既有行为；真实项目应保留 `.workbench/revision.json` 等忽略项，否则集成的“主工作区 clean”检查会报 `.workbench/revision.json` 脏）。
