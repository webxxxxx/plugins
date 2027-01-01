# ADR-0192：Flow 工具审批详情只展示工具名，参数收进折叠技术信息

- 状态：Accepted（2027-01-02）。票 #287。
- 关联事实：`plugins/webxui/package/payload/web/workbench-requests-view.mjs`、`plugins/webxui/scripts/workbench-ui-test.mjs`；前置 UI 收口见 ADR-0191（Flow 请求卡片精简）。

## 背景与事实

- Agent 托管回合的 `approval_request`（`plugins/agent/src/plugin/managed/requests.rs`）把 `title` 设为 `批准工具调用：<tool_name>`，把 `description` 设为 `工具：<name>\n参数：<arguments JSON>`（参数最多 4000 字）。
- Flow 请求待办展开组时，`renderRequestItem` 与 `renderReadOnlyItem` 直接渲染 `request.description`；`deck_issue_create` 这类带长正文/JSON 的工具会把整段参数铺满详情页，操作员只需要看到要批准哪个工具。
- 折叠卡片与组级技术信息已在 ADR-0191 中精简；本票只调整展开详情里 approval 的描述位置。

## 决策

1. 任意 provider 的 `kind === "approval"` 请求在展开详情与只读历史中不再直接渲染 `request.description`；Agent 的 `approval_request` 标题约定包含工具名，类型徽标显示工具审批，可编辑页面保留 schema 生成的批准/拒绝、remember、备注控件（只读历史只显示答案摘要）。
2. 保留参数排障能力：`renderTechnicalInfo(group)`（默认折叠的「技术信息」）追加各 approval 请求的原始 description（工具名 + 参数 JSON）。其他 kind（question/gate/recovery 等）的 description 继续按原样显示在请求主体。
3. 不改 Agent Request schema、不改变任何答案校验/提交语义，不改 Flow 引擎；不把参数删掉，只改变默认可见性。

## 取舍

- 不删除 description：参数 JSON 对排障和确认调用内容有用，放进默认折叠的技术信息即可，避免直接从投影里丢失。
- 不在 WebXUI 解析工具参数或另造 tool_name 字段：Request schema 不变，标题保留 Agent 约定的工具名；不同 provider 的 approval 共用同一可见性规则，参数内容原文保留在技术信息里。
- 只处理 approval：question/gate/recovery 的 description 是操作员理解问题所必需的，继续显示；只读历史与可编辑详情共用同一谓词，避免两处规则漂移。

## 验证方式

- `node scripts/workbench-ui-test.mjs`：断言 approval 请求的 description 不在 `renderRequestItem`/`renderReadOnlyItem` 默认路径渲染，技术信息包含 approval 参数，其他 kind 仍显示描述；`node --check workbench-requests-view.mjs`。
- 部署后在真实宿主打开 pending `deck_issue_create` 审批：默认详情只显示工具审批标题与决定控件；展开「技术信息」能看到参数 JSON；等待操作员批准后 Agent 后续调用会创建 Deck 票据。

## 实现事实（#287）

- `workbench-requests-view.mjs`：新增谓词 `isApprovalRequest(request)`；`renderRequestItem` 与 `renderReadOnlyItem` 对其不直接渲染 `request.description`；`renderTechnicalInfo(group)` 在默认折叠的「技术信息」中追加每个 approval 请求的「工具审批参数：<title>」与 `<pre class="wb-request-answer">` 原始 description；question/gate/recovery 等其它 kind 保持原 description 展示，详情/只读提示文案不变。
- 测试：WebXUI `node scripts/workbench-ui-test.mjs` **52 passed**（静态回归断言谓词三处使用及技术信息含参数）、`workbench-requests-ui-test.mjs` **20 passed**、`workbench-editor-test.mjs` **4 passed**；`scripts/flow-requests-smoke.mjs` 真实浏览器 + 假宿主 **23/23 passed**，其中新增渲染断言：折叠卡片只显示操作摘要、展开详情技术信息默认折叠含 owner/role、pending 审批详情主体不含 `参数：{}` 且参数在折叠技术信息、历史只读审批同样隐藏参数并可展开技术信息；`node --check workbench-requests-view.mjs` / `flow-requests-smoke.mjs` 通过。
- 真实宿主（2027-01-02，部署 merge `0b018c5` 后 WebXUI 0.3.211 / Agent 0.41.153，宿主 svcd 0.2.20；待办 pending `att-wu-run-1798831779492-0:require:1:4-a1` 为 `deck_issue_create`，安装的 `workbench-requests-view.mjs` 与 main 源哈希一致）：headless Edge 验证 **6/6 passed**：待办专用视图加载、折叠卡片只含标题/类型/处理按钮、打开 `deck_issue_create` 审批后详情主体不含「参数：」长文、技术信息默认折叠且仍含「工具审批参数」与「参数：」。真实 `deck_issue_create` 仍是 pending，等待操作员在待办批准；参数已收进技术信息，不影响批准后 Agent 继续调用并写入 Deck。
