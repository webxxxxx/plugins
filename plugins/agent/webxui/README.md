# Agent WebXUI 会话页（#109 进行中）

本目录承载 Agent UI 从原生 `agent.js` 迁移到 WebXUI App Runtime 的会话页垂直切片。

已完成的基础：
- `client/plugin-transport.mjs`：`pluginUI` → WebXUI #154 `CapabilityTransport` 适配（request/blob/subscribe，SSE `notifications/message` 映射与取消）。
- `client/chat-controller.mjs`：会话 controller：
  - 初始化 `state` → viewModel（messages/sessions/projects/sessionId/workspace/model/running/pendingApprovals）；
  - `message.send`：附件经 `attachment_upload` 上传后走 `chat`，流式 `text_delta`/工具事件/`turn_done`/`cancelled`/`error` 更新 viewModel；
  - `approval_request`/`approval_timeout` + `approval.respond` 走 `approve`；
  - `run.cancel`、`session.select`、`session.new`、`state.refresh`。
- `tests/webxui-app-controller.test.mjs`：Node 回归测试（4 项通过）。

后续（本票尚未完成）：
- WebXUI app manifest / page / catalog（Transcript + Composer）；
- 构建产物接入 `package/payload/web/`，替换现有首页会话交互（不保留双轨）；
- 主机启动脚本创建 `CapabilityRuntime` 并把 controller 注入 App Runtime；
- 真实 agent 后端 + 浏览器冒烟（发送、流式、取消、审批、长会话滚动）；
- 记录未迁移功能清单与后续票。
