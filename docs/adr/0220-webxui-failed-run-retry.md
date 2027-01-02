# 0220 WebXUI 失败需求在同一 run 上从失败节点继续

- 日期：2027-01-03
- 状态：Accepted
- 关联 issue：#319
- 关联代码：`plugins/webxui/src/workbench/flows.rs`、`requirements.rs`、`plugins/webxui/src/main.rs`、`plugins/webxui/package/payload/web/workbench.js`、`workbench-model.mjs`、`workbench-requirements.mjs`

## 背景与事实

- 现场：PdfCraft 失败需求 `req-0001` 的旧 run `run-1798903374007-0` 在 `dev_check` failed（#06/#07 仍 open）。需求页「重新启动全链路流程」按钮调用 `workbench.js::startRequirementFlow` → `wb_delivery_start`，该函数总是 `host.start_run` 新建整条 delivery run；新 run `run-1798910549146-0` 从 require 开始，生成新的 require 托管会话 `session-1798910550252611800` 和新的 G1 门禁。用户期望继续旧 run 的 dev/#06，而不是重新走需求/G1。
- 宿主已有恢复能力：`flow.runs.retry`（插件能力 `svcd.flow_run_retry {id, node}`，host 0.2.22 已注册）只接受 failed run 的顶层失败节点，通过 `RunRetried` 重置该节点及下游，已成功节点不重跑。
- WebXUI 缺口：
  - `FlowHost` trait 未暴露 `retry_run`，`PeerFlowHost` 没有调用 `svcd.flow_run_retry`。
  - `requirements::flow_run_view` 不返回 failed node；`run_action` 仅支持 pause/continue/cancel 且要求 active run；前端 `startRequirementFlow` 不区分 failed/cancelled，一律 `wb_delivery_start`。
  - 需求 `status=stopped_failed` 同时代表 `flow_error.status=failed` 与 `cancelled`；cancelled 没有 failed node、不能被 `flow.runs.retry` 续跑，必须重新启动。
- 边界：旧 run 的 `dev` 已因 #314 旧恢复缺陷提前 succeeded，failed 节点是 `dev_check`；因此仅做 failed-node retry 不会自动回到 #06，需要后续单独修复该 run 的数据（或先完成剩余票再重试 dev_check）。本条只修通用恢复逻辑，不把“新建 run”伪装成继续。

## 决策

1. `FlowHost` 新增 `retry_run`；`PeerFlowHost` 调 `svcd.flow_run_retry`，错误信息带“重试 flow run 失败”。
2. `flow_run_view` 增加 `failed_node`：按交付步骤/节点定义顺序，从 run.nodes 中取第一个 `state=failed` 的顶层节点；同时保留 step 状态与 current_step。RunView 对 failed run 暴露 `retry` 动作「重试失败节点」。
3. `wb_requirement_run_action` 增加 `action=retry`：读取需求最新 run，校验属于该需求且 `status=failed`，必须有失败顶层节点，调用 `host.retry_run({id: run_id, node: failed_node})`，返回 run_id/node/action；不改动已完成节点，不新建 run。pause/continue/cancel 保持原 active run 语义；cancelled run 的 retry 返回明确错误。
4. 前端：
   - `requirementRetryControl`：`stopped_failed` 且 `flow_error.status=failed` 且有 `flow_run.failed_node` 时，label「继续全链路流程」，title「从失败节点 `<node>` 继续当前流程；已完成阶段不重跑」；cancelled 或无法定位失败节点仍为「重新启动全链路流程」。
   - `startRequirementFlow`：failed 且有 failed_node 时调用 `wb_requirement_run_action {action:"retry"}` 并刷新；否则维持 `wb_delivery_start`（pending/取消）。RunView 的 retry 动作走同一个 `run_action`。

## 取舍

- 不把 failed-run 的“继续”实现成新的 `wb_delivery_start`：这会从需求/G1 重跑并创建新会话，丢失失败阶段进度，正是本次现场问题。
- 不重新实现恢复引擎：复用宿主 `flow.runs.retry` 的失败节点重跑语义，减少双事实源。
- 不在本轮做“按阶段回退”或“强制复用旧 dev WorkUnit/session”：那是比 failed-node retry 更大的 flow/Agent 行为变更；当前先保证失败 run 不新建、错误提示诚实。旧数据用单独修复处理。

## 验证方式

- Rust：`flow_run_view` failed 用例断言 `failed_node`；FakeHost 新增 `retry_run` 记录，新增 `wb_requirement_run_action {action:"retry"}` 调同 run 失败节点的用例；cancelled/无失败节点返回明确错误；现有 pause/continue/cancel 用例保持通过。
- JS：`workbench-ui-test.mjs` 断言 failed 且含 failed_node 时 label 为「继续全链路流程」、cancelled 仍为「重新启动全链路流程」、`flowRunActions` 对 failed 给出 retry 动作、`startRequirementFlow` 对 failed 走 retry action。
- 版本 bump、构建安装 WebXUI；不新建 run 可通过真实需求失败 run 的后续数据修复一起验证。

## 实现事实（2027-01-03）

- `plugins/webxui/src/workbench/flows.rs`：`FlowHost` 新增 `retry_run`；`main.rs` 的 `PeerFlowHost` 调 `svcd.flow_run_retry`。
- `plugins/webxui/src/workbench/requirements.rs`：`flow_run_view` 增加 `failed_node`（按 `FLOW_STEPS` 的顶层节点顺序找第一个 failed）；新增 `action=retry` 分支：读取需求最新 run（`latest_runs_for_project`），校验归属和 `status=failed`，定位失败节点后调 `host.retry_run({id, node})`，返回 `{accepted, run_id, action:"retry", node}`；pause/continue/cancel 仍走 active run。
- `plugins/webxui/package/payload/web/workbench-model.mjs`：`requirementRetryControl` 对可重试 failed run 返回 label「继续全链路流程」、`retry:true`、title 含失败节点；cancelled/无 failed_node 保留「重新启动全链路流程」。`flowRunActions` 对 failed run 给出 `retry` 动作「重试失败节点」。
- `plugins/webxui/package/payload/web/workbench.js`：`startRequirementFlow` 在 `flow_run.status=failed && flow_run.failed_node` 时调用 `wb_requirement_run_action {action:"retry"}`，否则才 `wb_delivery_start`；RunView 的 retry 动作复用 `runRequirementAction`。
- 版本/文档：WebXUI **0.3.225**；新增 ADR-0220，更新 WebXUI README、runbook、changelog。

## 验证记录

- Rust：`cargo test --offline requirement_run_action` 2 passed（新增 failed-run 失败节点重试用例 + 既有 pause/continue/cancel）；全量 `--test-threads=1` 在设置 `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.longpaths GIT_CONFIG_VALUE_0=true` 后 **235 passed / 0 failed**（未设置时 Windows 测试临时路径过长会让 worktree 用例 `Filename too long`，属环境路径问题）。`flow_run_view` 用例断言 failed_node=proto。
- JS：`workbench-ui-test.mjs` **54 tests passed**（新增 failed retry label/retry 字段/cancelled 对照/flowRunActions retry 动作/启动函数走 retry 的静态断言）；`node --check` 通过。
