# ADR-0200：Flow 请求历史倒序、完整加载与 recovery 只读展示

- 状态：Accepted（2027-01-02）。票 #295。
- 关联事实：宿主 `plugin-manager` 0.2.20 的 `src/daemon/flow_runtime/requests/query.rs`（`flow.requests.list`）、WebXUI `plugins/webxui/package/payload/web/workbench-requests-{controller,model,view}.mjs`、`workbench-request-schema.mjs`；关联 ADR-0198、ADR-0199。

## 背景与事实

- 2027-01-02 真实宿主当前只有 2 条已处理 Flow 请求，均属于当前 run `run-1798861256506-3`：先 resolved 的 G1 `kind=gate`，后 resolved 的恢复裁决 `kind=recovery`（answer `{command:"retry"}`）。此前为恢复 G1 后卡住的流程，删除了旧 run `run-1798831779492-0`；宿主已删除该 run 的 flow/journal/snapshot 文件，旧 run 的 question、approval 等请求记录不再存在，无法由插件恢复，也不应伪造。
- 宿主 `flow.requests.list` 固定按 `(deadline_ms, run_id, request_id)` 升序返回，只提供向前 cursor；没有时间戳字段，也没有倒序参数。WebXUI `groupRequests` 再次按 deadline、run id、group id 升序排序，因此历史页把较早的 G1 排在较新的 recovery 前面。
- `renderReadOnlyItem` 只把 question/gate 交给选择型只读渲染；recovery 的 schema 有 `command` 枚举（retry/fail/mark_success/cancel）和任意 JSON `output`，但历史页落入通用 `<pre>`，显示原始 `{"command":"retry"}`。
- 现有卡片标题行已显示组标题、请求类型和结果；单个请求的详情里又重复显示请求标题、状态与类型，gate/question 的生成选项/推荐块也可能与题干描述重复。多问题组需要保留每题标题与逐题状态，但请求类型仍由组头表达，不应在每条重复。
- 历史目前使用 cursor 按需加载；由于宿主只支持升序向后翻页，若只翻一页再倒序，第二页之后的较新记录会排到前一页记录之后，无法得到整体倒序。

## 决策

1. **历史完整加载后倒序**：历史页使用既有 `fetchAllRows({status:"all"})` 拉全宿主返回的页面（受 `maxPages` 保护），过滤 pending 行、按 run/group 去重后，调用 `groupRequests(rows, { order: "desc" })`，把宿主记录顺序整体倒序显示（最新记录在前）。pending 列表仍按 deadline 升序，不改。
2. **移除 Flow 请求历史的“加载更多历史”**：倒序必须从最后一页开始，宿主没有反向 cursor，因此不再保留反向语义不一致的按页加载按钮与滚动加载；历史页加载全部记录并显示已加载组数。pending 的分页拉全保持不变。
3. **recovery 采用选择型只读渲染**：历史中的 recovery 显示失败描述、`command` 全部选项（中文本地化标签、已选项标记）；若答案带 `output`（含显式 `null`），以带标签的只读文本/JSON 块显示，不再把整个 answer 原样作为唯一内容。
4. **不恢复已删除的旧 run 记录**：本次只在现有宿主数据上修正展示与顺序；票面和回复中明确旧历史是删除旧 run 的后果。
5. **四类请求去重展示**：question（含根标量）、approval、gate、recovery 都走明确的只读分支；question/gate/recovery 的题干去掉生成选项/推荐块，选项只渲染一次；approval 主区域不显示工具参数/描述，技术参数只留在默认折叠的技术信息；单请求组不在详情内重复组标题、类型与结果，多请求组保留逐题标题与状态但不再逐条重复组类型。可编辑待办同样不重复组标题/类型。

## 取舍

- 历史一次拉全会在请求很多时带来更多网络/解析开销，但保证倒序正确，并避免“只剩当前页/误以为历史丢失”；沿用 `maxPages=50`、默认每页 100 的上限，超过时沿用分页上限错误提示。
- 倒序是宿主排序键 `(deadline, run_id, request_id)` 的整体反向；宿主不提供请求创建/处理时间，插件不伪造时间戳。同 run、同 deadline 下按请求/组标识倒序，能够把当前真实 run 的 recovery 排在更早的 G1 前面。
- 不改宿主 API、flow、Agent 或 Request schema；不改待处理列表的排序、提交与刷新逻辑。

