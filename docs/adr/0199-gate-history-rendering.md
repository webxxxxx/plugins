# ADR-0199：待办历史 gate 与选择型请求的可读渲染

- 状态：Accepted（2027-01-02）。票 #294。
- 关联事实：`plugins/webxui/package/payload/web/workbench-requests-view.mjs`、`workbench-requests-model.mjs`、`workbench-request-schema.mjs`；前置历史展示见 ADR-0198。

## 背景与事实

- 2027-01-02 当前宿主删除错误 run 并重启需求后，唯一保留的历史 Request 是 `run-1798861256506-3` 的 `G1 需求与规格确认`，`kind=gate`，answer 为 `{decision:"approve"}`；它在历史页由 `renderReadOnlyItem` 的通用 `<pre>` 分支输出 `{"decision":"approve"}`，用户看到的是 JSON。
- 之前 #293/ADR-0198 只把 `kind=question`（且 schema 含 `selected`/`freeText`）改成选项渲染，`kind=gate` 仍走通用答案分支；gate 的 schema 实际有 `decision`（enum approve/rework）和 `feedback`（返工意见）字段，description 含题干 + `选项：` 生成块，由 `wb_requirement_route`/stage gate 统一产生。
- `describeRequestSchema` 已能把 gate 的 `decision` 选项按 description 的 `- approve: ...`/`- rework: ...` 还原 label，gate description 也可用 `questionDescriptionIntro` 去掉生成块；缺的是只读视图对 gate 选项和 feedback 的渲染。

## 决策

1. 只读详情把 `kind=question` 与 `kind=gate` 统一视为“选择型请求”：使用 `describeRequestSchema` 渲染题干/字段，选项字段渲染全部选项（已选标记、question 的推荐标记保留），文本字段（question 的 freeText、gate 的 feedback）以可读段落显示；不输出原始 JSON。无答案时仍显示全部选项并标注“（无答案）”。
2. gate 的 `visibleRequestDescription` 与 question 一样只显示 `选项：` 生成块之前的自定义题干，避免历史详情再重复一次选项/推荐文案。
3. 普通 approval、recovery、generic/根标量请求保持现有展示：approval 继续用可读决定/remember/note，无法结构化的请求仍可显示 JSON 兜底。

## 取舍

- 不改变 gate 的 Request schema、答案结构或确认流程；只在只读历史展示层渲染。
- 选项文本、已选标记与推荐标记沿用现有 question 历史样式，避免新增一套视觉；gate 的 `feedback` 用 meta 段落，不把可编辑控件带进历史页。
- 没有选项的根标量 question 仍保留通用答案展示（其答案不是结构化字段，JSON 兜底比隐藏内容安全）。

## 验证方式

- WebXUI 纯逻辑/静态测试：gate 只读渲染所需 schema 字段、选项与 feedback 展示。
- `flow-requests-smoke.mjs` 真实浏览器：历史 gate 展开后显示完整题干、approve/rework 选项、已选 `approve`、无 `{"decision"` JSON；现有 question 历史回归保持通过。
- 部署 WebXUI 后在真实宿主历史页打开 `G1 需求与规格确认` 检查。

## 实现事实（#294）

- `workbench-requests-view.mjs`：新增 `isGateRequest`；`visibleRequestDescription` 对 question/gate 统一去掉 `选项：` 生成块；`renderReadOnlyQuestion` 改为通用 `renderReadOnlySelection`，按 `describeRequestSchema` 的字段渲染所有带 options 的字段（全部选项、已选标记、question 推荐标记）与字符串字段（question freeText、gate feedback，显示为「字段名：值」）；只读详情对 question/gate 且 schema 有选项时使用该渲染，其他请求保持原有审批/通用答案分支。
- `workbench-request-schema.mjs`：`optionLabel` 优先使用 description 解析出的 `optionLabels`（例如 gate 的「确认，进入下一阶段」「要求修改」），缺失时才回退 `DECISION_LABELS`/`COMMAND_LABELS`（approval 仍为「批准/拒绝」）。
- 测试：`workbench-requests-ui-test.mjs` **24 passed**（新增 gate/approval 选项标签回退用例）；`workbench-ui-test.mjs` **52 passed**；`flow-requests-smoke.mjs` 真实浏览器 + 假宿主 **38/38 passed**（新增历史 gate 显示完整题干、两个选项、已选及返工意见，且无 `"decision"` JSON）。
- 真实宿主验证（2027-01-02，部署 WebXUI 0.3.211，安装后的 `workbench-requests-view.mjs` 与 `workbench-request-schema.mjs` 哈希与 main 一致）：headless Edge 打开真实 `workbench.html?todo=1` 历史页 **4/4 passed**；打开 `G1 需求与规格确认` 后显示完整自定义题干、`确认，进入下一阶段` 与 `要求修改` 两个选项、已选 `确认，进入下一阶段`（带「已选」标记），只读区域内无 `{"decision":"approve"}` 或 `"decision"` JSON，控制台无异常。当前真实 G1 答案为 `{decision:"approve"}`，没有 `feedback`，因此真实页面不显示返工意见行；含 `feedback` 的历史 gate 渲染由 `flow-requests-smoke.mjs` 的 fixture 用例覆盖。
