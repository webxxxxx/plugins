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
- 用 App 页替换现有首页会话交互（当前已有侧栏/头部/消息/输入/审批，但 `index.html` 尚未切换，避免双轨过渡期丢失未迁移功能）；
- 真实 agent 后端联调浏览器冒烟（发送、流式、取消、审批、长会话滚动/性能）；
- 为 vendored Conversation Kit 添加快照同步或 kit 包化。

## 尚未迁移功能清单（后续票）

当前旧 `index.html` + `agent.js` 仍包含以下未迁移能力，切换首页前需确认去向或拆后续票：
- 设置页（模型/预设/Agent 预设、MCP、项目分配、工具组、主题切换）；
- 项目治理（项目创建/重命名/删除/定位、项目树、工作区选择）；
- 会话高级操作（搜索、归档/取消归档、置顶、重命名、fork、子会话 tab、历史轮次导航）；
- 输入增强（斜杠命令/技能补全、附件缩略图与大图查看、模式/预设选择器、跨轮队列）；
- 运行过程增强（推理/工具过程折叠、上下文维护/压缩卡片、文件预览/下载/定位、后台 jobs、子代理、扩展面板与产出文件链接）；
- 长会话分页/滚动性能、移动端布局与主题初始化；
- 旧扩展运行时（agent-content/markdown/panel/settings 扩展）与新 App 组件的桥接。