## 验证方式

- WebXUI 纯逻辑：`groupRequests` 默认升序不变、`order:"desc"` 整体倒序；历史控制器拉多页、过滤 pending、输出倒序且不再暴露加载更多。
- `workbench-requests-ui-test.mjs` 全量通过；`workbench-ui-test.mjs` 通过。
- `flow-requests-smoke.mjs` 真实浏览器 + 假宿主：历史最新组在最前；历史 recovery 展开显示失败描述、command 选项与已选的 retry，不出现 `{"command"` JSON；既有 gate/question/approval 历史保持通过。
- 四类请求的真实浏览器检查：question、approval、gate、recovery 的只读详情均不出现重复组标题/类型/状态，题干或选项不重复，原始 JSON 只留在默认折叠的技术信息；单请求待办展开也不重复标题/类型，多问题组仍显示逐题序号与标题。
- 部署 WebXUI 后在真实宿主历史页确认恢复裁决在 G1 前、recovery 详情可读、页面只有宿主实际存在的 2 条记录。

## 实现事实（#295）

- `workbench-requests-model.mjs`：`groupRequests(rows, { order })` 新增 `order:"desc"`，按 `(deadlineMs, runId, groupId)` 整体反向排序；pending 默认升序不变。`formatApprovalAnswer` 支持 `includeDecision:false`，只读审批详情不再重复状态徽标里的决定。
- `workbench-requests-controller.mjs`：历史刷新改用 `fetchAllRows({status:"all"})`，过滤 pending、按 run/id 去重后 `groupRequests(deduped, { order:"desc" })`；删除 `historyCursor`、`historyHasMore`、`loadMoreHistory` 状态/方法与按页合并逻辑。pending 的 deadline 升序和分页拉全不变。
- `workbench-requests-view.mjs`：question/approval/gate/recovery 四类分别走选择型、审批摘要或标量文本分支；question/gate/recovery 的生成选项块从描述去掉；recovery 的 command 渲染中文选项与已选，`output`（含 null）显示在「输出：」标签下；单请求组不再重复详情标题/类型/状态，多请求组保留逐题标题与 `状态：`；审批决定不重复，根标量答案不以 JSON 引号展示。移除历史“加载更多历史”按钮逻辑。
- `workbench-request-schema.mjs`：recovery 的 `command` 字段标签归一为「恢复动作」，`output` 归一为「输出」；question/gate/approval 的字段标签保持原 schema。
- `workbench.js`/`workbench.html`/`workbench.css`：删除更多历史按钮与抽屉滚动加载监听；资源版本升到 `0.3.211.9`。
- 测试：`workbench-requests-ui-test.mjs` **25 passed**（含 groupRequests 升序/倒序与多页拉全）；`workbench-ui-test.mjs` **52 passed**；`flow-requests-smoke.mjs` 真实浏览器 + 假宿主 **44/44 passed**（四类请求、倒序、recovery 选项/输出、单请求去重、多问题保留逐题标题）。`node --check` 通过。
- 真实宿主验证（2027-01-02，部署 WebXUI 0.3.211，安装后的 model/controller/view/schema/html/js/css 哈希与 main 一致）：headless Edge 打开真实 `workbench.html?todo=1` **9/9 passed**。页面资源确认加载 `workbench.js?v=0.3.211.9` 且无旧版本；历史只显示宿主实际存在的 **2 条**（恢复裁决 `recovery-attempt-...:dev:1:1` 在前、G1 gate 在后），计数为「共 2 组」且无“加载更多历史”；recovery 只读显示失败原因、「恢复动作」四个命令选项与已选「重试 Attempt」，无 `{"command"` JSON；gate 只读显示题干/两个选项/已选且不重复标题、类型、状态；当前待办只有一条新的 recovery（max model steps 失败），展开后仅一个「恢复裁决」徽标、无重复标题/图例，并保留失败原因。
- 本次核对同时确认旧 run `run-1798831779492-0` 的 journal/flow/snapshot 文件均不存在，宿主 `requests --limit 200` 只有当前 run 的 G1 gate 与早期 recovery 两条已完成记录（另有一条当前 pending recovery），旧 question/approval 历史无法从宿主数据恢复；不重建、不伪造。
