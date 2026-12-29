# ADR-0122：需求无 flow run 记录时不再显示为开发中（票 #201）

## Context

- WebXUI 工作台需求状态由 flow run、deck 状态和 `blocked_by` 派生（ADR-0028）：有 queued/running/paused run 时取当前阶段；没有活跃 run 时退回 deck：spec 存在且没有实施票为 `spec_review`，有未关闭实施票为 `development`，全部票据完成则为 `completion_check`。
- 首次实施因 Agent 项目名冲突失败后，用户删除 Agent 项目并清空宿主工作流数据（flow runs 被清理）。此时 `latest_runs_for_project` 找不到该需求的任何 run，deck 里仍保留已创建的 spec/未关闭票据，需求因此落入 `development`，页面显示“开发中”，但 `flow_active=false` 且没有任何执行中的会话。
- 现有 `derive` 只在最近 run 状态为 `failed`/`cancelled` 时覆盖为 `stopped_failed`；run 记录整体缺失时没有等价处理，导致 UI 误以为需求仍在实施，且主操作按钮语义不清。

## Decision

- `latest_runs_for_project` 返回可区分“宿主查询成功但没有该需求的 run”和“宿主查询失败”的结果。仅当查询成功、需求有 effort 且不属于 completed/blocked、没有活跃 run、也没有该需求的任何最近 run 时，若 deck 派生状态是活动阶段（`requirement_breaking` / `g1` / `prototype` / `g2` / `spec_review` / `development`），将其覆盖为 `stopped_failed`，并写入合成 `flow_error`：`status:"missing"`、`stop_source:"flow"`、`message:"流程数据不存在（可能已被清理），请重新启动流程"`，run 字段为 null。
- `pending`（未实施）、`blocked`、`completed` 与 `completion_check` 不覆盖：前两者不是活动流程，完成核对保留现有“由 deck 票全部完成派生并可手动启动完成核对”的行为；`completion_check` 的既有测试契约不变。若宿主流表失败，继续保持旧的 deck 派生结果，不把暂时不可用误判为流程丢失。
- 不自动删除需求、effort、spec 或票据；不修改 deck 事实源。用户点击“重新启动流程”沿用现有 `wb_requirements_implement` 的 start_stage 选择（已有规格/票据且 G2 已确认时从开发续跑，否则从需求阶段重来），并对陈旧票据/执行记录走既有对账与重派逻辑。

## Verification

- 新增 WebXUI workbench 测试：有 spec 和未关闭票据、无任何 run 的需求派生出 `stopped_failed`、`flow_active=false`、`flow_error.status="missing"` 与可操作提示；随后 `wb_requirements_implement` 能重新启动 run。
- 既有 failed/cancelled run 错误映射、`completion_check` 派生与实现测试保持不变；运行 `cd plugins/webxui && cargo test --offline`、`node scripts/workbench-ui-test.mjs`（若环境具备 Node 依赖）、`git diff --check`。
- 验证结果（2026-12-30）：新增 `missing_flow_runs_mark_open_requirement_stopped_failed_and_retry_starts_new_run` 通过；`plugins/webxui` 串行全量 189 passed（并行全量下两个既有的 `dev_run` 时序用例因等待窗口超时失败，单独复跑和串行全量均通过）；`git diff --check` 通过。
