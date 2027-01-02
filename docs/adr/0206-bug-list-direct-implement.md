# ADR-0206：缺陷列表直接实施单条缺陷

- 状态：Accepted（2027-01-02）。票 #301。相关：ADR-0190（需求级全链路 flow）、ADR-0201（按票分段与步数检查点）、ADR-0202（开发集成前提交票据元数据）。

## 背景与事实

- 现场：DeckCraft 的 `req-0001` 已完成（最近 run `run-1798861256506-3` status=`succeeded`），之后用户创建缺陷 #9 `deckcraft安装后启动失败`，文件在 `plugins/DeckCraft/.scratch/deckcraft-req-0001/issues/09-deckcraft.md`；`status: open`、`kind: bug`、`labels: [needs-triage, bug]`、`blocked_by: []`，挂在该已完成需求下。
- 当前 `wb_delivery_start` 在 `requirements::ensure_startable` 中拒绝 `completed` 需求；全链路 flow 的输入是 `project_id`、`requirement_id`、`effort`、`workspace`，不是单条票据。`req-0001` 已完成，因此 #9 无法通过需求级入口进入流程。
- 开发页只渲染票据列表、类型筛选和票据详情；行内只有“查看详情”按钮，没有实施操作。旧 `wb_work_item_implement` / `wb_work_item_triage` 和旧 execution/Decision/watcher 已在 #283 删除，不能直接恢复旧编排。
- 现成可复用能力：`wb_flow_dev_segments` 按 effort 列出未完成票据并为每票渲染 `delivery-development`（单票回合）；`wb_flow_worktree_prepare`/`wb_flow_worktree_integrate` 支持 `scope: "tickets"`；`wb_flow_main_commit` 可在集成前提交主工作区票据元数据；`wb_flow_delivery_check` 校验阶段产物；`managed_turn` 支持 `segments`。
- 用户要求：缺陷列表要有“实施”操作，且不需要判断关联需求是否完成。

## 决策

1. 新增单缺陷 flow `webxui.workbench.bugfix`（文件 `plugins/webxui/package/workbench-flows/workbench.bugfix.json`），只做单条缺陷的开发与集成：
   - 节点顺序：`start → agent_prompt → policy → worktree → segments → dev → dev_commit → integrate → check → done`。
   - `worktree` 使用现有 `wb_flow_worktree_prepare` 的 `scope: "tickets"` 和 `ticket_id`；`segments` 使用 `wb_flow_dev_segments` 的可选 `ticket_id` 过滤，只生成该缺陷的一段任务；`dev` 复用现有 `delivery-development` 提示词和 `managed_turn`，`stage: "development"`、`preset: "webxui"`、`max_model_steps: 128`。
   - `dev_commit` 复用 `wb_flow_main_commit`；`integrate` 复用 `wb_flow_worktree_integrate`（`scope: "tickets"`、同一 worktree）；`check` 使用 `wb_flow_delivery_check` 的新 `stage: "ticket"` 校验该缺陷已关闭。
   - 该 flow 不经过 requirement/G1/G2/G4、build、publish，也不调用 `requirements::ensure_startable`。它不复活旧 execution/Decision/watcher。
2. 新增 `wb_bugfix_start` 能力：
   - 输入 `{project_id, effort, ticket_id}`；要求是复杂项目、票据存在且 `kind=="bug"`、未 `done`。
   - **不检查关联需求的状态**；但保留缺陷自身的 `blocked_by` 检查（有未完成依赖则拒绝），以及运行中 flow 的并发检查：项目有活跃的 `webxui.workbench.delivery` 或另一条缺陷实施 run 时返回 `started:false` + 原因/已有 run；同票已有活跃 run 时幂等返回。
   - 连续调用前同步 `package/workbench-flows`，确认无活跃冲突后登记 Agent 项目并 `start_run`。返回 `started`、`flow`、`run`、`project_id`、`effort`、`ticket_id`。
   - 该能力是 UI/宿主 API 的写能力，不加入 WebXUI Agent 预设的 16 个热路径工具，不改变 Agent 顶层工具预算。
