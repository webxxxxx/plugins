# ADR-0189：WebXUI Flow Request 待办与 Agent 受管会话只读跳转

- 状态：Accepted（2027-01-02；已实现，验证结果见文末）
- 关联：ADR-0186 §4/§6/§8、ADR-0187、ADR-0188、plugin-manager ADR-0083、ticket #278、WebXUI workbench ADR-0015/0129
- 上游事实：plugin-manager main `75974487` 的 operator Request HTTP/CLI/MCP 入口（#1191，实现 `ceaf974a` 合入 `333e18f0`）

## 背景与当前代码事实

### 1. 现有 WebXUI 工作台待办

- `plugins/webxui/package/payload/web/workbench.html` 的待办抽屉目前只包含 `#wb-decisions`（旧 Decision 列表）和 `#wb-decisions-empty`；筛选按钮是 `data-decision-filter="pending|history"`，标题是「决策待办」。
- `workbench.js` 的 `loadPendingDecisions`/`loadHistoryPage` 通过 `wb_decisions_list` 取工作区 Decision，`decisionHandlers` 通过 `wb_decisions_resolve`/`wb_decisions_skip` 写回；`renderDecisions` 在 `workbench-view.mjs` 渲染旧列表。`updateTodoBadge` 只统计 `state.decisionCounts.pending`。
- 工作台页面已经通过同源插件页的 `pluginUI()` 持有 `hostRequest(path, init)`（`plugin-ui.mjs`）：它把相对路径前缀成 `/api/v1/`，带浏览器 session cookie，并对写请求附加 `X-Svcd-Csrf: 1`。现有后端能力仍走 `ui.invoke(wb_*)`，只有宿主 API 才能访问全局 flow Request。
- 待办抽屉只在选中复杂项目后可见（`#wb-todo-toggle` 位于 `#wb-project-view`），简单项目或未选项目时 operator 无法从工作台入口查看全局待办。

### 2. 宿主已经提供的 operator Request 入口

- plugin-manager 的 HTTP 面（`src/face/api/flow.rs`）：
  - `GET /api/v1/flow/requests`：query 支持 `run`、`flow`、`kind`、`provider`、`status`（`pending`/`resolved`/`cancelled`/`open`/`closed`/`all`）、`deadline`（毫秒或布尔）、`work_unit_id`、`cursor`、`limit`（1..=1000）；响应 `{requests:[...], next?: cursor}`，按 `(deadline_ms, run_id, request_id)` 排序。
  - `GET /api/v1/flow/requests/{id}?run=`：单条投影；跨 run 重名必须带 `run`。
  - `POST /api/v1/flow/requests/answer`：202；body 同 `flow.requests.answer`：`{group_id 或 request_id, run?, submission_id, answers}`，`answers` 必须恰好覆盖组内全部 Request。
- 投影字段（`src/daemon/flow_runtime/requests/query.rs` 的 `request_json`）：`id`、`group_id`、`run`/`run_id`、`flow`、`flow_version`、`run_status`、`work_unit_id`、`node`、`provider`、`kind`、`title`、`description`、`schema`、`owner`、`role`、`status`/`state`、`answer`、`attempt_id`、`group_kind`、`group_state`（`open`/`resolved`/`closed`）、`submission_id`、`deadline`/`deadline_ms`。
- 回答语义（`src/daemon/flow_runtime/requests.rs`、`requests/recovery.rs`）：
  - 组内答案原子提交；`submission_id` 是幂等键，相同 id + 相同答案重放返回原结果；相同 id + 不同答案返回 `submission_conflict`；已 resolve 换 id 返回 `stale_request`；已关闭组返回 `request_closed`；非法结构返回 `invalid_input`。
  - recovery 组只能 operator 回答；答案必须是对象，`command` 为 `retry`/`fail`/`mark_success`/`cancel`；`retry`/`fail`/`cancel` 拒绝额外字段，`mark_success` 必须显式带 `output`（可以是 `null`）。
- 宿主操作员入口是全局作用域；Worker 仍经保留服务 `flow` 只访问自己 provider 的 Request。浏览器页面只调用 operator HTTP 面，不调用保留服务。
- 本机运行中的 svcd 0.2.18 没有 `/api/v1/flow/requests`（实测 404）；plugin-manager `target/debug/svcd.exe` 已是 0.2.20 且包含实现。真实宿主链路需要在升级后的宿主上跑，#279 负责真实宿主端到端验收。

