# ADR-0191：WebXUI 工作台入口收口与 Flow 待办卡片精简

- 状态：Accepted（2027-01-02）。票 #286。
- 关联事实：`plugins/webxui/package/payload/web/{index.html,workbench.html,workbench.js,workbench-requests-view.mjs,workbench.css}`、`plugins/webxui/package/payload/web/projects/app.js`、`plugins/agent/package/payload/web/{agent.js,agent-managed-session.js}`；相关合同见 ADR-0189（Flow Request UI 与 Agent 只读跳转）、ADR-0190（全链路工作台 UI）。

## 背景与事实

- WebXUI 首页 `index.html` 已经是复杂项目的正式入口：选中 complex 项目后，`renderComplexStage` 以 `workbench.html?embed=1&project=<webxui-project-id>&tab=<tab>` 内嵌工作台；`.wb-embed` 会隐藏工作台页头和项目侧栏。
- 独立 `workbench.html` 仍保留项目列表、新建项目表单、页头「返回 WebXUI 项目页」与「待办」入口；这些内容与首页的项目树/新建项目表单重复，且正常情况下只有 Agent 待办跳转 `workbench.html?todo=1` 会暴露它。
- Agent 受管会话「打开 Flow 待办」由 `agent-managed-session.js::flowRequestsTodoUrl` 拼 `workbench.html?todo=1` 并在新窗口打开；当前 `wb-todo-close` 只收起抽屉，用户关闭后停留在独立工作台页面，既没有回到首页，也没有打开刚才项目的上下文。
- Flow 请求卡片当前由 `workbench-requests-view.mjs::renderGroupMeta` 把 `flow / run / node` 与 `provider / 工作单元 / Attempt` 两行运行内标识展开在列表卡片上，标题行还显示模板徽标，无期限时固定显示「无期限」；操作员现场反馈这些信息大多无用且视觉杂乱。展开详情的 Request 表单本身仍需要这些字段用于排障。

## 决策

1. **首页是唯一项目入口。** 直接打开 `workbench.html`（既非 `embed=1` 也非 `todo=1`）时重定向到 `index.html`；独立项目列表/新建项目页不再作为可停留页面。`embed=1&project=<id>` 继续作为首页内嵌的复杂项目工作台。
2. **待办专用深链。** `todo=1` 非内嵌模式是待办专用视图：沿用 `.wb-embed` 隐藏页头与项目侧栏，自动打开 Flow 请求抽屉。Agent 跳转 URL 追加当前受管会话的 `workspace` 查询参数（`flowRequestsTodoUrl(tokenResponse, origin, workspace)`，调用方从当前会话行读取）。点 X 或按 Escape 后跳转 `index.html?workspace=<workspace>`；首页把 `workspace` 归一化（去掉 `\\?\` 前缀、统一斜杠与大小写、去尾部斜杠）后匹配 complex 项目并打开；匹配不到时正常回首页选择。没有 `workspace` 时回首页不强行选项目。
3. **首页保留全局待办入口。** 首页项目树头部增加「Flow 待办」按钮（`#flow-todo`），新窗口打开 `workbench.html?todo=1`，有当前 complex 项目时带上其 `workspace` 作为返回上下文。这样独立工作台入口退场后操作员仍可直接访问 operator 作用域 Flow 请求。
4. **待办卡片只保留操作信息。** 折叠卡片显示标题、类型徽标、处理/查看按钮；待处理时仅在确实设置了期限时显示期限，历史模式显示状态徽标；不再显示模板徽标和 `flow/run/node/provider/工作单元/Attempt`。这些运行内标识、模板、状态、负责人/角色与提交标识统一移入展开详情内默认折叠的「技术信息」`<details class="wb-request-tech">`。Flow 引擎的 RequestGroup/Request 数据契约和回答语义不变。
5. **不新增后端状态。** workspace 通过查询参数传递并由前端已有项目列表归一化匹配；不新增 Workbench 能力、不新增 flow 字段、不把选择持久化为独立事实源。

## 取舍

- 选「首页内嵌 + 待办专用页」，不继续把独立工作台项目列表当作第二套首页：避免项目选择/新建入口重复，用户从待办关闭后回到首页并能直接落到对应复杂项目。
- 待办页隐藏页头/侧栏而不是另建第三个 HTML：复用现有待办抽屉、控制器和请求表单项；代价是 `workbench.html` 仍保留本身份的内嵌/专用两种模式。
- 卡片精简不删除技术信息：放到默认折叠的详情区，排障时仍可取用；不改变控制器/模型的 Request 分组与提交逻辑。

