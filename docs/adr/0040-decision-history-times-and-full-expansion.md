# ADR-0040：待办历史显示时间并展开全部历史详情

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/package/payload/web/{workbench-view.mjs,workbench-model.mjs,workbench.css}`、`scripts/workbench-ui-test.mjs`

## 背景

用户要求待办历史能显示时间并展开查看细节（图 2）。当前历史项只有带 `questions` 的 Decision 可展开答案选项；审批类历史（没有 questions）只渲染一行标题，不能展开；历史/待处理项也不显示时间。

## 事实

- `wb_decisions_list` 返回完整 Decision 行：`created_at_ms`、`updated_at_ms`、`resolution{source,rationale,at_ms,confidence}`、`status`、`source`、`resolver`、`answer`、`question_reason`、`questions`、`tool_name/tool_target/tool_arguments_summary`、`links`、`ai_recommendation`、`history[{revision,status,at_ms,source,reason}]`。
- `workbench-view.mjs::renderDecisionItem`：pending 项显示标题/工具/建议/问题表单；非 pending 且 `questions` 为空直接 return；只有有 questions 时创建 `createHistoryToggle` 按钮（`aria-expanded`/`aria-controls`）。展开体只渲染各题只读选项。
- `workbench-model.mjs::decisionStatusLabel` 只给审批类 resolved 的 approve/deny 特判文案；`selectedQuestionOptions` 已有。
- 目前没有工作台通用的本地时间格式化/历史时间纯函数；CSS 没有历史详情字段/时间线/原始 JSON 样式。
- 前端测试为 Node 纯逻辑 `scripts/workbench-ui-test.mjs`；view 的 DOM 由浏览器冒烟验证，本次改动补纯模型断言。

## 决策

1. `workbench-model.mjs` 新增纯函数：
   - `formatLocalTimestamp(ms)`：浏览器本地时间 `YYYY-MM-DD HH:mm:ss`，用于显示与 `title`；
   - `decisionTimes(decision)`：创建时间取 `created_at_ms`；非 pending 处理时间优先 `resolution.at_ms`，其次最后一条 `history[].at_ms`，再 `updated_at_ms`；pending 没有处理时间；
   - `decisionAnswerSummary(decision)`：多题 answers 用题目标题 + 选项 label，单选/审批/自由文本取选项 label 或 `answer.value`/`answer.free_text`，用于展开面板“答案”字段。
2. 所有待办项（pending 与历史）显示时间行：历史项 `创建 … · 已处理 …`（已取消/已批准等状态文案用现有 status），pending 项只显示 `创建 …`；时间 `title` 为完整本地时间。
3. 所有非 pending 项（含没有 questions 的审批类）整行标题改为原生 `button`，带 `aria-expanded`/`aria-controls`；默认折叠，点击切换；原 `questions` 只读选项保留并纳入同一个展开面板。
4. 展开面板内容：
   - 问题、`question_reason`、状态、来源、处理来源（resolution.source）/resolver、处理理由（resolution.rationale）、置信度、创建/处理时间、答案摘要、工具 `tool_name/tool_target/tool_arguments_summary`、AI 建议、`links`、完整 `history` 时间线（revision/status/at_ms/source/reason）、各题只读选项；默认折叠的原始 JSON `<details>`；
   - 空字段显示 `—` 或省略；不持久化展开状态（刷新后默认折叠）。
5. CSS 新增历史时间/详情字段/时间线/原始 JSON 样式，只用现有 design tokens；不改后端、不改 Decision 数据结构。
6. 版本只升 WebXUI；前端规范（原生 button、token、无新定时器/轮询）遵守。

## 取舍

- 历史项不再按“有无 questions”区分可展开性：所有非 pending 都可展开，审批类能看到具体 exec 命令摘要与决策来源。
- 时间显示只做本地绝对时间到秒，不做相对时间/时区切换；title 同值保证可读。
- 原始 JSON 默认折叠，避免长字段撑开列表。

## Implementation

- 实施分支 `feat/138`（#138）；WebXUI 0.3.176（仅前端资产）。
- `workbench-model.mjs` 新增 `formatLocalTimestamp`、`decisionTimes`、`decisionAnswerSummary` 纯函数。
- `workbench-view.mjs`：所有待办项显示时间行（历史创建+处理、pending 创建）；所有非 pending 项用原生 button `createHistoryToggle` 展开/收起（`aria-expanded`/`aria-controls`），默认折叠；展开面板 `renderDecisionHistoryBody` 统一渲染各题只读选项、详情字段（问题/原因/状态/来源/resolver/理由/置信度/创建处理时间/答案/工具/参数摘要/AI 建议/links）、history 时间线、默认折叠原始 JSON；审批类无 questions 也显示“详情”徽标与面板。
- `workbench.css` 增加时间行、详情字段、时间线、原始 JSON 样式（只用现有 tokens）。
- `scripts/workbench-ui-test.mjs` 新增时间/回退/答案摘要断言，**19 passed**。

## Verification

- `node scripts/workbench-ui-test.mjs`：**19 passed**；`node --check` model/view 通过。
- WebXUI 全量 `cargo test`：**237 passed**（本轮仅前端资产）。
- 真实宿主：部署 0.3.176 后静态资产检查通过（安装目录包含 formatLocalTimestamp/decisionTimes/decisionAnswerSummary、renderDecisionHistoryBody/appendHistoryTimeline、`.wb-history-details` 样式）；页面刷新目视由用户确认（无自动化浏览器截图测试）。
- 限制：不持久化展开状态；时间显示为浏览器本地时间到秒；无新轮询/定时器；无后端变更。
