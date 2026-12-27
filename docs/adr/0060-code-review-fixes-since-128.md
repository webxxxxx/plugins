# ADR-0060：8facfd9 之后改动的代码审查修复

- 状态：Accepted（2026-12-27；实施票 [#157](https://github.com/webxxxxx/plugins/issues/157)）
- 关联：ADR-0031、ADR-0039、ADR-0051、`plugins/agent`、`plugins/webxui`、`plugins/deck`、`tools/config-check-test.sh`

## 背景

对 `8facfd9`（上次 #128 审查修复收口）之后的 139 个提交（#129–#156）做 Standards/Spec 两轴审查，发现 4 个行为缺陷和 5 项文档标准硬违规，另有若干可判断的重复/注释问题。本 ADR 记录事实、修复决策与验收方式。

## 事实

- #129：`plugins/webxui/src/workbench/stop.rs` 的 `apply_flow_stop` 只遍历活跃 execution 来收集 session；失败票据的 `agent.failure` Decision 所绑定 execution 已被 `ticket_fail` 标为 failed/interrupted，导致该 Decision 在 flow 取消/失败后仍 pending。
- #130：`plugins/webxui/src/workbench/mod.rs` 的 `pending_failure_decisions` 在 `links.session_id` 缺失时直接跳过；`ticket_fail` 在无 execution 时写 `session_id:null`，但带 requirement/effort，导致该 Decision 对需求视图与 dev_run 不可见。
- #137：`cancel_decision` 对任意带 session_id 的 Decision 调用 `cleanup_worktree_for_session`，会误删正在运行开发会话的 worktree；规范只允许显式取消流程、取消失败 Decision（`source=agent.failure`）和删除票据时清理。
- #149：`release.rs` 的 `git_tracked_dirty` 显式忽略 `.scratch/` 与 `.workbench/`，使 tracked 元数据改动也能通过发布前干净检查，违背“无 tracked 改动才按记录构建”。
- Standards：`core/src/session/tools.rs` 1022 行（预算 ≤700，新增 529 行 batch/spill）；`src/plugin/sessions.rs` 715 行（预算 ≤700）；白名单 `src/plugin/tests.rs` 4707→4728、`agent.js` 9883→9923（只许降不许升）；ADR-0039–0059 状态仍写 Proposed；`tools/config-check-test.sh` 没有 webxui 的 `--check-config` 验收。
- 次要项：`core.rs` 的 `open_subagent_ids` 上方注释属于 `tool_catalog`；`deck/src/local_markdown.rs` 重复 `now_ms`；`agent/core/src/session/tools.rs` 并行/串行两条 batch 路径重复 `PolicyOutcome` 分支。

## 决策

1. **#129**：`apply_flow_stop` 对与 run/requirement 匹配的所有 execution（含终态）收集 session 供取消 pending Decision；只有活跃 execution 进入停止执行与取消 flow 的 worktree 清理集合。
2. **#130**：`pending_failure_decisions` 不再要求 `links.session_id`；优先用 session 查 execution，缺失时使用 Decision `links.requirement_id/effort`。
3. **#137**：`cancel_decision` 仅在 Decision `source == "agent.failure"` 时清理 worktree；普通 `agent.approval`/`agent.question` 取消只落 Decision 状态并唤醒。
4. **#149**：`git_tracked_dirty` 不再忽略 `.scratch/`、`.workbench/`，任何 tracked 改动都阻塞 `begin_pending_publish`。
5. **agent 规模**：把 batch/spill 实现整体迁到 `core/src/session/batch.rs`，并用一个 `PolicyOutcome` → 子结果的映射函数消除并行/串行重复；`session_rename` 迁到 `session_ops.rs`；测试按域拆到 `src/plugin/tests/` 子模块使 `tests.rs` 回到基线内；把 `agent.js` 的会话 state 处理与子代理状态色抽到 `agent-session-state.js`，使 agent.js 不再增长。
6. **文档与验收**：ADR-0039–0059 改为 Accepted；ADR-0051 去掉元数据忽略例外；`config-check-test.sh` 增加 webxui 好/坏配置用例；修正 `core.rs` 注释；deck 的 `now_ms` 复用统一时间 helper。

## 取舍

- #149 按规范严格阻塞全部 tracked 元数据改动；发布前需提交 tracker/决策文件，不再以“元数据不算构建输入”为由放行。
- 拆分只移动代码/等价映射，不改变 batch 工具行为；新子模块放在既有模块目录内以保持私有访问与现有测试约定。

## Implementation

- 实施分支 `fix/157`；改动落在 `plugins/agent`（`core/src/session/batch.rs`、`session/tools.rs`、`session_ops.rs`、`sessions.rs`、`agent-session-state.js`、`src/plugin/tests/`）、`plugins/webxui`（`stop.rs`、`mod.rs`、`release.rs`、`tests/review_tests.rs`）、`plugins/deck`（`workspace.rs`、`agent_tools.rs`、`local_markdown.rs`）与 `tools/config-check-test.sh`。
- 4 项行为修复均有 WebXUI 回归测试；普通 Decision 取消不清理 worktree 用真实 worktree 场景覆盖；发布前元数据脏改动用真实 git 追踪文件覆盖。

## Verification

- agent `cargo test`：**186 passed**；agent-core 全量（lib 35 + 集成批次）**passed**；`node tests/ui-dom.test.mjs` 相关后台/子代理状态用例通过（全量仍有既有 `md expected true` 失败）。
- webxui `cargo test`：**247 passed**（含新增 4 个 review_tests）；`node scripts/workbench-ui-test.mjs`：**29 passed**。
- deck `cargo test`：**82 passed**。
- `node tools/size-lint.mjs`：本轮新增违规清零；`tools.rs`、`sessions.rs` 均 ≤700；`tests.rs` 3853（≤基线 3936）；`agent.js` 9883（回到固定点规模）。剩余 8 项为 8facfd9 之前既有的超预算文件（agent.js/agent-panel-host.js/store.rs/file.rs/files.rs/projects.rs/mcp_provider.rs、stale whitelist），不在本票范围。
- `webxui --check-config`：好配置（模板）退出 0，`max_model_steps=100001` 退出 1 并写 stderr；`tools/config-check-test.sh` 已加入 webxui 好/坏用例（全脚本未在本地重跑全部插件构建）。
- 未解决次要项：`workbench_config.rs` 与 `refine_config.rs` 仍有解析/摘要骨架重复；`projects/app.js` 与 `workbench.html` 的勾选项提示标记仍分处两处。
