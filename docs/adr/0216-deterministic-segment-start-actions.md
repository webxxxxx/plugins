# 0216 分段开工动作由 Agent 确定性执行

- 日期：2027-01-03
- 状态：Accepted（取代 ADR-0215 中“由模型调用工具置 doing”的触发方式）
- 关联代码：`plugins/webxui/src/workbench/delivery.rs`、`plugins/webxui/package/workbench-flows/workbench.delivery.json`、`workbench.bugfix.json`、`templates/webxui/common/prompts/delivery-development.md`、`plugins/agent/src/plugin/managed/{attempt.rs,runner.rs,state.rs,worker.rs}`、`plugins/webxui/src/workbench/flow_actions.rs`

## 背景

用户现场观察到“Agent 已在开发，票据仍显示待实施”。ADR-0215 的权宜方案是在 `delivery-development` 提示词里要求模型调用 `wb_flow_ticket_project(status=doing)`；但开工置 doing 是确定性状态迁移，不应依赖模型是否遵守提示词。用户进一步要求盘点所有依赖模型调用的状态变更，并明确确定性迁移应由系统直接执行。

当前事实：

- 工作台有 `workbench.delivery`（5 个 `managed_turn` 节点）与 `workbench.bugfix`（2 个），共用 6 份公共提示词；严格意义上的模型写状态迁移共有 3 处：开发票开工 `doing`、开发票完成 `closed`、缺陷分诊就绪标签（`needs-triage` → `ready-for-agent`）。后两者包含模型的判断与验证证据，保留模型发起。
- WebXUI `wb_flow_dev_segments` 按拓扑顺序返回 `segments: [{ticket_id, ticket_title, task}]`，Agent `managed_turn` 用同一 prompt 模板逐段渲染，在同一 session/worktree 内为每张票启动独立模型回合；`segment_index` 与 `segment_prompts` 持久化在 Agent 的 `ManagedWorkUnit`（`managed-worker.json`），跨 Attempt/回答保留。
- Agent 已有 `host_client.call("<plugin>.<capability>", arguments)` 的宿主能力调用通道（`SvcdPluginClient`），可在模型回合之外直接调用插件能力。
- WebXUI 已有 `wb_flow_ticket_project`：支持 `status: todo/doing/blocked/done`，`doing` 映射为 deck 的 `claimed`；状态无变化时跳过，变化才提交主工作区 revision；当前没有“已关闭票不得被非 done 状态重新打开”的守卫。
- 当前运行 `run-1798903374007-0` 的 segments 已在 15:29 生成并持久化；本改动只对更新后新生成 segments 的 run 生效。

## 决策

1. **segment 显式声明开工动作**：`wb_flow_dev_segments` 给每个 segment 增加可选字段：

   ```json
   "on_start": {
     "tool": "webxui.wb_flow_ticket_project",
     "arguments": {"project_id": "...", "effort": "...", "ticket_id": "...", "status": "doing"}
   }
   ```

   `on_start` 是 Agent 与 WebXUI 之间的分段执行协议字段，不渲染进模型提示词。WebXUI 为当前 effort 的每张开发票生成对应动作；关闭票不生成 segment，因此不会生成 targeting 已关闭票的动作。

2. **Agent 确定性执行**：`managed_turn` 解析 `segments[].on_start`（`tool` 必须是一个 `<plugin>.<capability>`，`arguments` 默认 `{}` 且必须是对象；拒绝 `svcd` / `flow` / `agent` / `mcp` 等保留服务），将每段动作与已渲染的 `segment_prompts` 对齐持久化为 `segment_starts`。在每次 Attempt 开始、以及本 Attempt 完成当前 segment 即将启动下一个 segment 时，Agent 在启动模型回合之前通过 `host_client.call` 执行当前段的 `on_start`：
   - 动作成功后才启动模型回合；失败则本 Attempt 在该模型回合之前以 `segment_start_failed` 失败，不执行代码工作；
   - 同一 segment 的步数消耗续跑、自动回答问题、审批重放不重复执行 hook；恢复/回答/失败重试 Attempt 在开始时重新执行当前段 hook，因此 hook 必须幂等；
   - 回答 Attempt 仅带 `answers` 时，从持久化的 `segment_starts` 恢复动作；
   - 不执行 `on_start` 的单回合/旧 WorkUnit 保持原行为。

