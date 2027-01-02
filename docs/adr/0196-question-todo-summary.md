# ADR-0196：待办 question 组摘要与选项去重

- 状态：Accepted（2027-01-02）。票 #291。
- 关联事实：`plugins/webxui/package/payload/web/workbench-requests-model.mjs`、`workbench-request-schema.mjs`、`workbench-request-fields.mjs`、`workbench-requests-view.mjs`、`workbench.css`；Agent question 生成见 `plugins/agent/src/plugin/managed/requests.rs::question_description/question_request`；待办 UI 来源见 ADR-0189/0192/0195。

## 背景与事实

- Agent 的 question Request 把题目说明、全部选项和推荐拼进 `description`（`question_description`：自定义 description → `选项：` → `- id: label` → `推荐：...`），但 `schema` 已包含完整 `selected` 枚举、选项标签来源（description）和推荐默认值（`default: [recommended ids]`）。
- WebXUI 当前 `renderRequestItem` / `renderReadOnlyItem` 对 question 直接渲染整段 `request.description`，导致选项列表和推荐在表单里出现两次；`renderFlowRequests` 的组标题取第一条 question 的完整标题并拼“等 N 项”，而真实问题标题本身又很长（本机 `run-1798831779492-0` 的 `11-q1..q5` 一组 5 题，第一条标题约 120 字），折叠卡片与展开详情都被长文淹没。
- 选项控件已经按 `parseOptionLabels(description)` 还原选项 label 并默认选中推荐项，推荐信息已由 `default` 驱动；缺的是把重复的 raw description 和组标题收敛，并在选项上直接标出推荐。

## 决策

1. **组标题摘要**：`groupRequests` 对 `kind=question` 且同组多于 1 个 Request 的组，标题改为「待回答 N 个问题」（open）或「N 个问题」（历史）；单问题仍用题目标题；非 question 保持原逻辑。展开后逐题显示各自标题。
2. **题干去重**：新增 `questionDescriptionIntro(description)`，只保留 `选项：` 生成块之前的自定义题干；question 的可编辑与只读详情都只显示这段 intro（若为空则不显示），不再显示 `选项：` 列表与 `推荐：` 行。其他 kind 的 description 保持原样。
3. **推荐就地标记**：仅对 question 模板，把 `schema.default` 对应的选项在 `describeRequestSchema` 中标为 `recommended`；`renderField` 在该选项文本后渲染“推荐”徽标。默认选中行为不变，答案提交字段/校验不变。
4. **逐题编号**：同组超过 1 个 question 时，展开详情的每个 question fieldset legend 前显示 `1/5` 这样的序号，便于逐题处理；单题不显示。question fieldset 不再重复组级“问题”badge。
5. **字段顺序**：question 模板的字段按 `selected` 在前、`freeText` 在后显示（其他自定义字段保持原相对顺序），避免真实服务端属性按字母序返回时用户先看到空的自由填写框、选项被挤到下方。仅调整渲染顺序，不改变 schema 与答案。

## 取舍

- 不删除/改写 Request 的 `description` 或 Agent 协议：去重只在 WebXUI 显示层解析生成块，Agent 侧与 flow 答案语义不变。
- 不截断或改写题目标题：标题是题目本身；只在多问题组折叠态用摘要避免长标题堆叠，展开后仍能完整读到每题标题。自定义题干（`description` 前缀）保留，不误删用户/Agent 写的补充说明。
- 推荐只依赖 schema.default 的存在：没有推荐的问题不会出现“推荐”徽标；空题干不渲染空行。
- 不改 schema 属性声明顺序、校验、自动审批、答案 payload 与历史只读答案格式；渲染层只在 question 模板把 `selected` 排到 `freeText` 前（其他自定义字段保持相对顺序），不改变提交语义。

## 验证方式

- WebXUI 控制器/纯逻辑测试：`questionDescriptionIntro` 只保留自定义题干；question 选项带 `recommended`；多问题组标题为摘要、单问题/其他 kind 不变。
- `scripts/flow-requests-smoke.mjs` 真实浏览器：展开 question 组不出现重复的 `选项：`/`推荐：` description；推荐选项带“推荐”徽标；真实待办新行为可见。
- `workbench-requests-ui-test.mjs`、`workbench-ui-test.mjs`、`node --check`；两轴 review、合并 main、部署 WebXUI 后在真实宿主 5 题组复核。

## 实现事实（#291）

- `workbench-requests-model.mjs`：`groupRequests` 对多 question 组标题改为「待回答 N 个问题」（open）/「N 个问题」（历史）；单 question 与非 question 标题逻辑不变。
- `workbench-request-schema.mjs`：新增 `questionDescriptionIntro`（截到首个 `选项：` 生成块前，保留自定义题干）；`describeRequestSchema` 对 question 模板将 `schema.default` 标记为 `recommended`，并把 `selected` 排到 `freeText` 前；`workbench-request-fields.mjs` 在推荐选项文本后渲染「推荐」徽标（超过 4 项的 enum 下拉选项文字追加“（推荐）”）；`workbench-requests-view.mjs` 的 question 可编辑/只读详情改用 intro（无自定义题干则不显示），多 question 组 fieldset 显示 `1/N` 序号并去掉重复的“问题”badge；`workbench.css` 增加序号与推荐徽标布局。
- 测试：`workbench-requests-ui-test.mjs` **22 passed**（多 question 组 open/历史摘要标题、单 question 与非 question 标题、`questionDescriptionIntro`、推荐选项）；`workbench-ui-test.mjs` **52 passed**；`flow-requests-smoke.mjs` 真实浏览器 + 假宿主 **33/33 passed**（新增多问题组摘要标题/1/N 序号/自定义题干/无重复问题badge/推荐徽标/历史摘要；原有 tab、成功提示、审批等技术信息回归保持通过）；`node --check` 通过。
- 真实宿主（2027-01-02，部署包含 #291 的 WebXUI 0.3.211，安装的 schema/fields/model/view/css 哈希与 main 一致）：headless Edge 打开真实 `workbench.html?todo=1` **3/3 passed**——当前 5 题组折叠标题为「待回答 5 个问题」；展开后 items=5、题号 `1/5..5/5`、无生成的重复 description（descCount=0）、每题都有推荐徽标；首个字段为「选项」并排在自由填写之前（firstField=选项）。用户真实待办中的 5 题组未被本次验证提交或修改。
