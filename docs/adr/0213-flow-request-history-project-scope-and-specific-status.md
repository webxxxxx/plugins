# 0213 Flow 请求历史按项目过滤与具体状态标签

- 日期：2027-01-02
- 状态：Accepted
- 关联代码：`plugins/webxui/src/workbench/{flows.rs,mod.rs,tests.rs}`、`plugins/webxui/package/payload/web/workbench-requests-{controller,model,view}.mjs`、`plugins/webxui/package/payload/web/workbench.js`、`plugins/webxui/package/manifest.json`、`plugins/webxui/scripts/{workbench-requests-ui-test.mjs,flow-requests-smoke.mjs}`

## 背景

用户反馈两张截图：

1. 新建的 PdfCraft 项目只审批了 3 个问题，但「待办 → 历史 → Flow 请求」里出现很多别的请求（需求/构建/集成/开发恢复裁决、G4、其它工具审批等）。
2. 历史里关闭的工具审批请求组（`批准工具调用：exec`，状态「已关闭」）展开后显示「以下为 flow 投影的答案」和「（无答案）」；用户询问为什么无答案，并希望历史状态更具体（批准/拒绝/跳过/已处理等）。

当前事实：

- `workbench-requests-controller.mjs` 的 `doRefreshPending` 与 `doHistoryPage` 都直接调用宿主 `GET /api/v1/flow/requests`（`status=pending` / `status=all`），没有按项目或 run 过滤。宿主 `flow.requests.list` 支持 `run/flow/kind/provider/status/deadline/work_unit_id`，**不支持 project_id**；`row` 中也没有 project_id。
- 本机当前宿主共有 13 条请求：PdfCraft 当前 run `run-1798898971209-6` 有 1 组待处理 gate 与 3 个已解决问题；其余来自旧 run `run-1798861256506-3`（6 recovery、2 gate）、被取消的 triage run `run-1798892992183-5`（1 个 approval）与占用默认工作区/其它项目的历史。WebXUI 工作台没有区分当前项目，所以历史把这些全局记录（10 组）都展示了出来。
- 被取消的 triage 工具审批请求实际数据为 `kind=approval, status=cancelled, group_state=closed, answer=null`：请求组在流程取消时关闭，操作员从未提交批准/拒绝答案。前端 `readOnlyAnswerText` 和只读选项渲染在 `answer` 为空时回退成「（无答案）」，隐藏了真实状态；历史徽标使用组状态「已关闭」/「已处理」，没有按 `kind + answer/status` 映射具体结果。
- WebXUI 后端已有 `flows::active_runs_for_project(host, flow, project_id)`：通过宿主 `flow_runs_list` 取 run 列表，再 `get_run` 读取 `input.project_id` 匹配项目。当前只有 active 过滤版本，没有“当前项目的全部 run_id”接口。
- 工作台 `workbench.html?todo=1` 可在未选中项目时独立打开；该场景没有项目范围，应维持全局待办/历史（既有行渲染/冒烟测试依赖）。

## 决策

1. 后端新增只读能力 `wb_flow_request_scope {project_id}`：校验项目存在，分别列出 `webxui.workbench.delivery` 与 `webxui.workbench.bugfix` 的 run（含所有状态），按 `run.input.project_id == project_id` 过滤并返回 `{ "run_ids": [...] }`（去重）。复用/扩展 `flows` 的 run 过滤逻辑（`all_runs_for_project` 与现有 `active_runs_for_project` 共用列表+`get_run` 逻辑）；加入 manifest、main.rs 与 workbench::CAPABILITIES allowlist。
2. 前端 `createFlowRequestsController` 增加可选 `resolveRunScope`（异步返回 run_id 数组，或 `null` 表示不过滤）。`doRefreshPending` 与 `doHistoryPage` 在拉取前调用它，得到 scope 后用 `run_id` 过滤行；scope 为空数组时结果为空，不静默回退全局。读取 scope 失败按列表错误展示，不显示全局记录。
3. `workbench.js` 注入 `resolveRunScope`：`state.selected` 为空（独立 todo 页面）返回 `null`（保持全局）；有选中项目时调用 `wb_flow_request_scope` 返回 `run_ids`。`refreshPending/refreshHistory/refreshAll` 的每次刷新都会重新解析 scope，新启动或新完成的 run 会自动纳入；切换项目后按新项目过滤。
4. 只读答案展示：`readOnlyAnswerText` 与只读选项渲染在无 answer 时显示 `（未提交答案 · <具体状态>）`，不再显示「（无答案）」；已关闭/取消且整组无答案时，只读提示改为「该请求组已关闭，未提交答案」等明确文案。工具审批被取消时显示「已取消 / 未提交答案」，不伪装成有答案。
5. 历史状态具体化：
   - `approval`：`answer.decision=approve` → 已批准；`deny` → 已拒绝；`skip` → 已跳过。
   - `gate`：`approve` → 已批准；`rework` → 已返工；`deny` → 已拒绝。
   - `recovery`：`retry` → 已重试；`fail` → 已标记失败；`mark_success` → 已标记成功；`cancel` → 已取消。
   - `question`：有 answer → 已回答；无 answer 且 resolved → 已处理；`cancelled` → 已取消；`closed` → 已关闭。
   - 组状态标签：所有成员结果一致时用该结果；approval 组 approve/deny 混合 → 部分批准；其它混合 → 部分已处理。pending/open 仍为待处理。历史徽标按新标签着色（批准/回答/重试等 done；拒绝/失败 danger；返工/部分 warning；取消/关闭/跳过 neutral）。