3. 扩展两个现有能力（向后兼容）：
   - `wb_flow_dev_segments` 增加可选 `ticket_id`；有值时只返回该票的 segment，缺省行为不变。
   - `wb_flow_delivery_check` 增加 `stage: "ticket"`，要求提供 `ticket_id`，只校验该票 `status=="done"`，不要求 spec 或整个 effort 的票全部完成。
4. `wb_tickets_list` 读取项目活跃的 `webxui.workbench.bugfix` run，按 `(effort, ticket_id)` 给票据附加 `bugfix_active` / `bugfix_run_id`（仅投影，不写 deck）。
5. 开发页缺陷行新增“实施”操作：仅 `kind=="bug"` 且未完成时显示；有活跃缺陷实施 run 时禁用并显示“实施中”，状态徽标也临时显示“实施中”；点击调用 `wb_bugfix_start`，成功后刷新并 toast。按钮显示与启用**不读取关联需求状态**。普通实施票仍走需求级全链路 flow。
6. 更新 `skills/webxui/REFERENCE.md`、`docs/workbench-runbook.md` 和本 ADR 的验证事实。

## 取舍

- 选“单缺陷开发 + 集成”的 flow，而不是自动新建需求或再跑整条 delivery flow：复核和 G1/G2/G4 不属于用户点“实施”的语义，且会为一条缺陷重复需求级流程；构建与发布仍可由用户显式执行。
- 不检查需求完成，是本次的核心要求；但保留票据 `blocked_by` 与活跃 run 检查，避免依赖未完成或同项目共享 worktree/串行车道冲突。这不等于绕过所有前置条件。
- 一条缺陷实施只做一段 managed_turn，不做需求级多票分段；复用 ADR-0201 的 segments 机制，避免新增 Agent 协议。
- 项目级串行（同一时间一条 delivery/bugfix flow）是最小安全策略；如果未来需要并行缺陷，需先明确独立 worktree 与冲突规则，不在本票扩大范围。
- 不回填旧 triage 标签；`needs-triage` 只是历史标签，当前流程不依赖它。缺陷的最终关闭仍由 Agent 在 worktree 内通过 `deck_issue_patch` 写证据。

## 验证方式

- Rust：`wb_bugfix_start` 在关联需求已完成时仍能启动；拒绝非 bug、已完成缺陷、未完成 blocked_by；同票活跃 run 幂等返回；活跃 delivery/其他缺陷 run 返回 busy；flow 文件可注册并通过节点/边/绑定校验。
- Rust：`wb_flow_dev_segments` 带 `ticket_id` 只返回该票，缺省保持现有多票拓扑；`wb_flow_delivery_check stage=ticket` 只校验指定票；`wb_tickets_list` 正确投影活跃实施 run。
- UI：`workbench-ui-test.mjs` 检查缺陷行“实施”按钮、活跃态“实施中”、点击调用 `wb_bugfix_start`；`node --check`、manifest JSON 解析通过。
- 部署 WebXUI 0.3.212 后，在真实宿主打开 DeckCraft 开发页确认 #9 行有“实施”按钮；用临时项目/缺陷验证点击启动 flow、`bugfix_active` 投影与取消/清理。真实 #9 是否立即实施由用户点击决定；若本轮用真实 #9 验证，只验证启动/取消并清理，不替代用户决定。
- `flow.exe validate plugins/webxui/package/workbench-flows/workbench.bugfix.json` 通过。

## 实现事实

