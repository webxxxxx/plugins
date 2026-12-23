# Agent WebXUI 会话页（#109）

本目录承载 Agent UI 从原生 `agent.js` 迁移到 WebXUI App Runtime 的会话页垂直切片。当前首页入口仍是旧版手写页面（`package/payload/web/index.html`）；WebXUI AOT 页面构建在 `package/payload/web/agent-test/`，作为独立测试页保留。

已完成：
- `client/plugin-transport.mjs`：`pluginUI` → WebXUI #154 `CapabilityTransport` 适配：request/blob 透传 AbortSignal；SSE `notifications/message` 映射、取消、断线重连刷新（EventSource 自动带 `Last-Event-ID`）。
- `client/chat-controller.mjs`：会话 controller：
  - 初始化 `state` → viewModel（messages/sessions/projects/sessionId/workspace/model/running/pendingApprovals）；
  - `send`：附件经 `attachment_upload` 上传后走 `chat`，text/reasoning/工具流式事件、真实后端 `transcript`/`state`/`turn_done`、取消、错误更新 viewModel；
  - `approval_request`/`approval_timeout` + `approve`/`deny`/`approval.respond`（含 `remember`）；
  - `stop`、`sessionSelect`、`sessionNew`、`stateRefresh`；refresh 版本号防旧响应覆盖，dispose 释放请求/订阅。
