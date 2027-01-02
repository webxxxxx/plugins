# ADR-0202：开发集成前提交主工作区的票据元数据

- 状态：Accepted（2027-01-02）。票 #297。相关 ADR：0190、0198、0201。
- 关联事实：`plugins/webxui/package/workbench-flows/workbench.delivery.json` 的 `dev → integrate` 边、`webxui.wb_flow_main_commit@0`、`workbench::delivery.rs`、`requirements.rs` 的步骤条节点表。

## 背景与事实

- 2027-01-02 的 run `run-1798861256506-3` 在按票修复重试后完成 dev：
  - 8 张 DeckCraft 实施票全部关闭（`.scratch/deckcraft-req-0001/issues/*.md`）；Agent 的票据关闭通过 deck 工具写项目主工作区，而不是开发共享 worktree。
  - dev worktree 已提交全部代码改动、工作树干净。
  - 随后的 `integrate` activity 失败，Request 描述为 `activity_failed — 主工作区有未提交改动，不能执行 worktree 集成`。
  - 主工作区当时只有 8 个 `.scratch/.../issues/*.md` 的 `status: closed` 与关闭证据评论未提交。
- 交付 flow 在 dev 之前有 `commit`（`wb_flow_main_commit`）提交需求/prototype/tickets；dev 期间 Agent 关闭票据会再次改主工作区，但 `dev` 后直接进入 `integrate`，没有再次提交这批主工作区元数据。
- 手工在 DeckCraft 主工作区提交这批票据元数据（`552fdfb`）后，integrate 的 recovery retry 成功，run 进入 `quality`。因此这是可复现的流程缺口，不是工作树代码问题。

## 决策

1. 在 `dev` 与 `integrate` 之间新增 `dev_commit` activity，使用既有 `webxui.wb_flow_main_commit@0`，只提交项目主工作区当前全部改动（`git add -A + commit`，无改动幂等），消息包含 requirement id：`chore: record development tickets <requirement_id> before integration`。
2. 更新 flow 回归测试断言 `dev → dev_commit → integrate` 顺序；`requirements.rs` 的“开发与集成”步骤条节点表加入 `dev_commit`。
3. 保持 `integrate` 的主工作区干净门禁不变；不修改 worktree 集成逻辑，不放宽脏工作树检查，不在 flow 之外自动执行 git 操作。
4. 处理范围仅限 `.scratch` 等主工作区元数据在集成前的提交；原有 pre-dev `commit` 与后续 quality commit 行为不变。

## 取舍

- `wb_flow_main_commit` 提交主工作区全部改动，可能把用户同时写在主工作区的未预期改动一并提交；但 pre-dev `commit` 已采用同样语义，且开发阶段约定只写共享 worktree。要更严格可改为只提交票据目录，需要扩展该能力；当前保持与既有 flow 一致，避免静默改动语义。
- 现有运行中的 run 已固定旧 flow 定义，不会自动获得新节点；本次先人工提交票据元数据并继续当前 run，新 run 使用新定义。

## 验证方式

- flow 定义回归：存在 `dev_commit`，uses 为 `webxui.wb_flow_main_commit@0`，边为 `dev → dev_commit → integrate`；`flow.exe validate` 通过。
- WebXUI 全量测试通过；`requirements.rs` 步骤条相关测试通过。
- 真实证据：当前 run 的主工作区票据元数据提交后 integrate retry 成功；新节点的自动提交在后续新 run 上验证，不能用本次手动提交冒充节点已执行。

## 实现事实（#297）

- `workbench.delivery.json`：新增 `dev_commit`（`uses: webxui.wb_flow_main_commit@0`，提交消息 `chore: record development tickets <requirement_id> before integration`），边改为 `dev → dev_commit → integrate`；`integrate` 的干净工作区检查未改。
- `requirements.rs`：步骤条“开发与集成”节点表加入 `dev_commit`。flow 定义回归断言节点 uses 与两条无条件边；`flow.exe validate` 通过；WebXUI 全量测试 **203 passed**。
- 真实宿主（2027-01-02）：run `run-1798861256506-3` 的 dev 完成后主工作区只有 8 个票据文件脏（`status: closed` + 关闭证据评论），`integrate` 以“主工作区有未提交改动”失败并停在 recovery。手工在主工作区提交这 8 个文件（DeckCraft `552fdfb`）后，对 `recovery-attempt-att-wu-run-1798861256506-3:integrate:1:1` 提交 `retry`，integrate 成功、run 进入 `quality`。新 `dev_commit` 节点在后续新 run 上自动执行，本次当前 run 因 flow 定义已固定仍走人工提交，不能用它冒充节点已执行。