3. **关闭票不可被重新打开**：`wb_flow_ticket_project` 对当前已是 `done` 的票收到 `doing`/`todo`/`blocked` 时，不改变票状态（状态投影跳过；其余标签/评论字段按原逻辑处理并各自判重）。这保证重试已关闭票所在 segment 时，开工投影不会把它误改回实施中；`todo`/`doing`/`blocked` 只会从非 done 票迁移。

4. **提示词撤回 doing 指令**：`delivery-development` 不再要求模型调 `wb_flow_ticket_project`；改为说明“开工由系统自动投影为实施中”，完成时仍由模型通过 `deck_issue_patch(close=true, closeReason)` 关票并写验证证据。ADR-0215 的文档与测试中与 doing 触发方式有关的部分同步修订，ADR-0215 标记被本 ADR 取代。

5. **范围外**：关票和缺陷分诊 ready 标签仍由模型的判断触发，继续走 `deck_issue_patch`；是否收口为专用 `wb_flow_ticket_complete` / `wb_flow_triage_*` 接口另票处理，本 ADR 不改变它们的触发方式。map/spec/实施票的内容创建与更新继续由模型负责。

## 取舍

- 选“WebXUI 在 segments 里下发 on_start + Agent 系统执行”：确定性、不依赖模型，且保留现有“同一 session 内逐票分段”的调度与恢复语义，不需要把 flow 改成每票一个 activity。
- 不选“Agent 硬编码 WebXUI 的 wb_flow_* 调用”：避免把 Agent 与 WebXUI 的票据语义绑死；on_start 是通用分段协议，WebXUI 只负责生成领域动作。
- 不选“继续只用提示词”：模型可能漏调、调错或误 reopen，无法保证开工状态与代码工作同序。
- 失败即中止 Attempt：保证“未投影 doing 就不开始该票模型回合”的不变量；代价是 WebXUI 不可用或 hook 失败会让 dev 回合显式失败并进入 recover/重试，而不是静默继续。hook 由可信 flow 生成，宿主仍按 Agent 插件 principal 做权限校验。
- 不隐藏模型对 `wb_flow_ticket_project` 的工具发现：当前改动只撤销提示词与流程约定；Agent 若自行调用会命中同样的幂等/终态守卫，但模型不再被要求这么做。彻底从 tools_search 隐藏 flow 领域动作可作为后续收敛项。

## 验证方式

- Agent 单测：带 `on_start` 的多段 managed_turn 在每个模型回合前按序调用 hook，参数正确；hook 失败时模型请求数为 0 且 Attempt 以 `segment_start_failed` 失败；回答 Attempt 能从持久化 `segment_starts` 恢复；无 `on_start` 的旧 segments 行为不变。
- Agent 测试：非法 `on_start`（未知字段、保留服务、非对象 arguments）在预检/执行前被拒绝；现有 Agent 全量测试通过。
- WebXUI 单测：`wb_flow_dev_segments` 返回的每个 segment 含 `on_start`（tool/arguments 字段），渲染的 task 不再要求模型调用 `wb_flow_ticket_project`；`wb_flow_ticket_project` 对已 done 票的 doing 投影不改变状态且返回 changed=false；现有 WebXUI 全量测试通过。
- 版本：WebXUI 0.3.223，Agent 0.41.154；构建两个 SPK，安装后确认运行版本与渲染出的 segments 含 on_start。
- 真实链路：新 run 中每票开工时票据由 Agent 系统投影为 doing、完成后由模型关票；当前已持久化旧 segments 的 run 只保留此前手工投影与关票，不重跑真实 run 作为验收前提。

