# Agent WebXUI 会话页（#109 进行中）

本目录承载 Agent UI 从原生 `agent.js` 迁移到 WebXUI App Runtime 的会话页垂直切片。

已完成：
- `client/plugin-transport.mjs`：`pluginUI` → WebXUI #154 `CapabilityTransport` 适配（request/blob/subscribe，SSE `notifications/message` 映射与取消）。
- `client/chat-controller.mjs`：会话 controller：
  - 初始化 `state` → viewModel（messages/sessions/projects/sessionId/workspace/model/running/pendingApprovals）；
  - `send`/`message.send`：附件经 `attachment_upload` 上传后走 `chat`，流式 `text_delta`/工具事件/`turn_done`/`cancelled`/`error` 更新 viewModel；
  - `approval_request`/`approval_timeout` + `approve`/`deny`/`approval.respond` 走 `approve`；
  - `stop`/`run.cancel`、`sessionSelect`/`session.select`、`sessionNew`/`session.new`、`stateRefresh`/`state.refresh`。
- `webxui.app.json` + `pages/chat.json`：页面壳用 Conversation Kit `Transcript`、`Composer` 与 agent 专属 `ApprovalList`，页面绑定 controller `chat`，intent 白名单显式声明。
- `client/conversation/`：从 webxui 仓 `src/kit/conversation/` vendored 的 Conversation Kit 快照（app 构建要求组件模块位于 app 根内；后续需要同步脚本或 kit 包化）。
- `client/ApprovalList.svelte`：agent 专属待审批卡片列表。
- `tests/webxui-app-controller.test.mjs`：controller/transport Node 回归测试（4 项通过）。
- 跨仓集成测试：webxui 仓 `tests/agent-web-app.test.ts`（构建并加载 app，state→Transcript、Composer send→chat、流式事件→Transcript、approval→ApprovalList→approve）。
- `client/host.ts` + `build.mjs`：构建 host/controller/组件共享 Svelte runtime chunk 的 App 产物到 `package/payload/web/agent-app/`，host 装配 `pluginUI` transport → `CapabilityRuntime` → App Runtime effects，自动加载 `#app` 页面。
- webxui 仓 `tests/agent-web-app-browser.test.ts`：真实 Chromium 打开构建后的 `agent-app/index.html`，用 fake `/rpc` + SSE 验证 state→Transcript、Enter→chat、SSE 流式回复、approval→ApprovalList→approve。

后续（本票尚未完成）：
- 用 App 页替换现有首页会话交互（含侧栏/头部，当前 `index.html` 尚未切换，避免双轨过渡期丢失未迁移功能）；
- 真实 agent 后端联调浏览器冒烟（发送、流式、取消、审批、长会话滚动/性能）；
- 记录未迁移功能清单与后续票；为 vendored Conversation Kit 添加快照同步或 kit 包化。
