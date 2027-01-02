# 0217 Agent 托管会话直接交互（Phase 1）

- 日期：2027-01-03
- 状态：Accepted
- 关联代码：`plugins/agent/package/payload/web/agent.js`、`agent-managed-session.js`、`agent.css`、`index.html`、`plugins/agent/src/plugin/chat.rs`、`approvals.rs`、`managed/{turn.rs,runner.rs,requests.rs}`；`plugins/webxui` 仅作为 flow RequestGroup 现有事实源，不改代码

## 背景

用户现场看到 Agent 的 flow 托管会话被标为“Flow 托管 · 只读”，输入区和问题/审批卡片都被禁用，待办必须跳到 WebXUI。用户要求：去掉只读状态，允许在 Agent 会话里直接对话；如果用户直接在对话中处理了待办，不需要再跳到 WebXUI。

事实：

- Agent UI 在 `agent.js` 多处把 `view.managed` 并入只读：输入框/发送按钮/工具栏禁用、`blockManagedSend` 拦截、消息 `readOnly` 使 question 卡片禁用；`agent-managed-session.js` 只提供 WebXUI 跳转；后端 `chat_inner`、`approve`、`cancel` 对 `session_is_managed` 直接拒绝。
- 托管会话是后台会话（`ManagedSessionMarker` 带 `work_unit_id`），不是 Agent 当前 active 会话；公开 `chat` 必须显式带 `session_id` 才能操作它。Agent core 的 `session.steer()` 已支持运行中插话并在下一个模型步骤并入当前回合。
- 托管 Worker 的 `needs_input` 通过 `build_request_group` 生成 flow RequestGroup：`question` 的 schema 是 `{selected: string[], freeText: string}`，`approval` 的 schema 是 `{decision: approve|deny, remember, note}`，`gate` 是 `{decision, feedback}`；一个组可同时包含多个问题/审批。Flow RequestGroup 由宿主 `flow.requests.*` 管理，worker 插件按自身 provider 只能回答非 recovery 的请求；recovery 只能由 operator 回答。
- Agent 的 question 交互卡片已经存在于模型回合 transcript 中；托管审批走 `ManagedApprovalGate`，不进入普通 `ApprovalBridge` 的 `pending_approvals`，因此托管会话通常没有 Agent 原生审批卡片。
- WebXUI 的 Flow Request 表单是一整套独立模块（schema/fields/model/controller/view）。用户确认不建议本轮把所有 gate/recovery 也搬进 Agent；选择先做 Phase 1，gate/recovery 留在 WebXUI。

## 决策

1. **托管会话开放直接交互**：
   - 去掉 `view.managed` 造成的输入、发送、工具栏、消息交互只读；#313 初版保留非只读横幅，**#315 根据用户反馈移除常驻横幅**，把“打开 Flow 待办”降为顶栏仅托管主会话显示的按钮；**#317 改为图标按钮，#318 改用独立 `inbox` 图标**（G1–G4 gate 与 recovery 仍去 WebXUI）。
   - 公开 `chat` 不再拒绝 managed 会话；UI 的 chat/steer 请求显式携带 `session_id`。空闲时可启动普通用户回合；运行中可 `steer` 插话，普通用户回合的审批继续走现有 `approve`（托管审批不在普通审批桥中，互不影响）。
   - `cancel` 仍对 managed 会话禁用（避免把 flow Attempt 直接取消成 recovery）；Agent UI 对 managed 会话不显示停止按钮，只允许输入/插话。托管 Worker 若要启动模型回合而会话正被用户回合占用，等待会话空闲后继续；等待期间尊重 lease lost/cancel。

2. **question-only 待办走现有问题卡片**：
   - Agent UI 的问题卡片对 managed 会话恢复交互；提交仍走 `chat` 的 `interaction_responses`。
   - `chat` 检测 managed 会话当前 `PendingRequests`：若响应匹配一个纯 question 的待办组且覆盖该组全部问题，按 `PendingRequest::Question` 映射构造 answers，调用宿主 `flow.requests.answer`（Agent 插件 principal，非 recovery），不启动普通用户回合；成功后由 flow 创建回答 Attempt，托管 Worker 继续。
   - 若组中还含 approval（混合组），问题卡片提交明确返回“请到 Flow 待办面板处理”，不启动用户回合；用户在该面板一次提交整组。

3. **含 approval 的待办由 Agent 内轻量 Flow 待办面板处理**：
   - 在 Agent 会话的 messages 下方、composer 上方新增 Flow 待办面板；只展示当前 `managed_work_unit_id` 的 pending 组，且只处理包含 `approval` 的组（纯 question 组仍由问题卡片处理，避免重复表单）。混合组里的 question 字段也由面板渲染，整组原子提交。
   - 面板通过 `hostRequest` 调用宿主 operator HTTP `GET /api/v1/flow/requests?work_unit_id=...&status=pending` 与 `POST /api/v1/flow/requests/answer`；提交带 `group_id`、`submission_id` 与按 request id 索引的 `answers`。字段按 request schema 的 question/approval 子集渲染并做基础校验。
   - 面板只展示 question/approval（Phase 1 排除 gate/recovery），不新增 host 能力、不改 WebXUI。