- 新 flow：`plugins/webxui/package/workbench-flows/workbench.bugfix.json`（`webxui.workbench.bugfix`，flow/2.0）。`flow.exe validate` 通过；节点/边/绑定由 Rust 测试检查无环、无 gate、线性路径。
- 新入口：`plugins/webxui/src/workbench/bugfix.rs` 的 `start` 与 `wb_bugfix_start`；已接入 `workbench::call`、`workbench::CAPABILITIES`、`main.rs CAPABILITIES`、manifest。`flows::active_runs_for_project` 被 bugfix start 与 `wb_tickets_list` 共用；`wb_tickets_list` 现在接收 FlowHost 并投影 `bugfix_active` / `bugfix_run_id`。
- 兼容扩展：`delivery::dev_segments` 支持可选 `ticket_id` 并拒绝已关闭票；`delivery::check` 新增 `stage=ticket`；未关联需求时提示词显示 `(未关联需求)`。
- UI：`workbench-workitems.mjs` 在未完成 bug 行渲染“实施”按钮；`workbench.js` 的 `onImplementBug` 调用 `wb_bugfix_start`、刷新并 toast；`workbench-ui-test.mjs` 增加源码断言。
- 版本：`plugins/webxui/Cargo.toml`、`Cargo.lock`、`package/manifest.json` 升到 **0.3.212**；`changelog.json` 记录 0.3.212。
- 验证（分支 `feat/301`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **213 passed / 0 failed**（新增 10 项）；`node scripts/workbench-ui-test.mjs` **52 passed**；`node --check workbench.js`、`node --check workbench-workitems.mjs`、manifest JSON、`flow.exe validate`、`git diff --check` 通过。
- 部署（2027-01-02）：构建 WebXUI 0.3.212 SPK（11,608,064 B），安装并启动成功；`plugin list` 显示 webxui 0.3.212 running。安装后的 `payload/bin/webxui.exe`、`payload/web/workbench.js`、`payload/web/workbench-workitems.mjs` 与 `workbench-flows/workbench.bugfix.json` 的 SHA-256 与分支构建/源码一致；安装 manifest 为 0.3.212 且包含 `wb_bugfix_start`；`flow.exe show webxui.workbench.bugfix` 已能看到已注册 flow。
- 真实页面（headless Edge + 真实 webxui ui-token，`workbench.html?embed=1&project=proj-c3013f809f1d&tab=development`）：页面的 DeckCraft 开发列表显示 #9 `deckcraft安装后启动失败`，类型“缺陷”，状态 **实施中**，操作列是禁用的“实施中”按钮；无控制台异常。截图：`target/verify-301/deckcraft-bug-row.png`。
- 真实宿主当前有一条活跃 run：`run-1798891945713-4`，flow `webxui.workbench.bugfix`，2027-01-02T12:12:25.717Z 创建，status=`parked`、parked_node=`dev`、`dev` 节点 state=`started`、`parked_work_unit_id=wu-run-1798891945713-4:dev:1`，无 pending flow request。该 run 在本次页面验证加载前已存在；验证脚本只读（未点击、未取消）。这说明缺陷实施入口已在真实宿主成功启动并投影为“实施中”；本票不代替用户取消/结束该 run，也不把 #9 的修复完成作为本功能票的验收。
- 进一步只读查询 `agent.managed_status`：`wu-run-1798891945713-4:dev:1` 对应的受管会话 `session-1798891947967130001` status=`active`。这确认 Agent 正在实际执行 #9 的 managed turn，而不是只创建了空 run；本票结束时该 run 仍由用户继续观察。
- 由于真实 #9 run 已处于活跃态，本次没有再创建临时项目或启动第二条 run，避免与用户流程争用模型/项目资源；初始“实施”按钮的显示与点击处理由后端 10 项测试、UI 源码断言和真实活跃 run 共同覆盖。未验证的剩余项是该 run 的完整修复与集成结果（由用户继续观察/处理）。
- 后续修订（#303/ADR-0207）：bugfix flow 在 worktree/dev 前增加轻量只读 triage；仍不检查关联需求完成，但 `needs-triage` 未清除或缺少 `ready-for-agent` 时不会进入开发。`wb_tickets_list` 增加 `bugfix_stage`，活跃 triage 显示“分诊中”。#9 已在本次直接 run 中完成，不回溯分诊。