## 验证方式

- Agent `node tests/managed-session.test.mjs`：无 workspace 时 URL 不变；有 workspace 时 URL 含 `todo=1&workspace=...`；token 失败提示不变。
- WebXUI `node scripts/workbench-ui-test.mjs`、`scripts/workbench-requests-ui-test.mjs`、`scripts/workbench-editor-test.mjs`：新增/更新断言覆盖独立 `workbench.html` 重定向、待办模式关闭回首页并带 workspace、首页 workspace 匹配与 `#flow-todo`、卡片不渲染运行内标识且详情有折叠技术信息区；`node --check` 相关 JS。
- 真实宿主部署后手动验证：Agent 打开的待办 URL 带 workspace；关闭 X/Escape 回到首页并打开对应 complex 项目；首页「Flow 待办」可打开待办；Flow 请求卡片与展开详情符合上述结构；顺便确认真实宿主的 Flow 请求可继续处理。

## 实现事实（#286）

- WebXUI：`workbench.html` 内联入口判断把 `embed=1`/`todo=1` 标成 `data-wb-mode`（`embed`/`todo`）并对其他入口重定向 `index.html`；`workbench.js` 用该模式标记运行，`todoJump`/`returnWorkspace` 下 X/Escape 走 `closeTodoDrawer()` 与纯函数 `workbenchHomeUrl` 回首页并携带 workspace；`projects/app.js` 通过 `workbench-model.mjs::matchWorkspaceProject`/`normalizeWorkspacePath` 按主工作区或 `.worktrees/**` 子目录匹配最具体 complex 项目，并新增 `#flow-todo` 打开逻辑；`index.html` 增加「Flow 待办」按钮；`workbench-requests-view.mjs` 折叠卡片移除运行内标识/模板徽标，`renderTechnicalInfo` 把技术字段收进 `<details class="wb-request-tech">`；`workbench.css` 收敛卡片内边距并补期限/技术信息样式。
- Agent：`agent-managed-session.js` 的 `flowRequestsTodoUrl(tokenResponse, origin, workspace)` 与 `openFlowRequestsTodo` 支持把当前会话 `workspace` 编入待办 URL；`agent.js` 复用 `workspaceFromSessions(view.sessions, view.sessionId)` 读取当前 workspace 后传入；`tests/ui-dom.test.mjs` 的受管会话 fixture 带 workspace 并断言实际点击后的 URL。
- 测试：Agent `node tests/managed-session.test.mjs` passed、`ui-dom.test.mjs` 的 `ui-dom managed session read-only test passed`（全量 `ui-dom` 在既有 `running state sync` 基线用例失败，与本票改动无关）；WebXUI `node scripts/workbench-ui-test.mjs` **52 passed**（含 workspace 归一化/工作树匹配/`workbenchHomeUrl` 纯逻辑用例）、`workbench-requests-ui-test.mjs` **20 passed**、`workbench-editor-test.mjs` **4 passed**；所改 JS 与 `workbench-smoke.mjs` 的 `node --check` 通过。真实宿主（2027-01-02，部署 merge `6344bf2` 后 WebXUI 0.3.211 / Agent 0.41.153；安装 JS 与 main 源文件哈希一致）运行 `workbench-smoke.mjs` **16/16 passed**：首页加载、独立 `workbench.html` 重定向 `index.html`、首页新建复杂项目并打开内嵌工作台、保存需求自动启动 delivery flow 与 7 步步骤条/取消、待办专用视图自动打开、关闭待办回首页并打开对应复杂项目、无控制台异常；临时项目/工作区已清理。
- 覆盖变化：原 `workbench-smoke.mjs` 的「simple 项目创建 → 升级为复杂项目」分支依赖独立 `workbench.html` 的 `#wb-upgrade` 按钮；本票退场独立项目页后不再有该入口，冒烟相应删除该分支，保留 `wb_project_upgrade` 后端能力但本轮不新增首页 simple→complex 升级 UI；如需保留可视化升级入口应另开票。
- 后续（#287/ADR-0192）：展开详情内工具审批（kind=approval）的参数 description 不再直接渲染，移入默认折叠的技术信息；折叠卡片与技术信息结构见本 ADR，详情可见性以 ADR-0192 为准。