### 3. Agent 受管会话前端缺口

- `plugins/agent/package/payload/web/agent.js` 的会话行来自 `sessions_list`，后端已投影 `managed` 与 `managed_work_unit_id`（`plugins/agent/src/plugin/sessions.rs`）。API 级 `chat`/`retry_turn`/`approve`/`cancel` 对受管会话拒绝，但前端 `paintMessages` 仍按普通会话渲染 `question` 交互卡片，输入区也可输入；用户点击后才收到拒绝错误。
- 直接 Agent 聊天和编辑器 refine 不经过 flow，必须保持原交互。

## 决策

### 1. 作用域与唯一事实源

1. 本票实现 WebXUI 工作台的 **operator 作用域** Flow Request 待办、通用 recovery UI，以及 Agent 受管会话的只读提示/跳转；不新增 flow 能力，不做每阶段自定义恢复 UI，不做多用户分配或角色 ACL。
2. 新流程路径的人工等待只读 `flow.requests.list/get/answer`。WebXUI 不按 provider 过滤 operator 列表；回答页不调用 `flow.worker.*`，不读取/写 Worker 私有队列，也不自答 recovery。
3. 旧阶段仍按 ADR-0186 §8 使用 Decision。待办抽屉保留旧 Decision 区并明确标注「旧流程决策」，供尚未迁移的阶段使用；同一已迁移阶段不再创建 Decision。Flow Request 是 flow 托管等待的唯一待办视图。

### 2. 数据加载与回答事务

1. 待办列表用 `GET /flow/requests?status=pending&limit=100`，通过 `next` 游标拉全当前 pending 集；默认最多 50 页（5,000 条），超过上限显示错误并禁止对不完整组作答。历史用 `status=all` 每次按 `limit=100` 取一页、过滤非 pending 后按 `(run_id, group_id)` 合并；页面底部「加载更多历史」按需取下一页，不自动无限拉取，也不把历史失败伪装成空态。响应中的组状态、deadline、owner/role 等投影原样展示。
2. 打开一个组时先按 `run` + `work_unit_id` 查询所有状态并翻页，取得该组完整成员；再对每个成员调用 `GET /flow/requests/{id}?run=` 校验/刷新。只有 `group_state=open` 且全体成员 `pending` 时才启用提交，防止凭不完整列表提交。
3. 一次提交发送整个组的 `answers`，并携带 `run`、`group_id`、`submission_id`；`submission_id` 在首次提交时生成，同一表单的失败重试复用同一个 id。提交成功 202 后刷新 pending 与历史；`request_closed`、`stale_request`、`submission_conflict`、`request_not_pending`、`run_not_parked` 等冲突刷新后显示可读提示。回答失败不伪造本地已解决状态。
4. 表单按 Request 的 `schema` 渲染，覆盖 flow 共享表单子集及本票实际模板：
   - `question`：Agent `selected`（数组枚举，`maxItems=1` 单选、大于 1 多选）+ `freeText`；根 schema 字符串也能渲染（如插件夹具）。选项标签优先从 `description` 的 `- id: label` 行解析。
   - `approval`：`decision` 枚举、`remember` 布尔、`note` 文本。
   - `gate` / 通用对象 schema：按 `properties` 生成文本、数字、整数、布尔、枚举、数组枚举与 JSON 字段。
   - `recovery`：`command` 四种命令；仅 `mark_success` 显示并要求 `output` JSON，空文本不是合法 JSON；显式 `null` 合法；其它命令不发送 `output`。
- 根 schema 为字符串/数字/布尔等标量，或对象显式声明 `additionalProperties` 为 `true`/schema、含不支持断言/联合类型时，按 JSON 字段或标量输入兜底；不静默丢弃未知字段。客户端校验 schema 子集（类型、required、enum/const、min/max、min/maxItems、min/maxLength）后，服务端仍做最终校验。
5. 提交失败路径有稳定文案：网络错误提示「结果未知，重试复用同一提交标识」；组关闭/迟到提示已关闭并刷新；表单校验错误停留在表单。

### 3. 工作台 UI

