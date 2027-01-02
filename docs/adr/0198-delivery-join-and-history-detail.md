# ADR-0198：G1 后规格路由汇合与待办历史详情

- 状态：Accepted（2027-01-02）。票 #293。
- 关联事实：`plugins/webxui/package/workbench-flows/workbench.delivery.json`、`plugins/webxui/src/workbench/requirements.rs::route`、`plugins/webxui/package/payload/web/workbench-requests-{model,view}.mjs`、`workbench-request-fields.mjs`；相关 ADR：0190（全链路 delivery）、0192（审批详情）、0196（question 摘要/去重）。

## 背景与事实

- DeckCraft 需求 `req-0001` 的 run `run-1798831779492-0` 在 G1 批准后：`route` 输出 `{next:"spec", self_hosted_ui:true, headless:false}`，但 flow journal 记录 `tickets_prompt` 准入 `mode=all`，两条入边 `proto_check->tickets_prompt`（armed=false）与 `route->tickets_prompt`（armed=true, when_match=true）同时存在；`all` 要求全部入边满足，导致 `tickets_prompt` 及之后所有节点 skipped，`run.succeeded`。这解释了“停在 G1、没有待办、Agent 也停了”。
- 根因是 flow 定义中 `tickets_prompt` 是原型分支与跳过原型分支的唯一汇合点，却未声明 `join: "any"`；插件侧 `wb_requirement_route` 本身输出正确。`proto_check->tickets_prompt` 与 `route->tickets_prompt` 是二选一路径，不是并行前置。
- 待办历史（mode=history）：`renderReadOnlyItem` 对所有请求只显示 `状态：已处理 · 工具审批` 和原始 `answer` JSON；审批组卡片徽标也只显示 `已处理`，不区分通过/拒绝（`answer` 可能是 `{decision:"approve"}` 或 `{decision:"deny"}`）。question 历史只显示题目/自定义题干和原始答案，不渲染其选项列表；用户要求历史里审批明确显示通过/拒绝、question 渲染完整题目和选项。

## 决策

1. **修复路由汇合**：`workbench.delivery.json` 的 `tickets_prompt` 节点声明 `"join": "any"`（两条入边任一路径满足即准入；两条同时满足仍只执行一次）。不改 `wb_requirement_route` 语义，不改其他节点；在 flow 定义回归测试中断言该 join，防止再次误跳过后续阶段。
2. **历史审批结论可见**：在 `workbench-requests-model.mjs` 增加 `requestOutcomeLabel` / `groupOutcomeLabel`：从 approval 的 `answer.decision` 推导「已通过」/「已拒绝」，同组多条混合时「部分通过」；仅当全部组员是有答案的 approval 时使用，其他情况回退现有状态。历史组卡片徽标用该结论（done/danger/warning），已处理详情状态行用该结论；新增 `formatApprovalAnswer` 把 `decision/remember/note` 渲染为可读「决定：通过/拒绝、记住授权、备注」，不再只显示 JSON。
3. **历史 question 完整只读展示**：question 详情使用与待办相同的 schema/选项描述（`describeRequestSchema`）渲染题目标题、自定义题干、全部选项（已选标记、推荐徽标）和自由填写答案；无答案时仍显示全部选项并标注未回答。其他 kind 的描述/答案展示保持原样；待办可编辑表单不变。
4. 当前已误成功的 run 无法继续（`run.succeeded`）：部署修复后由操作员删除该错误 run 并从当前需求重新启动 delivery（`wb_delivery_start`）；需求 map/spec 保留，重新进入需求阶段与 G1 由用户确认，确保后续 route→tickets 正常继续。

## 取舍

