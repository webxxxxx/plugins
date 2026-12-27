# ADR-0064：待办“跳过”状态

- 状态：Accepted（2026-12-27；实施票 [#162](https://github.com/webxxxxx/plugins/issues/162)）
- 关联：`plugins/webxui/src/workbench/decisions.rs`、`plugins/webxui/src/workbench/{mod,agent}.rs`、`plugins/webxui/package/payload/web/workbench-{view,model}.mjs`、`workbench.js`、`workbench.css`

## 背景

待办抽屉里有些 pending Decision 已无处理价值（旧的 gate、过期问题、收尾噪声），但当前只有“提交”选项；用户希望有一个“跳过”操作，表示忽略这条待办，并让它从当前待办消失、在历史中显示为“已跳过”。

## 事实

- Decision 状态机当前为 `pending → resolved | cancelled`（`decisions.rs` 顶部注释与 `cancel()`）；历史筛选把所有 `status != pending` 的记录当历史，列表/计数按状态统计。
- UI pending 卡片只在 `renderResolveAction` 渲染“提交”按钮；`decisionHandlers` 只有 `onResolve`；model `STATUS_LABELS` 只有 pending/resolved/cancelled。
- `find_interaction_group_decision` 只承认 pending/resolved 的 agent.question；如果跳过/取消后仍被 pending interaction 命中，下一次 `interaction_check` 会重新创建 Decision。
- `cancel()` 会把状态写为 cancelled 并提交工作区；对于取消失败 Decision，`cancel_decision` 还会触发 worktree 清理。

## 决策

1. 新增 `skipped` 状态与能力 `wb_decisions_skip`：校验 pending，写 `status="skipped"`、revision/updated_at/history（status=skipped, source, reason），提交工作区；不触发 worktree 清理，不自动回答或推进 flow/agent。
2. `decisions::counts` 增加 skipped；`list(history)`/历史计数天然包含 skipped；`find_interaction_group_decision` 把 skipped 视为已存在终态，`interaction_check` 返回 `decision_skipped`，避免已跳过的 agent 提问被下一轮对账重新创建。
3. UI：pending 决策操作区增加“跳过”按钮（次级按钮），`workbench.js` 调 `wb_decisions_skip` 后刷新；历史列表徽标/时间/详情显示“已跳过”；model `STATUS_LABELS.skipped='已跳过'`；保留历史详情与时间线。
4. 测试：decisions skip 状态/历史/计数/reopen 后行为；已跳过的 agent.question 不被 interaction_check 重建；workbench-ui 静态断言按钮/状态标签/能力调用；发布只升 webxui。

## 取舍

- 跳过是“忽略待办”的管理动作，不等价于回答/取消：Flow gate 仍停在暂停状态，agent 会话仍可能等用户；需要推进流程时仍应回答或取消。`cancel` 语义保持不变（失败 Decision 的取消仍清理 worktree）。

## Implementation

- 实施分支 `fix/162`；`decisions.rs` 新增 `skip()`（pending→skipped，history source/reason，提交工作区）与 counts.skipped；`workbench` 新增 `wb_decisions_skip` 能力（manifest/main/CAPABILITIES/dispatch），跳过不清理 worktree。
- `find_interaction_group_decision` 识别 skipped 终态，`interaction_check` 返回 `decision_skipped`，防止已跳过的 agent 提问在后续对账重新创建。
- UI：pending 决策卡片增加“跳过”按钮并调用 `wb_decisions_skip`；`STATUS_LABELS` 增加 `skipped='已跳过'`；历史徽标/时间线/详情显示已跳过；跳过徽标使用 muted 色。
- 测试：decisions skip 状态/历史/计数/reopen；跳过后的 agent.question 不被对账重建；workbench-ui 静态断言新增 1 条（30 passed）。

## Verification

- webxui 全量 `cargo test`：**251 passed**（新增 2 个 skip 回归用例）；workbench-ui：**30 passed**。
- 待部署后真实宿主验证跳过入口与历史显示。

