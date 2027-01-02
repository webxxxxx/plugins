# 0214 删除复杂项目时同时取消并删除关联 flow run

- 日期：2027-01-02
- 状态：Accepted
- 关联代码：`plugins/webxui/package/payload/web/projects/app.js`、`plugins/webxui/package/payload/web/workbench-run-cleanup.mjs`、`plugins/webxui/scripts/workbench-run-cleanup-test.mjs`、`plugins/webxui/src/workbench/{mod.rs,tests.rs}`、`plugins/webxui/README.md`、`skills/webxui/REFERENCE.md`

## 背景

用户要求：删除复杂项目时，flow run 也一起删除。

当前事实：

- #308 的 `wb_project_delete` 保留 flow run；存在活跃 delivery/bugfix run（queued/running/paused/parked）时用 `flows::active_runs_for_project` 拒绝删除，已结束的 run 与请求历史保留。
- 宿主 plugin-manager 提供 `DELETE /api/v1/runs/{id}`（`flow.runs.delete`）：只删除已结束 run 的 journal/快照；活跃 run 返回 409/Busy，需要先 `POST /api/v1/runs/{id}/cancel` 并等待变终态。`svcd.flow_runs_clear` 是整条 flow 清空，会误删其它项目，不能用。
- 宿主 `svcd.flow_run_delete` 是 Admin tier，`plugin-manager/src/daemon/permissions.rs::allowed_for("webxui", ...)` 没有放行；WebXUI 插件后端不能通过 peer 调用。插件页的 `hostRequest` 使用 operator 会话/CSRF，可直接访问 `GET/DELETE /api/v1/runs/{id}` 与 `POST /api/v1/runs/{id}/cancel`（本机实测不存在 run 的 DELETE 返回 404 not_found，说明路由可用）。运行中的宿主 `flow.exe` 帮助也显示单条 run 操作只提供 cancel 等，批量 clear 按 flow。
- 主应用删除复杂项目的入口是 `projects/app.js::deleteComplexProject`；它已能调用 `wb_flow_request_scope` 取 `run_ids`，也能通过 `ui.hostRequest` 访问宿主 API。
- run journal 删除后，关联 flow requests 不再出现在 operator 列表（请求由 run journal 投影）；Agent 会话/项目登记清理由 #308 的 `wb_project_delete` 完成。

## 决策

1. 主应用删除复杂项目时，先按项目清理 flow run，再删除 WebXUI 项目：
   - 调用 `wb_flow_request_scope {project_id}` 取项目 delivery/bugfix 全部 run_id。
   - 新增前端模块 `workbench-run-cleanup.mjs`：对每个 run 先 `GET /api/v1/runs/{id}` 读状态；活跃状态（queued/running/paused/parked）先 `POST /api/v1/runs/{id}/cancel?reason=删除 WebXUI 项目`，轮询到终态（succeeded/failed/cancelled）或 404；随后 `DELETE /api/v1/runs/{id}`。超时（默认 30 秒）或删除失败记入 `failed`，不调用 `wb_project_delete`，向用户报错，项目保留以便重试。
   - 全部 run 删除完成后调用 `wb_project_delete`（Agent 会话/项目登记与工作区清理语义保持 #308）。
   - 若 run 刚删除、Agent 托管会话仍在停止，`wb_project_delete` 可能短暂返回“Agent 会话仍在运行”；前端最多重试 20 次、每次间隔 500ms（共约 10 秒），仍失败才报错，避免竞态误报。
   - 删除确认/成功提示改为说明会取消并删除关联 flow run、Agent 项目登记与会话，工作区文件与 `.scratch` 保留。
2. 后端 `wb_project_delete` 的删除前检查从“仅活跃 run”改为“项目仍有任一 flow run（所有状态）即拒绝”：UI 已先删除全部 run，因此正常通过；直接 API 调用若残留 run 会被明确拒绝，避免留下孤儿 run。错误信息包含 run 数与示例 run_id。
3. 简单项目不触发 flow run 清理；独立 `todo=1` 页面与 Flow 请求列表逻辑不变。
4. 不改宿主插件权限（不把 `svcd.flow_run_delete` 放给 webxui 插件），不改宿主二进制；由主应用通过已有 operator HTTP 面编排单条 run 的取消/删除。

## 取舍

- 项目删除的 run 清理由前端编排，因为宿主没有给 WebXUI 后端逐 run 删除权限；API 直接调用 `wb_project_delete` 在存在 run 时会失败，需先通过宿主 API 删除 run。UI 是当前复杂项目删除的实际入口。
- 活跃 run 会被取消后删除，不再要求操作员先手工取消；确认框会明确提示这是不可逆操作。
- 若某个 run 删除失败，项目保留且已删除的 run 不会恢复；用户可重试删除剩余 run。残留 run 若已终态也会阻止项目删除，确保“删除成功即无该项目 flow run”。
- 已存在的历史孤儿 run（项目已删除但 run 未删）不会自动清理；需要用户确认后单独处理。