4. **不产生重复推送**：flow RequestGroup 仍是唯一事实源。Agent 里回答 question/approval 后，同一个 RequestGroup 在宿主变为 resolved；WebXUI 待办列表自动不再显示 pending，历史显示其结果，不需要额外通知或镜像。G1–G4 gate 与 recovery 仍通过顶栏“Flow 待办”按钮去 WebXUI。

## 取舍

- 保留 flow RequestGroup 而不是让 Agent 自己存一份待办：避免双写和两边状态分叉；代价是 Agent UI 需要读宿主 operator API。
- 不在本轮内联 gate/recovery：gate 需要完整流程门禁 UI，recovery 是 operator-only 高风险裁决；先保留 WebXUI，等 Phase 1 稳定后再评估 gate。
- 不把 WebXUI 整套请求表单复制进 Agent：只为 approval/混合组提供轻量 schema 面板，question-only 复用已有问题卡片；减少重复 UI 和代码体积。
- 允许普通用户回合与 flow Worker 并发会导致 `session_busy`，通过 Worker 等待空闲解决；代价是用户长回合会延迟 flow Attempt（租约心跳继续），不静默丢失。
- 不开放 Agent UI 取消 managed 会话：避免用户误把 flow Attempt 取消成 recovery；需要取消时由 flow/operator 入口处理。

## 验证方式

- Agent Rust 测试：managed 会话公开 chat 可带 session_id 启动/steer 用户回合；question-only pending 组的 interaction_responses 路由为 flow.requests.answer，不启动普通回合；混合/含 approval 组拒绝走问题卡片；`approve` 对普通用户回合审批可用且不影响托管 gate；`managed_start_turn` 遇到 session_busy 等待并在 lease lost/cancel 时正确收尾。
- Agent UI 测试：`agent-managed-session` 判定、Flow 待办面板的分组/草稿/answers 构建与 hostRequest 请求体；managed 无只读文案、输入可用、无停止按钮。
- 构建 Agent SPK、安装并重启；确认运行版本、当前 run 影响说明；真实宿主验证托管会话输入/插话与待办面板（如当前 run 没有待办，至少用 API 检查面板数据源与静态断言）。

## 实现事实（2027-01-03）

- `plugins/agent/src/plugin/chat.rs`：移除 managed 会话的 `chat` 拒绝；managed 且带 `interaction_responses` 时先调用 `answer_managed_question_from_ui`，命中纯 question 的 pending 组则 `flow.requests.answer` 并返回 `{answered:true, flow_request:true}`，不启动普通回合。提交同时带输入框文字/附件、或混入不属于当前 pending 的问题响应时明确报错；`cancel` 在查询内存之前就拒绝 managed；`steer` 继续使用 core 的 steering queue，在下一模型步骤并入当前回合。
- `plugins/agent/src/plugin/managed/ui_answer.rs`：从 session override 的 managed marker 取 `work_unit_id`，读取 `ManagedWorkUnit.pending`；仅当组内所有 pending 都是 `Question` 时，按 `request_id` 构造 `{selected, freeText}` answers，`submission_id = agent-ui-<group_id>-<sha256(answers)>`；含 approval/gate 的组由前端 Flow 待办面板整组提交。
- `plugins/agent/src/plugin/managed/start_wait.rs` 与 `runner.rs`：托管 Worker 启动模型回合前循环检查会话是否空闲；`managed_start_turn` 遇 `session_busy` 重试。等待期间 lease lost、心跳过期、`cancel_requested` 分别走 interrupted/cancelled 收尾，新增 `cancelled_finish`。用户长回合继续持有心跳租约，flow Attempt 不被静默取消。
- `plugins/agent/src/plugin/approvals.rs`：去掉 managed 拒绝，普通用户回合的待审批仍进入 `ApprovalBridge`，`approve` 可用；托管 flow approval 仍由 `ManagedApprovalGate` → flow RequestGroup 处理，不进入普通审批列表。
- Agent UI：`agent.js` 移除 `blockManagedSend`，输入/发送/工具栏/问题卡片放开，managed 不显示停止按钮；`chat` 和 `steer` payload 显式带 `session_id`；收到 `data.flow_request` 时清除乐观 running、刷新会话与面板；面板通过递归 `setTimeout` 每 2 秒刷新（不使用 `setInterval`）。`agent-flow-requests.js` 仅聚合含 approval 且所有 kind 都在 question/approval 内的组，整组排除含 gate/recovery/未知 kind 的组；按 schema 渲染 question/approval 字段，`POST /api/v1/flow/requests/answer` 提交整组 answers。`index.html` 增加 `flow_requests` 容器，`agent-flow-requests.css` 为新面板样式。
- 后续修订（#315，2027-01-03）：用户要求去掉顶部常驻状态条；移除 `managed_banner` 的 DOM/CSS/status 显隐逻辑，`managed_open_todo` 移入 `header_actions`，仅在托管主会话显示，文案为“Flow 待办”。顶栏 `status_text` 的“Flow 托管/运行中”状态保留。ui-dom 新增断言：横幅节点不存在、按钮位于 header_actions、直接会话隐藏、托管会话可点击并打开 `workbench.html?todo=1&workspace=...`。
- 版本：Agent 0.41.155；changelog 0.41.155；README/runbook/WebXUI README 同步。`plugins/webxui` 代码未改；同一 flow RequestGroup 在 WebXUI 侧自动变 resolved。
- 后续修订（#317，2027-01-03）：用户反馈文字按钮在固定 30x30 的 `header_actions` 按钮中被挤成竖排；`managed_open_todo` 改为 icon-only，`setupToolbarIcons()` 用现有 `configure` 配置 `taskList` 图标与 title/aria-label，HTML 清空文本。ui-dom 断言按钮含 SVG、无文本、位于 header_actions、托管主会话可见、直接会话隐藏、点击跳转不变。
- 后续修订（#318，2027-01-03）：用户反馈顶栏出现两个相同的清单图标；`taskList` 与 Deck 面板入口 `icons/deck.svg` path 相同。`ICON_PATHS` 新增独立 `inbox` path，`managed_open_todo` 改用 `inbox`；ui-dom 静态断言 `inbox` 与 `taskList`/`icons/deck.svg` 不同、`agent.js` 使用 `inbox`，并在浏览器中检查 header_actions 内 Flow 待办图标 path 不与其他按钮重复。部署：Agent 0.41.158 SPK 12,654,080 B（sha256 `1a44b24394f48f52067da8410b9eec87ba3952a9c39a5dadd54377c2ad1b65ee`），安装为 PID **5600** running；安装的 `agent.js`/`agent-icons.js`/`index.html` 与源码哈希一致，`configure('managed_open_todo', 'inbox', ...)` 与 `inbox` path 均在安装文件中。安装时 PdfCraft 新 run `run-1798910549146-0` 停在 `require` G1（等待人工确认），托管运行中 Attempt 为 0，重启未打断 agent 回合。
- 后续修订版本：Agent **0.41.158**（#318 图标去重；Agent 0.41.157 为 #316/#317 发布；0.41.156 为 #314/#315 发布）。