- `webxui.app.json` + `pages/chat.json`：页面壳（侧栏/头部/Transcript/ApprovalList/Composer）绑定 controller `chat`，intent 白名单显式声明；catalog 按需只含页面使用组件。
- `client/conversation/`：从 webxui 仓 `src/kit/conversation/` vendored 的 Conversation Kit 快照；`sync-conversation-kit.mjs --check` 校验一致性。
- `client/AgentSidebar.svelte`：会话侧栏含本地会话搜索/空态、置顶、重命名、归档/恢复、分支、二次确认删除；项目与会话列表来自 viewModel。
- `client/host.ts`：启动时经 `slash_suggestions` capability 预取斜杠命令/技能，并注册 Conversation Kit 补全 provider（`/` 与 `/skill:`）。
- `client/ApprovalList.svelte`：审批卡片（批准/本会话始终允许/拒绝，显示 tool_name/arguments/permission/requires_write）。
- `client/SettingsPanel.svelte` + `SettingsPresets.svelte` + `SettingsMcp.svelte` + `SettingsExtensions.svelte` + `SettingsProjects.svelte` + `DirectoryPicker.svelte`：设置面板已迁移通用界面偏好（下一步建议胶囊）、Agent 预设管理（新建、编辑、激活、删除）、MCP 项目分配（列表、新增/编辑、二次确认移除、诊断、工具开关）、扩展启用状态（刷新列表、启用/停用）与项目管理（打开/新建/重命名/迁移/删除/定位、图形化目录选择、未分组会话工作空间迁移），经 controller intent 调用 `presets_*` / `preferences_*` / `mcp_*` / `extensions_*` / `project_*` / `ungrouped_migrate` / `list_directories` capability。
- `client/AgentSidebar.svelte` + `AgentSessionRow.svelte`：按项目分组展示会话树（可折叠/展开）、选择项目作为新会话工作区、项目定位/重命名/二次确认删除，以及“项目管理”入口直接打开设置的项目页签。
- `client/ComposerToolbar.svelte`：输入工具栏已迁移本会话模型/推理等级、Agent 预设与审批模式选择，分别调用 `session_set_options` / `preset_activate`，选项通过 `provider_catalog` / `presets_list` 按需加载。
- `client/AgentTabs.svelte` + controller：子会话标签（查看子会话列表、打开/切换/关闭标签、子会话只读输入）；历史轮次来自 `history_turns`，state 只返回最后 20 轮时按 `before_turn` 自动补拉到当前已加载消息覆盖的最早轮次；Conversation Kit `Transcript` 增加 `turns` 轮次导航（点击轮次跳转并高亮）。
- `client/QueuedPrompts.svelte` + Composer `allowQueue`：跨轮待发送队列（运行中回车/排队按钮入队、编辑/移除、立即插话、回合结束后等待真实 `turn_done` + `state(running:false)` 再自动发送；失败放回队首，切换/新建/fork/删除会话清空队列；含附件的队列消息不允许插话）。
- `client/FilePreview.svelte` + Transcript 附件按钮 + `ComposerAttachments`：消息附件入口经 `file_preview` 打开文件预览（图片大图/文本内容/其他类型提示），支持 `file_download` 下载与 `reveal_path` 定位；待发送图片在输入区显示本地缩略图并支持灯箱放大。
- `client/ContextUsage.svelte` + controller：上下文用量浮层，展示占用/阈值/累计用量/缓存命中、历史压缩卡片与上下文维护记录，并消费 `usage`/`compaction`/`context_maintenance` SSE 事件。
- 推理/工具过程：controller 将消息拆为正文、`reasoning` 与 `toolCalls`，流式期间按结构化字段更新；Conversation Kit `Transcript` 用折叠块展示思考过程与工具调用；真实 `session_title`/`job_settled`/`subagent_started`/`refusal`/`compaction.summary` 事件已接线。
- `client/BackgroundTasks.svelte` + controller：后台任务列表、运行中/已结束命令、查看输出、停止/移除/清空，并展示主会话/子会话运行任务；经 `jobs_*` / `background_tasks_clear` capability。
- 长会话分页：Transcript 支持 `hasMore`/`loadingMore` 与“加载更早消息”入口（滚动到顶部或点击触发），controller 经 `session_view` 前置更早消息并保持滚动位置。
- 移动端布局：根 Row 使用 `responsive: "stack"`，窄屏侧栏改为顶部可滚动区域、头部换行、设置面板纵向排布，页面无横向溢出。
- 产出文件链接：controller 从助手 `write_file`/`edit_file` 工具调用提取本轮改动文件，Transcript 展示产出文件按钮并通过既有 `attachmentOpen`/文件预览流程打开。
- 斜杠命令：`/help` `/new` `/model` `/export [json]` `/rewind` `/retry` 在 controller 本地执行（导出经 `session_export` + `DownloadTrigger`）；`/clear` `/compact` 与 `/skill:<name>` 继续交给后端 chat。
- 取消与运行态：真实 `cancelled` → `turn_done` → `state` 顺序下不提前 drain、不丢队列；用户停止后不自动发送；迟到 `state(false)` 不覆盖新回合运行态；context 压缩实时摘要读取 `summary`。
- 扩展桥：`client/extensions/` 接入 WebXUI App；`bridge.mjs` 在 host 启动时加载 active content/interactive 扩展，内置 Mermaid/公式/question 与外部插件扩展（`ui-token`）共用同一协议；`ExtensionFence`/`ExtensionMath` 与 Conversation Kit 的 math renderer / Markdown DOM 增强器负责挂载渲染，主题/会话上下文同步，扩展停用/替换热卸载并回退代码块/原文。
- 面板扩展：`ExtensionPanelBar` + `ExtensionPanelHost` 按 `placement` 渲染 topbar/sidebar/drawer/composer 入口，右侧抽屉 iframe 接收 `init`/`theme`/`context`，`insertPrompt`/`newSession`/`openFile`/`revealPath`/`notify`/`close` 映射到 controller intent（`openFile`/`revealPath` 携带 `workspace` 并透传到预览/下载/定位）；`panel_token` capability 由 host 拦截到宿主 `ui-token` 接口，扩展停用/刷新会关闭已打开面板；旧版 pin/摘要胶囊跟踪 [#113](https://github.com/webxxxxx/plugins/issues/113)。
- question 交互：`interaction-store.mjs` 恢复待选/重放已答；controller 发送时携带 `interaction_responses`，Composer 支持有待提交选择时无文字提交，扩展状态热更新后重启渲染。
- controller 拆分：领域逻辑拆到 `client/controller/`（`message-view.mjs` 消息/附件/命令纯变换、`settings.mjs` 设置读取与写入 intent、`panel.mjs` 面板、`files.mjs` 预览/下载/定位、`tasks.mjs` 后台任务、`queue.mjs` 队列），`chat-controller.mjs` 只保留会话运行态、事件、发送与 intent 路由；`tools/size-lint.mjs` 已覆盖 `webxui/client/**` 的 `.js/.mjs/.ts/.svelte`，chat-controller 以 1196 行基线棘轮只降不升。
- 设置表单失败保持：设置写入 intent 完成后在 `settings` 中记录 `actionSeq`/`actionAccepted`；SettingsPresets/SettingsMcp/SettingsProjects 提交后等 action 结果，失败时保留表单草稿并显示错误，成功才关闭表单；SettingsPanel 错误横幅与当前页签内容同时渲染。
- 集成测试 catalog 去重：`plugins/agent/webxui/catalog-spec.json` 为 build.mjs 与 webxui 集成测试共享的组件 catalog 源；`tests/agent-web-app.test.ts` 增加 payload `catalog.json`、`webxui-app-build.json.manifest` 与源清单/模块文件存在性的新鲜度断言。
- `client/theme.mjs` + `agent-app.css` + `build.mjs`：主题初始化（读取系统偏好或 localStorage）、头部亮/暗切换、WebXUI tokens CSS 链接注入（host CSS 随 index.html 加载）。
- `client/host.ts` + `build.mjs`：Vite 构建 host/controller/组件共享 Svelte runtime chunk 到 `package/payload/web/agent-app/`；host 装配 `pluginUI` transport → `CapabilityRuntime` → App Runtime effects，自动加载 `#app`。
- host 按 catalog 注入内置适配器（#163）：host 改用 `@webxxxxx/webxui/host-light` 的 `createWebAppRuntimeWithAdapters`，只注入 catalog 使用的 `Row`/`Column` 适配组件；Vite alias 直接解析 `src/runtime/components/*Adapter.svelte`，未使用的内置 adapter chunk 不再产出。payload 从约 1.5MB/215 文件降到约 516KB/43 文件（预算上限 700KB/60 文件，由 `tests/agent-payload.test.mjs` 校验）；webxui 集成测试同时覆盖轻量注入入口与默认入口。
- `tests/webxui-app-controller.test.mjs`：controller/transport Node 回归（22 项）；`tests/agent-payload.test.mjs` 校验 payload 预算与内置适配器裁剪；`tests/extensions-bridge.test.mjs`、`content.test.mjs`、`extensions.test.mjs`、`interaction-store.test.mjs`、`panel-bridge.test.mjs` 覆盖扩展桥与协议。
- 跨仓测试（webxui 仓）：
  - `tests/agent-web-app.test.ts`：构建并加载 app，state/发送/流式/审批集成，并校验 payload catalog/manifest 新鲜度；
  - `tests/agent-web-app-browser-*.test.ts`（core/runtime/settings/extensions 四个文件）+ `tests/helpers/agent-web-app-*.ts`：fake `/rpc`+SSE Chromium 冒烟（侧栏/头部、项目树与工作区选择、主题初始化/切换、输入工具栏、子会话标签与历史轮次导航、跨轮队列与插话、斜杠命令、取消事件顺序与队列隔离、附件缩略图/大图与文件预览下载定位、上下文用量、推理/工具折叠、后台任务、长会话分页与 2000 条虚拟滚动、移动端布局、新建/切换会话、重开恢复、发送/流式、审批、取消、settings 偏好/预设/MCP/扩展/项目管理、设置表单失败草稿保留、扩展桥 mermaid/公式/question/外部扩展/panel 热更新）；
  - `tests/agent-web-app-live.test.ts`（`SVCD_LIVE=1`）：真实 svcd/agent 后端 Chromium 冒烟（新建会话、发送/流式、重开恢复、取消、工具审批→批准完成、长会话虚拟滚动、question 交互提交与持久化）。
- `sync-conversation-kit.mjs`：从 `WEBXUI_ROOT/src/kit/conversation` 同步 vendored 快照；`node plugins/agent/webxui/sync-conversation-kit.mjs --check` 作为一致性门。

已拆分的后续工作：
- panel summary/pin 常驻胶囊与内容扩展 turn 增强挂载：[plugins#113](https://github.com/webxxxxx/plugins/issues/113)。