1. 将抽屉改为两块：上方「Flow 请求」（`#wb-flow-requests`、`#wb-flow-requests-empty`），下方「旧流程决策」（保留 `#wb-decisions`、`#wb-decisions-empty`、原有 `#wb-decision-filter-*` 控件和 id）。顶栏新增全局「待办」入口（`#wb-flow-todo-open`），无项目时也能打开 operator 全局待办；`workbench.html?todo=1` 自动打开抽屉，供 Agent 受管会话跳转（入口与关闭落点已由 ADR-0191 收口：首页 `#flow-todo` 打开待办专用视图，关闭回首页）。
2. 同一个 `pending`/`history` 过滤器作用于两块内容；flow 部分支持列表刷新、打开组、提交、查看已处理/已取消状态与答案摘要。保留旧 Decision 处理逻辑，旧流程回归不被改造。
3. 刷新来源：抽屉打开、手动刷新、窗口 focus/可见性恢复、现有工作台 SSE 事件触发，以及页面可见时的轻量轮询（有 pending 时较短，失败退避）。轮询失败不覆盖最后一次成功数据，只显示刷新错误；事件/轮询不是事实源。
4. 界面展示 `kind` 模板标签、`flow`、`run`、`node`、`provider`、`work_unit`、`status`、`group_state`、`deadline`、`owner`、`role`、`submission_id`（有则显示）与答案摘要；不展示/不推断 ACL 权限。
5. 新增模块：
   - `workbench-requests-model.mjs`：分组、模板、deadline/答案/错误文本与组答案构造，纯函数，Node 可测；
   - `workbench-request-schema.mjs`：schema 子集字段描述、初值、客户端校验与单条答案构造；
   - `workbench-request-fields.mjs`：按字段描述渲染文本、数字、布尔、枚举、多选和 JSON 控件；
   - `workbench-requests-controller.mjs`：operator HTTP transport 编排、分页、打开组、提交幂等、刷新与错误态，不碰 DOM；
   - `workbench-requests-view.mjs`：只渲染 DOM 与绑定额外控件，不直接请求。
   - `workbench.js` 只做接线与全局入口；新增样式放 `workbench.css`，使用 `--wx-*` token。

### 4. Agent 受管会话

1. Agent UI 从当前会话行读取 `managed`（`sessions_list`/`state` 既有投影）；受管会话在 header 显示「Flow 托管 · 只读」状态条和「打开 Flow 待办」按钮，输入区禁用，消息中的交互卡片以 `readOnly` 渲染。
2. 跳转通过 `POST /api/v1/plugins/webxui/ui-token` 取得同源插件 URL，拼 `workbench.html?todo=1&workspace=<当前受管会话工作区>`，打开新窗口；token 获取失败只显示错误，不伪造可用链接。待办专用视图点 X/Escape 回 `index.html?workspace=...` 并打开对应复杂项目（ADR-0191）。
3. 非受管会话、直接 Agent 聊天与编辑器 refine 不使用该分支，交互/输入保持原行为。受管会话的真实回答入口是 flow Request 待办。

## 验证方式

- `node scripts/workbench-requests-ui-test.mjs`：模型/控制器单测覆盖分组排序、模板类型、schema 字段、问题/审批/recovery 校验、答案精确覆盖、提交幂等重试、迟到/关闭/冲突错误、刷新与分页。
- `node scripts/workbench-ui-test.mjs`：既有工作台纯逻辑回归；补充待办抽屉/新模块接线与旧 Decision 保留断言。
- 真实浏览器 smoke（headless Edge）：临时项目与 operator HTTP 链路上创建/查询待办、回答问题、审批/恢复提交、重复提交与迟到提示、刷新状态；Agent 受管会话只读提示与跳转。
- `cargo test --offline -- --test-threads=1`（plugins/webxui 全量）与 `cargo test --offline --bin agent -- --test-threads=1`；Node 语法检查。
- 真实宿主需要包含 operator Request HTTP 面（plugin-manager `333e18f0` 之后）的 svcd；本机 0.2.18 只能验证旧 UI 和报错提示，真实宿主端到端由 #279 记录。

## 实现回填（2027-01-02）

