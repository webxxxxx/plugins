# 0215 交付开发票在开工时投影为实施中

- 日期：2027-01-02
- 状态：Superseded by ADR-0216（doing 的触发方式改为 Agent 确定性分段 hook；其余内容保留）
- 关联代码：`templates/webxui/common/prompts/delivery-development.md`、`plugins/webxui/src/workbench/tracker.rs`、`plugins/webxui/src/workbench/flow_actions.rs`、`plugins/webxui/src/workbench/delivery.rs`、`plugins/webxui/src/workbench/tests.rs`、`plugins/webxui/src/workbench/tests/prompt_tests.rs`；issue #311

## 背景

现场 PdfCraft 交付 run `run-1798903374007-0` 的开发阶段：Agent 已在 worktree 内实现票 #2（`.gitignore`、`build.sh`、`scripts/prepare_payload.py` 与 prebuild 测试等改动），但 WebXUI 工作项仍显示“待实施”。核对事实：

- `plugins/webxui/src/workbench/tracker.rs::mapped_status` 把 deck 票据 `open` 映射为 `todo`，把 `claimed` / `doing` / `in-progress` 映射为 `doing`；前端 `plugins/webxui/package/payload/web/workbench-workitems.mjs` 把 `todo` 显示为“待实施”、`doing` 显示为“实施中”。
- 当前 `templates/webxui/common/prompts/delivery-development.md` 只在每票验证通过后要求调用 `deck_issue_patch`（`close=true`）关票，没有开工时投影 `doing` 的步骤；flow `dev` 节点只把 `segments` 交给 Agent 的 managed_turn，不会在每票开始时写票据状态。
- 因此整段开发期间票据保持 `open`（显示“待实施”），完成后直接进入 `closed`（显示“已完成”）。
- 现成能力 `wb_flow_ticket_project`（`plugins/webxui/src/workbench/flow_actions.rs`）支持 `status: todo/doing/blocked/done` 的领域投影：`doing` 写为 deck 的 `claimed`，状态无变化时跳过，发生变更才提交一次工作区 revision。Agent 可通过 `tools_search` / `tools_call` 调用插件能力。
- `deck_issue_patch` 当前没有 status 参数；本地/托管后端各自的 `issue_update` 已有状态更新路径。

## 决策

1. 在 `delivery-development` 提示词中增加开工步骤：读取票并确认未关闭后、开始实现前，通过 `tools_search` / `tools_call` 调用 `webxui.wb_flow_ticket_project`，参数为 `project_id={{project_id}}`、`effort={{effort}}`、`ticket_id={{ticket_id}}`、`status=doing`。验证通过后仍按原步骤调用 `deck_issue_patch`（`close=true`）关票，关票后 UI 显示“已完成”。
2. 提示词明确票据状态只通过 `wb_flow_ticket_project` / `deck_issue_patch` 这类工具更新，不手动改票据文件；业务文件、命令、构建、测试和提交仍在 worktree 内进行。
3. 已关闭的票按原规则直接结束本回合，不改代码、不调用状态投影。重复投影 `doing` 是幂等的。
4. 不改 flow 的 segment 协议、Agent 选票逻辑与 Deck 接口；不改当前 run 已持久化的 segments，本修复从下一次生成 segments 的 run 生效。当前正在开发的票可由 operator 调用 `wb_flow_ticket_project` 补投影。

## 取舍

- 选提示词 + 既有领域动作：一处提示词与测试修改，即可让后续每票开工自动显示“实施中”；代价是依赖 Agent 遵守提示词（与现有“完成时关票”同一约定），并会按 `wb_flow_ticket_project` 的既有语义在主工作区提交一次票据状态 revision。
- 不选给 Agent 增加 segment-start 回调：需要修改 Agent / WebXUI 的分段调度协议，影响面大，超出本次状态显示问题的最小修复。
- 不选给 `deck_issue_patch` 增加 `status`：要同时修改 Deck 的本地 Markdown 与托管 Issues 后端、工具 schema 与提示词，留待后续需要直接改 schema 时单独立项。

## 验证方式

- 提示词测试断言 `delivery-development` 与 `wb_flow_dev_segments` 渲染出的 task 包含 `wb_flow_ticket_project` 的开工 doing 指令，同时保留 `deck_issue_patch` 关票要求。
- WebXUI Rust 全量测试通过；`wb_flow_ticket_project` 现成测试继续覆盖 `status` 投影、幂等与非法状态拒绝。
- 提升 WebXUI 版本并构建安装；现场用当前开发票调用 `wb_flow_ticket_project` 确认 deck 状态写为 `claimed`、工作台票据行 `status=doing`（票据详情仍可读）。
- 后续真实 run 中观察 Agent 开工时调用状态投影，票据在完成前显示“实施中”；不要求本次旧 run 重跑。

## 实现事实（#311）

- `templates/webxui/common/prompts/delivery-development.md`：新增开工步骤，要求确认票未关闭后通过 `tools_search` / `tools_call` 调用 `webxui.wb_flow_ticket_project`（`project_id`、`effort`、`ticket_id`、`status=doing`）；保留完成时 `deck_issue_patch(close=true)`；明确票据状态只通过工具更新、已关闭票不调用、重复投影幂等，业务文件仍在 worktree 内。
- `plugins/webxui/src/workbench/tests/prompt_tests.rs`、`plugins/webxui/src/workbench/tests.rs`：断言渲染出的 `delivery-development` 与 `wb_flow_dev_segments` task 含 `wb_flow_ticket_project`、`status=doing`，仍含 `deck_issue_patch`。
- 文档同步：`plugins/webxui/README.md`、`docs/workbench-runbook.md`、`skills/webxui/REFERENCE.md`（记录交付开发阶段 Agent 调用 `wb_flow_ticket_project` 的例外）；`changelog.json` 增加 0.3.222；`package/manifest.json`、`Cargo.toml`、`Cargo.lock` 版本 0.3.222。
- 验证（分支 `fix/delivery-doing-status`，2027-01-02）：`plugins/webxui` 下 `cargo test --offline` **234 passed / 0 failed**；`plugin-tools build --platform x86_64-pc-windows-msvc` 产出 `plugins/webxui/dist/webxui-0.3.222-x86_64-pc-windows-msvc.spk`（未签名，11,999,744 字节）。
- 部署：`plugin.exe install <spk> --strategy replace` 成功；webxui running **0.3.222**（PID 9556），宿主仍为 0.2.22（features flow,gui,http）。
- 部署后验证：`wb_tickets_list` 返回 #1/#2 done、#3 doing、#4 todo；#3 票文件为 `status: claimed`，主工作区提交 `d564db1`（`chore: flow project ticket 3`，含此前 #1/#2 关闭与 #3 doing）；安装后的插件渲染 `wb_flow_dev_segments` 返回的 task 含 `wb_flow_ticket_project`、`status=doing`、`deck_issue_patch`。
- 现场限制：当前 run 的分段 prompt 在 15:29 已生成并持久化，部署后的新提示词只对下一次生成 segments 的 run 生效；当前开发票 #3 已由 operator 手动投影 doing，本 run 后续票可能仍按旧 prompt 运行而保持“待实施”直到关闭。未等待新的完整 run 观察 Agent 按新提示词自动置 doing；当前由 prompt 测试与部署后渲染验证覆盖，真实行为留待下次 run 观察。
