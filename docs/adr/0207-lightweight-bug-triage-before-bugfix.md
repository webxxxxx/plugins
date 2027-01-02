# ADR-0207：缺陷实施前的轻型 triage

- 状态：Accepted（2027-01-02）。票 #303。相关：ADR-0206（缺陷列表直接实施）、ADR-0190（需求级全链路 flow）、ADR-0184（已删除的旧缺陷分诊）。

## 背景与事实

- #301/ADR-0206 新增的 `webxui.workbench.bugfix` 当前从 `worktree` 直接进入 `dev`，没有分诊前置。用户指出 bugfix 需要先 triage，且要是“轻型”的。
- 真实 #9（`deckcraft安装后启动失败`）带 `needs-triage`、`bug` 标签；它由 #301 直接实施，run `run-1798891945713-4` 已 succeeded 并关闭 #9。该 run 没有 triage；本轮新增的 triage 不会追溯修改它。
- 旧 `wb_work_item_triage`/重型分诊会话、`triage-followup`、旧 execution/Decision/watch 已在 #283 删除，不应恢复。现有 `managed_turn` 已能承载单回合、question、segments 和标签写回。
- 现有 bugfix flow 节点：`start → agent_prompt → policy → worktree → segments → dev → dev_commit → integrate → check → done`；`managed_turn` 的 `stage` 原为 `development`。Agent 的 `question` 自动回答只对项目 `questions.stages` 中列出的阶段生效，`stage="triage"` 不在默认五个阶段中，因此 triage 问题应保持人工回答。
- 现有 `wb_flow_main_commit` 可提交主工作区的票据标签/评论；`deck_issue_patch` 支持 `addLabels`/`removeLabels`。旧分诊约定 ready 的标签是移除 `needs-triage`、添加 `ready-for-agent`。
- 模板由 `tools/cli/build.rs` 自动收集并在编译期嵌入，但必需列表和 `webxui_template.rs` 的校验/测试仍显式列出 common prompts；新增 `delivery-triage` 时必须同步这些列表。

## 决策

1. 在 `webxui.workbench.bugfix` 的 `worktree` 之前新增一个**轻量 triage**阶段：
   - `triage_prompt` 用现有 `wb_prompt_render` 渲染新公共提示词 `delivery-triage`；
   - `triage` 是一个 `managed_turn`：在项目主工作区运行、`stage: "triage"`、`preset: "webxui"`、`max_model_steps: 32`、无 gate；单回合只读分析，不做完整修复；
   - `triage_commit` 在集成前用 `wb_flow_main_commit` 提交主工作区的分诊标签/评论；
   - `triage_check` 用 `wb_flow_delivery_check stage=triage` 校验：指定 bug 仍存在、未 done、已移除 `needs-triage` 且已添加 `ready-for-agent`。不通过则不进入 `worktree`/`dev`。
2. `delivery-triage` 提示词要求：读取票据与必要上下文；只读检查代码/日志/测试；信息足够时调用 `deck_issue_patch` 移除 `needs-triage`、添加 `ready-for-agent`、写分诊结论/复现与验收要点/风险，但不关闭票据、不改代码；信息不足时保留 `needs-triage`，用 question 向操作员提出少量具体问题，回答后继续本阶段；禁止启动/取消 flow。提示词不要求完整实现，不展开需求级 G1/G2/G4。
3. `wb_bugfix_start` 的“不看关联需求是否完成”保持不变；仍然只接受未完成 bug，保留票据 `blocked_by` 与活跃 delivery/bugfix run 的并发保护。入口按钮仍叫“实施”，但启动后先进入轻量 triage；如果 triage 通过，flow 自动继续开发，不需要操作员再点一次；如果 triage 信息不足，流程停在分诊问题，不进入 dev。
4. `wb_tickets_list` 的活跃缺陷 run 投影增加 `bugfix_stage`（来自 run 的 `parked_node`）；UI 在 `bugfix_stage="triage"` 时显示“分诊中”，其余活跃态显示“实施中”，按钮在两种活跃态都禁用。`wb_bugfix_start` 的成功 toast 改为“已启动缺陷分诊，通过后自动实施”。
5. 新增公共提示词 `delivery-triage` 并同步 `tools/cli/build.rs`、`tools/cli/src/webxui_template.rs` 的必需/计数/渲染测试；manifest 增加 `stage=triage` 与 `bugfix_stage` 说明；版本升到 0.3.213。

## 取舍

- 每次缺陷实施都先做一次轻量 triage，比直接实施多一个受限模型回合，换来在进入 worktree/改代码前确认缺陷信息是否足够；不恢复旧的重型独立分诊会话、不要求单独按钮、不增加 G 系列人工门。
- 用 `needs-triage`/`ready-for-agent` 作为 flow 的硬门禁，tag 是外部可见的审计信号；如果 Agent 未正确改标签，flow 停在 triage_check，而不是偷偷进入开发。
- `stage="triage"` 不在 question 自动回答列表里，信息不足时必须由人回答；这保留“人在信息缺口上作决定”的边界。工具自动审批策略仍按项目现有设置生效。
- `triage_commit` 会提交主工作区分诊元数据；与全链路 flow 一样信任阶段 Agent 不改无关代码。若主工作区已有无关未提交改动，该 commit 可能一并提交；这是现有 `wb_flow_main_commit` 的既有语义，不在本票扩大。
- 已 `ready-for-agent` 的 bug 仍会经过一次很轻的 triage 确认（不跳过），避免把过期/不再真实的 ready 标签当作真实可开发；后续如需 skip 可用标签路由另立 ADR。
- #9 已由 #301 直接 run 完成，不回溯分诊；新行为适用于此后启动的 bugfix。