## 实现事实（#312）

- WebXUI `plugins/webxui/src/workbench/delivery.rs`：`wb_flow_dev_segments` 每段增加 `on_start {tool: "webxui.wb_flow_ticket_project", arguments: {project_id, effort, ticket_id, status: "doing"}}`；`flow_actions.rs::ticket_project` 增加 done 终态守卫，非 done 状态不改写已完成的票。`tests.rs` 覆盖每段 on_start 参数与 done 票 doing 不重开；`prompt_tests.rs` 改为断言提示词含“自动投影”、不含 `status=doing`。
- `templates/webxui/common/prompts/delivery-development.md`：撤回模型调用 `wb_flow_ticket_project` 的指令，改为开工由系统自动投影、完成仍由 `deck_issue_patch` 关票。
- Agent：新增 `plugins/agent/src/plugin/managed/segment.rs` 解析/校验 `on_start`；`state.rs` 增加 `SegmentStartAction` 与 `ManagedWorkUnit.segment_starts`；`attempt.rs` 渲染分段时保存动作（不把 on_start 注入模板变量），`runner.rs` 在 Attempt 开始及进入下一段时于模型回合前经 `host_client.call` 执行，失败返回 `segment_start_failed`；`worker.rs` 预检同样校验 `on_start`。`tests/cases.rs` 覆盖每段一次（步数续跑不重复）、回答 Attempt 重跑当前段、hook 失败不启动模型、拒绝保留服务；`tests/support.rs` 记录 host 调用参数并支持失败注入。
- 文档同步：ADR-0215 标记 Superseded；`plugins/webxui/README.md`、`docs/workbench-runbook.md`、`skills/webxui/REFERENCE.md`、`plugins/agent/README.md`；版本 bump：WebXUI 0.3.223、Agent 0.41.154（manifest/Cargo/changelog）。
- 验证（2027-01-03，分支 `fix/deterministic-segment-start`）：Agent `cargo test --offline` **259 passed / 0 failed**；WebXUI `cargo test --offline` **234 passed / 0 failed**；`git diff --check` 与 JSON 校验通过。`node tools/size-lint.mjs` 仍为基线 6 项超限（4 whitelisted；其中 `plugins/agent/src/plugin/managed/attempt.rs` production 807，基线 791；未新增违规文件）。
- 构建：`plugin-tools build --platform x86_64-pc-windows-msvc` 成功产出 `webxui-0.3.223-x86_64-pc-windows-msvc.spk`（12,008,448 B）与 `agent-0.41.154-x86_64-pc-windows-msvc.spk`（12,630,528 B，均未签名）。安装后 Agent PID 2680 / 0.41.154、WebXUI PID 6548 / 0.3.223、Deck 0.2.45 均 running。
- 部署影响：Agent 重启使当前 PdfCraft dev Attempt `att-wu-run-1798903374007-0:dev:1:2` 于 16:14:25Z 报 `lease_lost` 并打开 recovery；操作员以 retry 回答，16:22:27Z 创建并租出 `:dev:1:3`，之后无 pending request。当前 run 的 segments 在部署前已生成并持久化，旧 Attempt 的 `segment_starts` 为空，因此本 run 不执行新 hook；我已通过 `wb_flow_ticket_project` 把当前开发的 #4 补偿投影为 doing（提交 `9bb1aea`）。
- 部署后验证：安装后的 `wb_flow_dev_segments` 对 #4 返回 `on_start.tool = webxui.wb_flow_ticket_project`、arguments `status=doing`，task 不再含 `status=doing` 且含“自动投影”；`wb_tickets_list` 返回 #3 done、#4 doing、#5 todo。
- 未完成验证：新安装版本尚未在一个全新 run 上观察 Agent 自动执行 on_start 的真实链路；这一段由 Agent 单测覆盖（含失败、跨 Attempt、步数续跑不重复）与安装后 segments/提示词渲染验证覆盖，留待下一次真实 run 确认。