- 实现文件：
  - WebXUI：`plugins/webxui/package/payload/web/workbench-requests-model.mjs`、`workbench-request-schema.mjs`、`workbench-request-fields.mjs`、`workbench-dom.mjs`、`workbench-requests-controller.mjs`、`workbench-requests-view.mjs`、`workbench.js`、`workbench.html`、`workbench.css`、`workbench-view.mjs`；测试/冒烟 `scripts/workbench-requests-ui-test.mjs`、`scripts/flow-requests-smoke.mjs`、`scripts/workbench-ui-test.mjs`。
  - Agent：`plugins/agent/package/payload/web/agent-managed-session.js`、`agent-toast.js`、`agent.js`、`index.html`、`agent.css`；测试 `tests/managed-session.test.mjs`、`tests/ui-dom.test.mjs`。
  - 文档：本 ADR、`plugins/webxui/README.md`、`plugins/agent/README.md`、`docs/workbench-runbook.md`、ADR-0186 状态行。
- 两轴 review 后修复（`564aae9` 之后）：Agent `agent.js` 抽取 toast、待办跳转/只读 guard 到模块，文件行数 9809 → 9806（净减，避免继续抬高既有超限）；移除未使用 controller 方法/字段；focus/visibility/decision SSE 刷新改为覆盖 pending+history；pending 保持 `limit=100`，历史改为一页一 cursor 的「加载更多历史」按需分页；显式 `additionalProperties` 改为 JSON 兜底；recovery 非 mark_success 时隐藏 output；列表/详情网络错误不再使用“提交结果未知”文案；补充对应单测与浏览器断言。
- 验证结果（worktree `feat/278`，基于 plugins main `23439ee`）：
  - `node scripts/workbench-requests-ui-test.mjs`：**20 passed**（分组/模板/schema/校验/答案覆盖/幂等重试/迟到关闭/刷新与静默重绘/错误文案归类/默认分页/历史按需分页）。
  - `node scripts/workbench-ui-test.mjs`：**65 tests passed**（旧工作台回归 + 待办抽屉/新入口断言）。
  - `node scripts/flow-requests-smoke.mjs`：**20/20 passed**（headless Edge，本地假宿主，真实 DOM；待办列表、根字符串/对象问题、审批、recovery output 条件显示与 mark_success 校验/null output、迟到拒绝、历史只读）。
  - Agent：`node tests/managed-session.test.mjs` 通过；`node tests/ui-dom.test.mjs` 的 managed-session 只读/跳转用例通过，后续在既有 `running state sync` 基线失败（与本票无关，未宣称完整套件全绿）。
  - WebXUI Rust 全量 `cargo test --offline -- --test-threads=1`：**337 passed / 0 failed**（234.07s）。
  - Agent Rust 全量 `cargo test --offline --bin agent -- --test-threads=1`：**243 passed / 0 failed**（21.78s）。
  - WebXUI SPK：`plugin-tools build` 成功（289 files，13,834,240 bytes，文件 sha256 `be8c99fde4f582df9b12bc76f45e1a84dce6e0eeab063a188e11c7d202341419`），`plugin-tools check` 退出 0（unsigned）；安装到 release svcd 0.2.20（plugin-manager main `75974487`）临时实例，**真实浏览器临时项目 operator 查询/回答冒烟 10/10 passed**（fixture request journal，临时项目 `Flow UI Smoke`；data/Edge/项目临时产物已清理）。本机 debug svcd 在同一插件页静态资源路径出现 `svcd-server-loop` stack overflow，release 构建运行正常；真实宿主证据以 release 为准。
  - Agent SPK：`plugin-tools build` 成功（228 files，12,570,624 bytes，文件 sha256 `a7f5d9237b908494a64541cd922242f723b52073ab13e42cfe975ffe4604fab6`），`plugin-tools check` 退出 0；未安装到真实宿主。
  - `node tools/size-lint.mjs`：6 条既有超限；`agent.js` 既有超限但净减到 9806 行（main 为 9809），新增文件在预算内，未调整白名单。
- 未解决项/边界：
  1. #279 真实宿主全链路仍未做：需要 Agent 插件、真实模型、真实 flow worker 服务与真实宿主升级；本票只验证 operator Request HTTP 面 + WebXUI UI + fixture journal。
  2. 本次临时宿主 `auth required: false`，未验证带密码宿主的 console session cookie/CSRF 登录态；真实部署中 operator 页面仍需 console 登录。
  3. 通用 schema 中超出 flow 共享表单子集或需要动态 `additionalProperties` 的字段用 JSON 输入兜底，不提供任意 JSON Schema 编辑器；最终校验仍由宿主完成。
  4. 旧 Decision 区保留给未迁移阶段；flow 阶段不创建 Decision。轮询在投影变化时会重绘当前表单（draft 保留，已加焦点/选区恢复）；未做虚拟列表。