## 验证方式

- Rust：flow 结构包含 `triage_prompt → triage → triage_commit → triage_check → worktree`，无 gate、线性、绑定覆盖；`wb_flow_delivery_check stage=triage` 拒绝仍带 `needs-triage` 或缺少 `ready-for-agent` 的票，ready 后通过，done 拒绝；`wb_tickets_list` 投影 `bugfix_stage`；`wb_bugfix_start` 的既有完成需求/并发/blocked_by 测试不回退。
- 模板：`tools/cli` common prompt 必需列表/计数/渲染测试更新，`webxui_compose_prompt("delivery-triage", ...)` 无残留变量；WebXUI `wb_prompt_render delivery-triage` 可渲染。
- UI：`workbench-ui-test.mjs` 覆盖缺陷行“实施/分诊中/实施中”按钮与状态投影；`node --check`。
- 真实宿主：安装 0.3.213 后打开一个带不充分信息的临时 bug，点击“实施”，验证列表显示“分诊中”、flow 在 `triage` 节点等待 question（或 triage_check 失败）且没有进入 `dev`；取消并清理临时项目。另核对页面对已 ready 的 bug 仍先显示分诊再自动继续（如时间允许）。不改动用户已完成的 #9。
- `flow.exe validate`、manifest/changelog JSON、`git diff --check`。

## 实现事实

- 模板：新增 `templates/webxui/common/prompts/delivery-triage.md`；`tools/cli/build.rs` 的 common prompt 必需列表、`tools/cli/src/webxui_template.rs` 的必需校验和计数/渲染测试同步为 6 个公共提示词。
- Flow：`plugins/webxui/package/workbench-flows/workbench.bugfix.json` 现为 `start → agent_prompt → policy → triage_prompt → triage → triage_commit → triage_check → worktree → segments → dev → dev_commit → integrate → check → done`；新增 `webxui.wb_prompt_render@0` 绑定。`triage` 在主工作区、`stage=triage`、`preset=webxui`、`max_model_steps=32`、无 gate；`triage_commit` 用 `wb_flow_main_commit`；`triage_check` 用 `wb_flow_delivery_check stage=triage`。
- 后端：`delivery::check` 新增 `triage` 分支，要求指定 bug 未 done、已移除 `needs-triage`、已添加 `ready-for-agent`；`wb_tickets_list` 活跃 bugfix 投影增加 `bugfix_stage`（来自 run 的 `parked_node`）。`wb_bugfix_start` 不检查关联需求完成，仍保留 blocked_by、活跃 delivery/bugfix run 并发保护。
- UI：缺陷行未完成 bug 初始显示“实施”；活跃 triage 显示“分诊中”（按钮禁用、状态徽标分诊中），之后活跃开发显示“实施中”；点击启动 toast 为“已启动缺陷分诊，通过后自动实施”。`workbench-workitems.mjs` 增加 `triage` 状态标签与 `bugfix_stage` 判定。
- 版本与文档：WebXUI 0.3.213（Cargo.toml/Cargo.lock/manifest/changelog）；README、`skills/webxui/REFERENCE.md`、ADR-0206 后续修订和 runbook 已同步。
- 验证（分支 `feat/303`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **216 passed / 0 failed**（新增/扩展：triage stage 活跃投影、triage 标签门禁、delivery-triage 渲染、flow 结构含 triage；既有 #301 测试不回退）；plugin-tools lib **48 passed**、工作台 UI **52 passed**；`node --check`、manifest/changelog/flow JSON、`flow.exe validate`、`git diff --check` 通过。plugin-tools 的两个嵌套 worktree Cargo 集成用例（`quickjs_frontend_builds_a_standard_project_into_the_spk_stage`、`quickjs_headless_standard_project_builds_without_frontend_or_pnpm`）仍按 ADR-0190/#283 记录的既有环境限制失败，不是本票引入。
- 部署（2027-01-02）：构建并安装 WebXUI 0.3.213，`plugin list` running；安装后的 `webxui.exe`、`workbench.js`、`workbench-workitems.mjs`、`workbench.bugfix.json` 与分支构建/源码 SHA-256 一致；安装 manifest 版本 0.3.213；`flow.exe show webxui.workbench.bugfix` 含 triage 节点；真实宿主调用 `webxui.wb_prompt_render name=delivery-triage` 渲染成功，含“轻量 triage”和 `ready-for-agent`，无 `{{` 残留。
- 真实宿主（临时项目 `verify303proj` / `Verify 303`）：在开发页创建信息明显不足的临时缺陷 #1（“verify303 软件打开后不能用”，正文只有“软件打开后不能用，修一下。”），点击“实施”后页面在 before/after 截图中从“实施”变为“分诊中”（按钮禁用），无控制台异常。对应 run `run-1798892992183-5` 停在 `parked_node=triage`：`start`/`agent_prompt`/`policy`/`triage_prompt` succeeded、`triage` state=started，`worktree` 与 `dev` 未创建；当时 pending 的是 triage 的工具审批（不是问题）。因此真实宿主确认“先分诊、未进入开发”；Agent 在该临时 run 上尚未走到“问题/ready 标签”结论，标签门和自动继续由 Rust 测试覆盖。
- 该临时 run 已取消（status=cancelled），临时项目已从 WebXUI 与 Agent 注册表删除、workspace 已移走、无 pending flow request；截图保留在 `target/verify-303/before.png` 与 `after.png` 作为验证证据。真实 #9 的 run `run-1798891945713-4` 已于此前 succeeded，本票未修改它。