6. 不改宿主 `flow.requests.list` 协议；不改待办提交/幂等逻辑；不改恢复标题中文化。未选中项目的独立 todo 视图保持全局；选中项目的工作台页面只显示该项目的 delivery/bugfix run 请求。

## 取舍

- 按项目 run 过滤会隐藏宿主中其它项目/旧项目的请求；这是用户期望的“当前项目历史”。若项目有多个历史 run（同项目重启/重试），它们都会包含在 scope 内，属于该项目历史。
- `wb_flow_request_scope` 每次刷新都会列出并 `get_run` 检查两个 WebXUI flow 的 run；本机数据量小，可接受；后续若 run 很多可加缓存/宿主过滤。
- “未提交答案 · 已取消”比“无答案”更准确地表达请求被流程取消；不是补造答案，不修改历史数据。
- 新建/已有请求的状态映射只在展示层派生，不改宿主存储与提交路径。

## 验证方式

- Rust 单测：`wb_flow_request_scope` 同时覆盖 delivery/bugfix run、按 project_id 过滤、排除其它项目 run；全量测试。
- `workbench-requests-ui-test.mjs`：更新/新增 outcome 标签断言（已批准/已拒绝/部分批准/已回答/已返工/已重试/已取消等）、无答案文案（视图相关由 smoke 覆盖）、controller scope 过滤（pending/history）、scope=null 不过滤、scope 变化后刷新。
- `flow-requests-smoke.mjs`：历史页全局模式仍正常；新增/更新取消审批无答案文案与具体状态断言；全量通过。
- `node --check`、JSON、`git diff --check`。
- 构建安装后真实宿主：PdfCraft 选中项目时历史只显示其当前 run 的 3 个问题（已回答），不显示旧 run/别的项目请求；独立 todo 页面仍保持全局；检查工具审批取消记录显示具体状态与未提交答案。

## 实现事实（#309）

- 后端：`flows.rs` 把 `active_runs_for_project` 的 run 列表/`get_run` 逻辑抽为 `runs_for_project(..., active_only)`，新增 `all_runs_for_project`；`workbench/mod.rs` 新增 `wb_flow_request_scope {project_id}`，分别遍历 `webxui.workbench.delivery` 与 `webxui.workbench.bugfix` 的 all runs，按 `input.project_id` 过滤并去重返回 `run_ids`；同步 manifest、main.rs 与 workbench::CAPABILITIES allowlist。
- 前端 controller：`createFlowRequestsController` 增加 `resolveRunScope`，`doRefreshPending`/`doHistoryPage` 每次刷新先解析 scope，再按 `run_id` 过滤行；`scopeRunIds=null` 不过滤（独立 todo 页）；scope 为空数组时列表为空。`workbench.js` 注入 resolver：无选中项目返回 null，否则调用 `wb_flow_request_scope`。
- 展示：`requestOutcomeLabel` 按 kind + answer/status 输出具体标签（approval 已批准/已拒绝/已跳过、gate 已批准/已返工、recovery 已重试/已标记失败/已标记成功/已取消、question 已回答/已处理/已取消/已关闭）；`groupOutcomeLabel` 统一成员结果一致标签、混合 approval 部分批准、其它混合部分已处理；历史徽标按新标签选色。`readOnlyAnswerText` 与只读选项渲染在无 answer 时显示 `（未提交答案 · 具体状态）`，整组无答案提示“该请求组已结束且未提交答案（...）；以下为只读记录。”
- 测试：Rust 新增 `flow_request_scope_lists_project_runs_across_delivery_and_bugfix`；`workbench-requests-ui-test.mjs` 更新 outcome 断言并新增 `history outcome labels distinguish gate, recovery, question and cancelled states` 与 `controller filters pending and history by resolved run scope`；`flow-requests-smoke.mjs` 更新已批准/已回答期望并新增 `历史取消请求显示具体状态与未提交答案`。
- 版本：WebXUI 0.3.219。
- 验证（分支 `feat/309`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **234 passed / 0 failed**；`node scripts/workbench-requests-ui-test.mjs` **29 passed**；`node scripts/flow-requests-smoke.mjs` **46/46 passed**；`node scripts/workbench-ui-test.mjs` **52 passed**；`node --check`、manifest/changelog JSON、`git diff --check` 通过。
- 部署与真实宿主（2027-01-02）：构建安装 WebXUI 0.3.219（`plugin list` running，PID 20524）；安装后的 `webxui.exe`、`workbench-requests-controller.mjs`、`workbench-requests-model.mjs`、`workbench-requests-view.mjs`、`workbench.js` 与分支源码/构建 SHA-256 一致，manifest 版本 0.3.219 且含 `wb_flow_request_scope`；真实 `wb_flow_request_scope {project_id:"proj-0a7e9487ea59"}` 返回 `run_ids=["run-1798898971209-6"]`。Edge headless 打开 PdfCraft 需求页待办历史：只有当前 run 的 2 组（需求阶段恢复裁决·已重试、3 个问题·已回答），所有卡片 `data-run-id` 均为 `run-1798898971209-6`，旧 run 的构建/G4/集成/开发恢复裁决与 `批准工具调用：exec` 均不出现；打开独立 `workbench.html?todo=1` 历史仍显示全局 10 组，gate 为已批准、recovery 为已重试，`批准工具调用：exec` 徽标为已取消，详情为 `（未提交答案 · 已取消）`、提示为“该请求组已结束且未提交答案（已取消）；以下为只读记录。”且不含“（无答案）”；无 console error。截图保留 `target/verify-309/history-pdfcraft.png` 与 `target/verify-309/cancelled-approval.png`。
