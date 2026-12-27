# ADR-0037：插件重启后恢复 dev-run 后台任务与 dev_wait 流程

- 状态：Proposed（2026-12-27；实施票待开）
- 关联：ADR-0032（开发失败恢复入口）、ADR-0035（重试复用 retry_turn）、`plugins/webxui/src/workbench/{dev,agent,tasks,mod}.rs`

## 背景

用户在 WebXUI 待办中重试当前失败票据后，流程停在 `dev_wait`（等待信号 `development.done`），`dev_run` 已成功返回 `{accepted:true, task_id:"bg-..."}`，但后续没有任何 `development.done`，界面显示暂停且不执行。需要确认为什么重试没有重新驱动开发执行。

## 事实（现场与代码）

- 现场：
  - 活跃 run `run-1798365452661-1` 自 `2026-12-27T09:57:32Z` 起 `status=paused, pause_reason=wait, pause_node=dev_wait`；flow 节点 `dev_wait` 等待信号 `development.done`（timeout 7200s）。
  - `wb_tasks_list` 中该 run 的 `workbench.dev-run` 任务 `bg-1798365452974-2`（key `dev-run:run-1798365452661-1:1798365452974`，创建于流程启动时）状态为 `interrupted`，error 为 `plugin restarted before the task finished`（2026-12-27 部署/重启 webxui 时被中断）。
  - `exec-c2837fadc455` 仍为 failed；失败 Decision `dec-cd929bd4b1ab` 在 2026-12-27T10:46:50Z 左右被解决为 `retry`，`handle_failure_decision` 返回 `{action:"retry", started:false, requeued:true, reason:"active_run", run_id:"run-1798365452661-1"}`；它只把票据重新排队并 `notify_wake()`，没有重启 dev_run 后台任务。
- 代码事实：
  - `plugins/webxui/package/workbench-flows/workbench.pipeline.json`：`dev_run`（`webxui.wb_dev_run@0`）是 `task` 节点，返回 `accepted + task_id` 后 flow 进入 `dev_wait` 等待 `development.done`；真正派票和发信号的是 `dev.rs::run` 的后台任务。
  - `dev.rs::run` 每次启动创建 `workbench.dev-run` 任务，`task_key` 为 `dev-run:<run_id>:<now_ms>`；循环内 `dev_tick_for` 派票、检查 `awaiting_failure_decision`，结束时向 `run_id` 发 `development.done`。插件重启时 `BackgroundRuntime` 会把未完成任务标为 interrupted，内存循环已停止。
  - 启动恢复 `agent.rs::recover_watches` 只遍历 `status=open` 的 execution 记录（agent/审批/交互 watcher），不会恢复 `workbench.dev-run` 任务；`main.rs` 启动线程只调用 `recover_watches` 与 flow 同步。
  - `mod.rs::handle_failure_decision` 在 `active_run_for(...)` 命中时只重排队/唤醒并返回；没有检查该 run 的 `dev_run` 任务是否仍存活。
  - `Workbench` 可访问 `peer`（`host_flow_run`/`tasks_list`），但恢复函数目前没有接收通用 `FlowHost`；测试替身可用 `FlowHost`。

## 决策

1. **新增 dev-run 任务恢复能力**（`dev.rs`，供启动线程与 Decision 解决复用）：
   - `ensure_dev_run_for_run(workbench, host, run_id)`：加进程内互斥锁后先查是否已有 `kind=workbench.dev-run` 且 `state=running`、`idempotency_key` 以 `dev-run:<run_id>:` 开头的任务；有则跳过；否则 `host.get_run` 读取权威 run，仅当仍是非停止的 `status=paused` 且 `pause_node=dev_wait` 时，用 run input 的 `project_id/requirement_id/effort` 调用 `dev::run`（与 flow 节点同样参数 `interval_ms=15000,max_rounds=28800`）重新拉起任务；返回 `{run_id,task_id,state}` 或 `None`。
   - `recover_dev_runs(workbench, host)`：用 `host.list_runs` 列出 `webxui.workbench.pipeline` 的 run，对状态为 `paused` 的 run 调 `ensure_dev_run_for_run`，汇总 recovered/skipped；不自动解决 Decision、不改 run 状态。
2. **两个触发点**：
   - 启动：`main.rs` 新增后台恢复线程（与现有 flow 同步/recover_watches 类似，peer 就绪前重试），调用 `workbench::recover_dev_runs`，打印恢复结果；保证插件重启后暂停在 `dev_wait` 的旧 run 重新有 dev_run 任务（任务会等待 pending failure Decision，或直接派票/发 `development.done`）。
   - Decision 解决：`handle_failure_decision` 在 `active_run` 分支重排队后调用 `ensure_dev_run_for_run`，若旧任务缺失则立即拉起并把 `dev_run` 信息写入 `failure_action`；即使启动恢复线程尚未跑到或失败，解决 Decision 也不会留下无任务等待的 flow。
   - 互斥锁 + 运行任务前缀检查避免启动恢复与 Decision 解决同时创建重复 dev-run；`dev::run` 原有任务 key 语义不变。
3. **不自动重发/不改变重试语义**：恢复的 dev_run 沿用 `dev_tick_for` → 失败 Decision 等待/票据派发 → `retry_turn`（ADR-0035）；不修改 `development.done` 信号格式与 flow `dev_wait` 超时；不替用户自动解决 pending Decision。
4. **范围限定**：只恢复 `webxui.workbench.pipeline` 且暂停在 `dev_wait` 的 active run；其他阶段（requirement/prototype/spec 的 wait/审批/watch）继续走既有 `recover_watches`；已被停止/终态/interrupted 的 run 不恢复；已存在 running dev-run 任务不重复启动。
5. **测试**：
   - `recover_dev_runs`：存在 paused+dev_wait+无 running 任务时启动 1 个 dev-run 任务；重复调用不重复启动；paused 其它 pause_node（如 gate）不启动；terminal/interrupted run 不启动；无项目/输入缺失时 skipped。
   - `handle_failure_decision` active-run 分支：run 暂停 dev_wait 时解决 retry 会启动 dev-run 并返回 `dev_run`；run 暂停其它节点时不启动（保持原行为）。
   - webxui 全量 `cargo test`；真实宿主部署验证当前/临时 paused dev_wait 场景恢复、任务 running、`development.done` 驱动或等待 Decision 恢复。

## 取舍

- 采用“按 run_id 扫描 + 有/无运行任务判定”而不是修改 flow 定义或让 `dev_wait` 超时后自动重试：超时 7200s 太久且丢失信号根因，扫描恢复能立即接上等待中的 wait 节点。
- 恢复任务不带业务幂等结果：`dev::run` 会重新挂到原 `run_id`，通过现有 execution/ticket 幂等与 running 检查避免重复派票；若原任务其实仍在运行（同进程），前缀检查与互斥锁避免重复。
- 不杀/不重建正在运行的 run；不自动恢复被用户取消或已 failed 的 flow。

## Implementation

待实施后回写。

## Verification

待实施后回写。
