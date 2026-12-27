# ADR-0052：修复 workbench-view 缺少 selectedQuestionOptions 导入

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/package/payload/web/workbench-view.mjs`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景

用户打开需求详情页时报错：`selectedQuestionOptions is not defined`。

## 事实

- `workbench-model.mjs` 导出 `selectedQuestionOptions`；`workbench-view.mjs` 在 `renderDecisionHistoryBody` 中调用 `selectedQuestionOptions(decision, question)`。
- `workbench-view.mjs` 顶部 import 了 `STATUS_LABELS, decisionAnswerSummary, decisionStatusLabel, decisionTimes, formatLocalTimestamp, ticketRows, ticketStatusTone`，**没有导入 `selectedQuestionOptions`**。需求详情页渲染流程会触发待办/历史渲染（`renderDecisions` → 历史项 → `renderDecisionHistoryBody`），从而抛 ReferenceError。
- `workbench-ui-test.mjs` 只单测了 `selectedQuestionOptions` 的模型行为，没有覆盖 view 模块导入完整性，因此未提前发现。

## 决策

1. 在 `workbench-view.mjs` 的 workbench-model import 中补 `selectedQuestionOptions`。
2. 在 `workbench-ui-test.mjs` 增加静态断言：读取 `workbench-view.mjs`，若源码使用 `selectedQuestionOptions(` 则 import 列表必须包含它（防止同类漏导入再次发生）。
3. 只升 WebXUI（0.3.186）；不改逻辑。

## Implementation

- 实施分支 `fix/151`（#150 票）；WebXUI 0.3.186。
- `workbench-view.mjs` 的 workbench-model import 补 `selectedQuestionOptions`。
- `workbench-ui-test.mjs` 新增 `workbench-view imports every model helper it calls` 断言（使用 `selectedQuestionOptions(` 时 import 必须包含）。

## Verification

- `workbench-ui-test.mjs`：**25 passed**；`node --check workbench-view.mjs` 通过。
- 真实宿主（2026-12-27，webxui 0.3.186 运行中）：安装资产 `payload/web/workbench-view.mjs` grep `selectedQuestionOptions` 命中 2 处（import + 调用），确认补丁已部署。
