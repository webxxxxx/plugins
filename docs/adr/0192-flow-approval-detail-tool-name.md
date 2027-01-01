# ADR-0192：Flow 工具审批详情只展示工具名，参数收进折叠技术信息

- 状态：Accepted（2027-01-02）。票 #287。
- 关联事实：`plugins/webxui/package/payload/web/workbench-requests-view.mjs`、`plugins/webxui/scripts/workbench-ui-test.mjs`；前置 UI 收口见 ADR-0191（Flow 请求卡片精简）。

## 背景与事实

- Agent 托管回合的 `approval_request`（`plugins/agent/src/plugin/managed/requests.rs`）把 `title` 设为 `批准工具调用：<tool_name>`，把 `description` 设为 `工具：<name>\n参数：<arguments JSON>`（参数最多 4000 字）。
- Flow 请求待办展开组时，`renderRequestItem` 与 `renderReadOnlyItem` 直接渲染 `request.description`；`deck_issue_create` 这类带长正文/JSON 的工具会把整段参数铺满详情页，操作员只需要看到要批准哪个工具。
- 折叠卡片与组级技术信息已在 ADR-0191 中精简；本票只调整展开详情里 approval 的描述位置。

## 决策

1. `request.kind === "approval"` 的请求在展开详情与只读历史中不再直接渲染 `request.description`；标题已包含工具名，类型徽标显示工具审批，页面保留 schema 生成的批准/拒绝、remember、备注控件。
2. 保留参数排障能力：`renderTechnicalInfo(group)`（默认折叠的「技术信息」）追加各 approval 请求的原始 description（工具名 + 参数 JSON）。其他 kind（question/gate/recovery 等）的 description 继续按原样显示在请求主体。
3. 不改 Agent Request schema、不改变任何答案校验/提交语义，不改 Flow 引擎；不把参数删掉，只改变默认可见性。

## 验证方式

- `node scripts/workbench-ui-test.mjs`：断言 approval 请求的 description 不在 `renderRequestItem`/`renderReadOnlyItem` 默认路径渲染，技术信息包含 approval 参数，其他 kind 仍显示描述；`node --check workbench-requests-view.mjs`。
- 部署后在真实宿主打开 pending `deck_issue_create` 审批：默认详情只显示工具审批标题与决定控件；展开「技术信息」能看到参数 JSON；等待操作员批准后 Agent 后续调用会创建 Deck 票据。

## 实现事实（#287）

- `workbench-requests-view.mjs`：`renderRequestItem` 与 `renderReadOnlyItem` 对 `request.kind === "approval"` 不直接渲染 `request.description`；`renderTechnicalInfo(group)` 在默认折叠的「技术信息」中追加每个 approval 请求的「工具审批参数：<title>」与 `<pre class="wb-request-answer">` 原始 description；详情顶部提示收敛为「确认后整组一次提交。」，只读提示收敛为「以下为只读答案。」。
- 测试：WebXUI `node scripts/workbench-ui-test.mjs` **52 passed**（静态回归断言 approval 描述在详情主体/只读主体不直接渲染、技术信息包含参数 description）、`workbench-requests-ui-test.mjs` **20 passed**、`workbench-editor-test.mjs` **4 passed**；`node --check workbench-requests-view.mjs` 通过。真实宿主 pending `deck_issue_create` 详情验证待部署后回填。
