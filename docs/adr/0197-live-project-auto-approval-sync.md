# ADR-0197：项目设置变更同步到运行中的托管策略

- 状态：Accepted（2027-01-02）。票 #292。
- 关联事实：`plugins/webxui/src/workbench/store.rs`（`auto_approval_get/set`）、`plugins/webxui/src/workbench/mod.rs`、`plugins/webxui/src/workbench/agent_host.rs`、`plugins/agent/src/plugin/managed/{state,worker,gate,attempt}.rs`、`plugins/agent/src/plugin/dispatch.rs`、`plugins/agent/package/manifest.json`；基础策略语义见 ADR-0187 §4、ADR-0190。

## 背景与事实

- `webxui.workbench.delivery` 的 `delivery_policy` task 在 run 开始时调用 `wb_project_auto_approval_get` 一次，把返回的 `auto_approval` 作为每个 `managed_turn` 节点的固定 `policy` 输入。Agent Worker 在首个 Attempt 规范化后写入 `worker_context.managed.policy`，后续 Attempt 沿用（ADR-0187）。
- 本机 DeckCraft（project `proj-c3013f809f1d`，run `run-1798831779492-0`）实测：run 于 2027-01-02 03:29:39 启动，当时 `delivery_policy` 节点输出 `tools.auto_approve=false`；项目设置于 04:16:19 保存为 `true`，但当前 WorkUnit 的 `managed-worker.json` policy 与 flow `require` 输入仍是 `false`。之后 Attempt 8/9 及 pending `13-a1`（`deck_issue_patch`，与 `approval_grants` 无关）继续按旧快照进入人工审批。设置当前值本身正确（`wb_project_auto_approval_get` 返回 true）。
- `ApprovalBridge` 对托管会话使用 `ManagedApprovalGate`（`gate.rs`），gate 的自动批准只读构造时传入的 `policy.tools.auto_approve`；保存项目设置没有通向运行中 Agent Worker/ gate 的同步路径。

## 决策

1. **新增 Agent 能力 `managed_policy_update`**：输入 `{workspace, auto_approval}`。Agent 校验 `auto_approval` 形状后，扫描 `managed-worker.json` 中 workspace 位于该项目根（含其下 worktree）且未终态（`completed`/`failed`/`cancelled` 之外）的 WorkUnit，更新其 `policy`（保留已有 `stage`），立即持久化；并对当前已注册的受管 gate 更新 `tools.auto_approve`，使正在执行的 Attempt 后续遇到的新工具调用也按新开关判定。已处于 pending 的 flow Request 不变，仍由操作员回答（Agent/插件无权代答 operator Request）。
2. **WebXUI 同步入口**：`wb_project_auto_approval_set` 保存成功后调用 `agent.managed_policy_update`（带项目工作区与规范化后的 `auto_approval`）；`wb_project_auto_approval_get` 读取后也做同样的 best-effort 同步，覆盖 flow 启动/设置页读取时 Agent 尚未拿到最新设置的情况。同步失败不回滚设置保存、不阻止读取，在响应中记录 `managed_policy_sync_error`（以及成功时的 `managed_policy_sync`），避免把 Agent 暂时不可用变成设置无法保存。
3. **本地策略优先于旧 flow 快照**：`ManagedWorkUnit::apply_snapshot` 只在本地 `policy` 为空时采用 flow `worker_context.managed.policy`。这样运行中由 `managed_policy_update` 写入的新策略不会被同一 WorkUnit 的旧 `$from` 快照覆盖；本地状态丢失时仍可用 flow 快照恢复。后续 Attempt 正常用更新后的 policy；flow 的 `gate`/`prompt`/`session` 字段不变。
4. **不代答既有审批**：切换自动审批不会伪造 operator 对已在待办中的 approval 的回答，也不把历史已拒绝/已批准记录改写；新设置从当前 attempted 后续工具判定和下一次 Attempt 起生效。question 自动回答的阶段变更同样从下一次 Attempt 生效（正在进行的 Attempt 的 runner policy 是 attempt 局部快照）。
5. `managed_policy_update` 是 `agent.*` 宿主能力，Agent 模型侧宿主工具目录已统一禁用 `agent.*`，因此不会被模型直接调用来绕过审批；只供受信宿主/插件调用。不改变普通用户手工会话的 `ApprovalBridge` 策略。

## 取舍

