# 0224 移除 Agent 顶栏的 WebXUI Flow 待办图标

- 日期：2027-01-03
- 状态：Accepted
- 关联 issue：#323
- 关联代码：`plugins/agent/package/payload/web/index.html`、`agent.js`、`agent-managed-session.js`、`agent-icons.js`、`agent-flow-requests.js`、`plugins/agent/tests/ui-dom.test.mjs`、`managed-session.test.mjs`

## 背景与事实

- `agent.js::updateChrome` 当前在 `view.managed && view.activeTab === 'main'` 时显示顶栏 `managed_open_todo`（inbox 图标）；点击后 `openFlowRequestsTodo` 请求 WebXUI 的 UI token，打开 `plugin-ui/webxui/<token>/workbench.html?todo=1&workspace=...`。
- 这个入口是 WebXUI 专属功能，却挂在通用 Agent 顶栏上；只要会话被任意外部 flow 托管就会显示，形成 Agent→WebXUI 的隐含跨插件耦合。即使按 `preset=webxui` 过滤也仍需要 Agent 认识 WebXUI 的 preset 和链接协议，职责不干净。
- `managedSessionInfo` 仍被 agent.js 用于 `view.managed`、`view.managedWorkUnitId`、Flow 请求面板和直接对话行为；这部分是通用 Agent Flow 集成，保留。
- `agent-flow-requests.js` 的会话内待办面板负责审批/问题；G1–G4 门禁与 recovery 仍由 WebXUI 工作台处理。移除顶栏图标后，该面板提示应直接指向 WebXUI 工作台，而不是指向已不存在的 Agent 顶栏入口。

## 决策

1. **彻底移除顶栏入口**：删除 `index.html` 的 `managed_open_todo` 按钮、`setupToolbarIcons` 的 inbox 配置、`updateChrome` 的可见性控制、`bindEvents` 的点击处理。
2. **移除 WebXUI 专属跳转代码**：删除 `agent-managed-session.js` 的 `flowRequestsTodoUrl` / `openFlowRequestsTodo`；该模块只保留通用 `managedSessionInfo`。移除 `agent-icons.js` 中因此不再使用的 `inbox` 图标。
3. **保留通用 Flow 能力**：`flowRequestsPanel`、审批/问题、托管会话直接对话、`managedWorkUnitId` 上下文不变；Agent 不再依赖 WebXUI 的 UI token、URL 或 preset。
4. **更新提示文案**：`agent-flow-requests.js` 的说明改为“审批与混合待办可直接在这里处理；G1–G4 门禁与恢复裁决请到 WebXUI 工作台处理。”，不宣称 Agent 内有入口。
5. **不采用 preset 过滤**：用户明确选择直接去掉，避免在 Agent 内保留对 WebXUI preset/URL 的耦合。

## 取舍

- WebXUI 用户不能再从 Agent 顶栏一键跳到 Flow 待办；需要从 WebXUI 工作台处理 G1–G4/recovery。会话内审批/问题面板仍可在 Agent 处理。
- 这是有意的解耦：Agent 只负责通用会话/Flow 请求交互，WebXUI 专属入口留在 WebXUI。

## 验证方式

- `index.html` 和 Agent 源码中不存在 `managed_open_todo`、`openFlowRequestsTodo`、`flowRequestsTodoUrl`、`plugin-ui/webxui` 引用。
- `managed-session.test.mjs` 只验证 `managedSessionInfo`；原 WebXUI URL/弹窗测试移除。
- `ui-dom.test.mjs` 的托管会话直接对话/审批测试移除 todo 图标断言，并新增“不再存在该按钮”的静态/DOM 断言。
- Agent Rust 全量、相关 JS 测试通过；版本 bump 0.41.161，构建安装。

## 实现记录（2027-01-03）

- 移除 `index.html` 的 `managed_open_todo` 按钮；`agent.js` 删除 inbox 配置、可见性设置、点击处理与 `openFlowRequestsTodo` 导入；`agent-managed-session.js` 只保留 `managedSessionInfo`；`agent-icons.js` 删除 `inbox` 图标；`agent-flow-requests.js` 提示改为去 WebXUI 工作台处理 G1–G4/恢复。
- 测试：`managed-session.test.mjs` 仅验证托管判定；`ui-dom.test.mjs` 静态断言无 `managed_open_todo`/`openFlowRequestsTodo`/`plugin-ui/webxui`，保留托管会话直接交互与 Flow 审批面板 DOM 用例。JS 语法检查通过；`ui-dom.test.mjs` 的托管相关用例通过，后续既有 `runstate` 用例仍为已知基线失败。
- Agent Rust 全量 **269 passed / 0 failed**；版本 **0.41.161**，changelog/README 同步。
- 部署：Agent 0.41.161 SPK 12,660,736 B，sha256 `ab19da2f…`；安装 `agent.exe` 与构建产物 hash 一致，PID 19736 running；安装目录的 `index.html` 无 `managed_open_todo`，`agent.js` 无 `openFlowRequestsTodo` 且与源码 hash 一致。