## 验证方式

- `workbench-run-cleanup-test.mjs`：终态 run 直接 DELETE；parked/active run 先 cancel、轮询到终态再 DELETE；取消超时/删除失败返回 failed；404 视为已删除；空 run 列表；多 run 顺序。
- `workbench-requests-ui-test.mjs`/`flow-requests-smoke.mjs` 回归；Rust 单测更新 active/terminal run 均阻止 `wb_project_delete`，无 run 时仍可删除；全量测试。
- 构建安装后真实宿主：创建临时复杂项目并启动一个 delivery run（停在 require），通过主应用删除入口确认：run 被取消并删除、`wb_project_delete` 成功、Agent 项目登记/会话清理、工作区与 `.scratch` 保留、项目相关 flow requests 消失；不改动用户其它项目。

## 实现事实（#310）

- 前端：新增 `package/payload/web/workbench-run-cleanup.mjs`，`deleteProjectFlowRuns({runIds, hostRequest})` 先 GET run 状态，活跃 run POST `/cancel?reason=...` 并轮询至终态，再 DELETE `/api/v1/runs/{id}`；404 视为已删除，超时/删除错误进入 `failed`。`projects/app.js::deleteComplexProject` 先调用 `wb_flow_request_scope` 取 run_ids，清理 flow run 成功后经 `deleteProjectWithAgentRetry` 调用 `wb_project_delete`（对“Agent 会话仍在运行”最多重试 20 次×500ms，等托管会话停止）；任一步失败中止删除并报错。确认与成功提示更新为会取消/删除关联 flow run、Agent 登记与会话，保留工作区与 `.scratch`。
- 后端：`workbench/mod.rs` 的删除前检查改为 `ensure_no_project_runs`（`flows::all_runs_for_project`，delivery+bugfix，任何状态有 run 即拒绝，错误包含数量与示例 run_id）；Agent 会话/项目登记清理沿用 #308。未改宿主权限或宿主二进制。
- 测试：新增 `scripts/workbench-run-cleanup-test.mjs` 覆盖终态直接删、parked 取消后轮询再删、取消超时、删除失败、404、空列表与 Agent 会话停止竞态重试；`workbench/tests.rs` 的 run 阻塞用例改为活跃与已结束 run 都阻止 `wb_project_delete`。
- 版本/文档：WebXUI 0.3.221；ADR-0214、ADR-0212 后续修订、README、REFERENCE、runbook、changelog 同步。
- 验证（分支 `feat/310`，2027-01-02）：WebXUI Rust 全量 **234 passed / 0 failed**；`workbench-run-cleanup-test.mjs` **6 passed**；`workbench-requests-ui-test.mjs` **29 passed**；`workbench-ui-test.mjs` **52 passed**；`flow-requests-smoke.mjs` **46/46 passed**；`node --check`、manifest/changelog JSON、`git diff --check` 通过。
- 部署与真实宿主（2027-01-02）：构建安装 WebXUI **0.3.221**（`plugin list` running，PID 20208；0.3.220 首次验证发现 Agent 会话停止竞态，故加入重试后升版）；安装后的 `webxui.exe`、`projects/app.js`、`workbench-run-cleanup.mjs` 与分支源码/构建 SHA-256 一致，manifest 版本 0.3.221。创建临时 complex 项目 `verify310proj`（workspace `target/verify-310/verify-310-workspace`）并通过 `wb_requirements_create start_flow=true` 启动 delivery run `run-1798901797144-3`（status=parked，Agent 项目 `verify-310-workspace`）。用安装后的 `workbench-run-cleanup.mjs` 直连真实宿主 operator API：helper 返回 `deleted=["run-1798901797144-3"], cancelled=["run-1798901797144-3"], failed=[]`；随后按前端相同重试策略调用 `wb_project_delete`，前 5 次因“Agent 会话仍在运行”被拒，第 6 次成功并删除受管会话 `session-1798901797719599405`。最终该项目：run GET 404、该 run 的 flow requests 为 0、WebXUI 项目列表与 Agent 项目登记均无该项目、该 workspace 下 Agent 会话 0、工作区 `.workbench/project.json` 与 `.scratch` 保留；Agent 会话总数回到验证前的 6；临时项目、目录与运行已清理。用户 `pdfcraft-6fe534ae` 及其 run `run-1798898971209-6`（parked/require）未受影响。验证通过 helper/API 进行，app.js 的调用顺序与重试由 JS 单测覆盖，未做浏览器点击自动化。