- 不把 `auto_approval` 写入工作区 `.workbench/project.json` 或工作区文件：那会让工作区内容直接影响安全策略；仍以宿主侧 WebXUI 项目注册记录为事实源，经受信插件调用同步。
- 不自动批准已经生成并展示在待办中的旧审批请求：Request 的答案语义属于 operator，自动切换设置不应伪造人工决定；本次修复只保证后续不再按旧开关误发。用户可先对当前 pending 批准/拒绝一次，之后的工具审批按新设置自动处理。
- WebXUI → Agent 的同步是 best-effort：Agent 暂时不可用时设置仍保存，响应带同步错误；设置（重新读取/重新保存）或 Agent 恢复后的下一次 get/set 会再次同步。flow 仍持有 WorkUnit input 的旧 policy 副本，用于恢复时仅作 fallback；本地状态存在时本地优先。
- 只改 Agent/WebXUI 同步，不改变 flow Worker 协议、Request schema、答案/幂等语义与题目自动回答判定逻辑。

## 验证方式

- Agent managed 测试：用 `managed_policy_update` 把等待中的 WorkUnit 策略从 `auto_approve=false` 更新为 true 后，publish 的/下一次 Attempt 的新工具调用不再产生 approval Request；本地 policy 不被旧 snapshot 覆盖；已 pending 的 Request 不被自动回答；无匹配 workspace 或非法参数不修改状态。
- WebXUI Rust 测试：`wb_project_auto_approval_set` 保存后向 Agent 发送 `managed_policy_update`（含工作区与规范化策略）；`wb_project_auto_approval_get` 也同步；Agent 失败时设置仍成功并返回 `managed_policy_sync_error`。
- 真实宿主：部署后读取项目设置触发同步，确认当前等待中的 WorkUnit 的 `managed-worker.json.policy.tools.auto_approve=true`；批准当前 pending `13-a1` 一次，验证后续工具调用不再进入待办；不修改用户问题待办。

## 实现事实（#292）

- Agent：`plugins/agent/src/plugin/managed/worker.rs` 新增 `managed_policy_update_capability`，按 `workspace`（`compare_key` + 项目根/子目录前缀匹配）扫描未终态 WorkUnit，保留原 `policy.stage` 写入新 policy、更新 `managed-worker.json`，并对匹配 session 的活动 `ManagedApprovalGate` 调 `set_auto_approve(tools.auto_approve)`；`gate.rs` 的 `policy` 字段改为 `AtomicBool auto_approve`；`state.rs::apply_snapshot` 仅当本地 `policy` 为空时采用 flow 快照 policy。新增能力已加入 `CAPABILITIES`、dispatch 与 manifest（`managed_policy_update`，effect write）。
- WebXUI：`workbench/mod.rs` 的 `wb_project_auto_approval_get` 与 `wb_project_auto_approval_set` 在读取/保存后调用 `attach_managed_policy_sync` → `agent.managed_policy_update {workspace, auto_approval}`；成功写入 `managed_policy_sync`，失败写入 `managed_policy_sync_error`（不改变设置结果）。测试 `FakeAgent` 支持该能力并新增 `project_auto_approval_syncs_running_managed_policies_to_agent`。
- 测试：Agent `cargo test --offline --bin agent -- --test-threads=1` 首次（含新测试）**252 passed / 0 failed**（新增 `managed_policy_update_applies_to_waiting_unit`：等待中策略更新后，第二次不同参数工具调用不再产生 approval Request）；后续全量重跑命中既有 `interaction_questions_are_pending_by_session_and_answer_via_chat` 时序 flake（单测复跑通过，属既有基线）；`git diff --check` 通过。WebXUI `cargo test --offline -- --test-threads=1` **202 passed / 0 failed**（含新同步测试与既有自动审批读写/校验测试）。
- 真实宿主（2027-01-02，部署 merge `f18b702` 后 Agent 0.41.153 / WebXUI 0.3.211，安装二进制与 main 构建哈希一致）：调用 `webxui.wb_project_auto_approval_get` 返回 `managed_policy_sync={ok:true, updated_units:1, work_unit_ids:["wu-run-1798831779492-0:require:1"]}`；`managed-worker.json` 中该 WorkUnit `policy.tools.auto_approve=true`、`stage` 仍为 `requirement`。原 pending `13-a1`（`deck_issue_patch`）通过 `flow answer` 一次性批准后，Agent 按批准参数执行并继续完成需求/规格修订（更新 map/spec），**没有产生新的工具 approval Request**；随后仅出现预期的 G1 人工 gate `14-gate`（`kind=gate`，未自动回答）。