- 只在 flow 定义设置 `join: "any"`，不引入新的流程引擎能力；语义正好对应二选一路径。若后续增加并行汇合节点需显式声明对应 join，避免默认 `all` 误用。
- 不改 Agent 答案结构：审批仍为 `{decision, remember?, note?}`，question 仍为 `{selected?, freeText?}`；结论/可读展示只在 WebXUI 读模型和视图派生。
- 历史 question 渲染选项但不提供编辑/提交；选项来自既有 `schema` 与 description 的 `id: label` 解析，不重写原记录。
- 重新启动当前需求会再走需求/G1（因为错误 run 已终态且 flow 无节点级续跑入口），但保留已有 map/spec 与问题答案历史；这是比手工伪造 flow 状态更安全可审计的恢复方式。

## 验证方式

- WebXUI flow 测试：`tickets_prompt` 的 `join` 为 `any`；route 的 prototype/spec 两分支都能进入后续票阶段（flow 校验/回归测试）。
- WebXUI 纯逻辑测试：approval answer 推导已通过/已拒绝/部分通过与可读答案；question 只读模型包含全部选项/选中/推荐。
- `scripts/flow-requests-smoke.mjs` 真实浏览器：历史审批卡片/详情显示已通过（含拒绝单测）；历史 question 打开后显示完整题目、自定义题干、全部选项及已选标记。
- 部署 WebXUI 后确认宿主 flow 定义已同步为 `join:any`；恢复当前需求并观察 `route(next=spec)` 后进入 `tickets_prompt` 而不是全部 skipped。无待办时不应再被误标 `succeeded`。

## 实现事实（#293）

- flow：`plugins/webxui/package/workbench-flows/workbench.delivery.json` 的 `tickets_prompt` 增加 `"join": "any"`；新增断言覆盖 flow 定义测试 `delivery_flow_definition_is_acyclic_bound_and_has_stage_gates`，`flow.exe validate` 通过；其余节点/边不变。
- 历史读取：`workbench-requests-model.mjs` 增加 `requestOutcomeLabel`、`groupOutcomeLabel`、`formatApprovalAnswer`；`groupRequests` 增加 `outcomeLabel`。`workbench-requests-view.mjs` 历史卡片徽标使用审批结论（通过/拒绝/部分通过），只读详情状态行使用 `requestOutcomeLabel`，approval 答案渲染为决定/remember/note 可读文案；question 历史复用 `describeRequestSchema` 渲染完整题目、自定义题干、全部选项（已选/推荐标记）和自由填写答案，根标量 question 仍走通用答案展示。`workbench.css` 增加只读已选样式。
- 测试：`workbench-requests-ui-test.mjs` **23 passed**（新增审批通过/拒绝/混合/可读答案）；`workbench-ui-test.mjs` **52 passed**；`flow-requests-smoke.mjs` 真实浏览器 + 假宿主 **37/37 passed**（新增历史卡片通过/拒绝、只读通过与拒绝详情、历史 question 完整题目与选项；原有 tab/成功提示/审批技术信息等回归保持通过）；`node --check` 通过；WebXUI flow 定义测试通过。
- 真实宿主（2027-01-02，部署 WebXUI 0.3.211，安装的 model/view/css 哈希与 main 一致）：`flow.exe show webxui.workbench.delivery` 宿主定义中 `tickets_prompt.join=any`；headless Edge 打开真实 `workbench.html?todo=1` 历史页 **5/5 passed**——审批组卡片/详情显示「已通过」与「决定：通过」；5 个 question 历史显示标题「5 个问题」、5 个完整题目/选项（14 个选项、5 个已选）并保留自定义题干，无生成块重复。
- 当前需求恢复：通过宿主 API 删除错误 succeeded run `run-1798831779492-0`（仅删该 run，需求 map/spec 与文件保留），需求回到 `pending`；用 `wb_delivery_start` 启动新 run `run-1798861256506-3`，flow 从修正后的定义同步，当前处于 `require` 阶段、`policy.tools.auto_approve=true`（`run`/工具自动审批正常，无 pending 工具审批）。新 run 的后续 G1 仍需用户确认；G1 批准后将走 `route(next=spec)` → `tickets_prompt` 的 `join:any` 分支。