## 验证记录

- Rust：`cargo test --offline` **264 passed / 0 failed**。新增用例覆盖 managed 会话直接 chat、运行中 steer、question 卡片写回同一 RequestGroup、混合 question+approval 组拒绝问题卡片只答一半、普通用户回合审批桥、用户回合阻塞时托管 Worker 等待空闲后在下一模型回合启动。
- Node：`flow-requests.test.mjs`、`managed-session.test.mjs`、`question-recommendation.test.mjs` 通过；JS 语法检查通过。
- DOM：`ui-dom.test.mjs` 抛出 `ui-dom managed session direct interaction test passed` 与 `ui-dom managed flow approval panel test passed`；全量仍在既有 `running state sync` 基线用例失败（同一失败在未改动的 HEAD 基线复现，runbook #278 验证记录已注明），与本票改动无关。
- 静态自检：`git diff --check` 通过；manifest/changelog JSON 解析通过；`node tools/size-lint.mjs` 报 6 条既有超限（与基线一致，无新增）。
- 构建/安装：Agent **0.41.155** SPK `12,663,808 B`（sha256 `3d72ffdebc5576cc857c93c1c430174f7fefaefe661c75a0676e9611806c7e14`）构建通过；安装为 PID **20848** running。安装后的 `agent.exe` 与分支构建产物 sha256 一致，`agent.js`、`agent-flow-requests.js/css`、`agent-managed-session.js`、`index.html`、`agent.css` 与源码 sha256 一致；WebXUI 保持 0.3.223。
- 部署对现场的影响：安装时 PdfCraft run `run-1798903374007-0` 的 dev Attempt `:3` 正在运行；重启后该 Attempt 被租约判为 interrupted（`lease_lost — worker lease expired`），flow 打开 recovery 请求 `recovery-attempt-att-wu-run-1798903374007-0:dev:1:3`。按用户确认，以 operator API 提交 `command=retry`（submission_id `dsh-operator-recovery-wu-run-1798903374007-0-dev-1-3-retry-1798909076718`），flow 接受并创建 Attempt `:4`。随后 Agent 走既有 `recovered_from_transcript` 恢复路径，其 `record_turn_started` 只记首个 turn，导致取到较早的“票 4 已完成”文本，dev 节点提前完成；`dev_check` 因 #06/#07 仍 open 而失败（run status=failed）。该恢复问题与本次直接交互改动无关，但已记录为后续修复项；本轮未在真实 PdfCraft 会话上执行直接对话/待办面板的交互验证（避免再次扰动），而由 Rust/Node/DOM 测试与安装资产哈希覆盖。
