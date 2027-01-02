# 0209 删除 WebXUI 项目时移除 Agent 中对应的项目登记

- 日期：2027-01-02
- 状态：Accepted
- 关联代码：`plugins/webxui/src/workbench/{mod.rs,agent_cleanup.rs,tests.rs}`、`plugins/webxui/package/payload/web/projects/app.js`

## 背景

用户要求：WebXUI 中删除项目时，自动把相关 Agent 中对应的项目也删掉。

当前事实：

- `wb_project_delete` 现在只调用 `store::delete_project` 移除 WebXUI 项目登记，返回 `workspace_kept: true`；ADR-0190 的 activity 化刻意改为“不联动清理 Agent 会话、Agent 项目登记或旧 execution 记录”。
- Agent 侧项目由 `agent.project_open {path}` 登记（`plugins/agent/src/plugin/projects.rs`），WebXUI 的 delivery/bugfix 启动前通过 `ensure_agent_project_for` 幂等调用；Agent 注册表以 `name` 唯一、`path` 指向项目根目录，`.scratch` 是项目标记。Agent 的 `project_delete {name, delete_scratch:false}` 只移除注册项，保留项目目录、`.scratch`、会话与其它数据；`delete_scratch:true` 才会删除 `.scratch` 与项目内会话（目录无其它文件时删除整个目录）。
- #283 之前的旧实现（`36f510f^` 的 `workbench/agent.rs::cleanup_project`）在删除复杂项目时调用 `project_open` 获取 Agent 项目名、匹配同工作区会话、删除会话并调用 `project_delete(delete_scratch:false)`。activity 化后旧 execution/会话编排已删除，不再存在 execution record 需要清理；Agent 项目登记仍会残留。
- 复杂项目（delivery/bugfix flow）才会由 WebXUI 自动触发 `agent.project_open`；简单项目不启动 flow，不自动登记 Agent 项目。工作台删除复杂项目的确认文案目前写着“Agent 会话与 flow run 都会保留，不会级联删除”。

## 决策

1. `wb_project_delete` 在删除复杂项目登记后，调用新模块 `workbench/agent_cleanup.rs`：通过 `agent.projects_list` 按项目 `path` 精确匹配工作区（规范化路径：绝对路径、canonicalize、去掉 Windows `\\?\` 前缀；Windows 下大小写不敏感），对每个匹配项调用 `agent.project_delete {name, delete_scratch:false}`。不按项目名匹配，避免同名不同路径误删；不使用 `delete_scratch:true`，保留 `.scratch`、项目目录、会话与其它数据。
2. 只对 `complex` 项目执行该清理；`simple` 项目行为不变（不调用 Agent 项目清理，因为 WebXUI 从不为简单项目自动登记 Agent 项目）。
3. 清理失败不阻塞 WebXUI 项目登记删除：`wb_project_delete` 响应增加 `agent_cleanup = {matched, removed, errors, sessions_kept:true}`；Agent 不可用、列表读取失败或单个 `project_delete` 失败都写入 `errors`，`note` 标明是否清理未完全成功；不伪造成功。
4. 不删除 Agent 会话、不删除 `.scratch`、不删除工作区文件、不取消 flow run；这些仍按既有语义由用户或操作员分别处理。Agent 项目登记移除后，工作区重新启动 flow 时 `agent.project_open` 会幂等重建登记。
5. 工作台复杂项目删除确认与成功提示同步：说明工作区文件、Agent 会话、deck 历史与 flow run 保留，Agent 中对应的项目登记会一并移除；若 `agent_cleanup.errors` 非空则用错误 toast 明示失败原因。简单项目删除文案保持“不会级联删除”。

## 取舍

- 选择“只移除 Agent 项目登记、保留会话与 `.scratch`”，避免项目删除变成破坏性操作；代价是 Agent 会话数据仍在，不会随项目登记一起消失。若以后需要彻底删除会话，应另设显式选项并先处理运行中的 flow/session。
- 按工作区路径匹配 Agent 项目意味着：即使用户在 Agent 中手工登记过同一工作区，删除 WebXUI 项目时也会移除该 Agent 登记（与旧行为一致）；会话数据仍保留并可重新登记。
- 清理是 best-effort：Agent 暂时不可用时不会阻塞 WebXUI 删除，但会留下 Agent 项目登记，响应和 UI 会提示错误。
- 不恢复旧实现中对 Agent 会话与 execution record 的级联删除；当前 activity 化体系没有旧 execution 记录，删除会话会影响 flow 与用户数据。

## 验证方式

- WebXUI 单测：复杂项目删除按路径匹配并调用 `project_delete(delete_scratch:false)`；不同路径不匹配；`project_delete` 失败不阻塞删除并写入 `agent_cleanup.errors`；Agent 不可用（NoopAgentHost）时删除仍成功并给出 warning；简单项目不触发 Agent 清理。
- `node scripts/workbench-ui-test.mjs`、`node --check`、`git diff --check`；WebXUI Rust 全量。
- 构建安装后真实宿主：临时 complex 项目在主工作区调用 `agent.project_open` 登记 Agent 项目（模拟 delivery 启动前登记），调用 `wb_project_delete` 后核对 WebXUI 项目列表已无该项目、Agent `projects_list` 已无该工作区登记、工作区文件与 `.scratch` 仍在；清理临时工作区，恢复现场。

## 实现事实（#305）

- 新增 `plugins/webxui/src/workbench/agent_cleanup.rs`：`cleanup_agent_project(workbench, workspace)` 调 `agent.projects_list`，按规范化路径精确匹配（Windows 大小写不敏感），对每个匹配项目调用 `agent.project_delete {name, delete_scratch:false}`，返回 `{matched, removed, errors, sessions_kept:true}`；列表读取失败或项目删除失败只进入 `errors`。
- `plugins/webxui/src/workbench/mod.rs`：`wb_project_delete` 先删除工作台登记，复杂项目再执行 `agent_cleanup` 并写入响应；`note` 区分清理完成/未完全成功；简单项目不调用 Agent 清理。
- `plugins/webxui/src/workbench/tests.rs`：`FakeAgent` 增加 `projects_list`/`project_delete` 替身与错误注入；新增 4 项测试覆盖按路径匹配删除、显式不同路径不删、`project_delete` 失败不阻塞、Agent 不可用不阻塞、简单项目不触发清理。
- UI：`package/payload/web/projects/app.js` 的 `deleteComplexProject` 更新确认文案与结果提示，`agent_cleanup.errors` 非空时用错误 toast；README、`skills/webxui/REFERENCE.md`、ADR-0190 后续修订同步。
- 版本：WebXUI 0.3.215（Cargo.toml/Cargo.lock/manifest/changelog）。
- 验证（分支 `feat/305`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **225 passed / 0 failed**；`node scripts/workbench-ui-test.mjs` **52 passed**；`node --check app.js`、`node --check workbench.js`、manifest/changelog/flow JSON、`flow.exe validate workbench.delivery.json`、`git diff --check` 通过。
- 部署与真实宿主（2027-01-02）：构建安装 WebXUI 0.3.215（`plugin list` running，PID 20076）；安装后的 `webxui.exe`、`projects/app.js` 与分支源码/构建 SHA-256 一致；安装 manifest 版本 0.3.215。用临时复杂项目 `verify305proj`（workspace `target/verify-305/workspace`）调用 `agent.project_open` 登记 Agent 项目（name=`workspace`，existing=false），确认 Agent `projects_list` 包含该工作区；调用 `wb_project_delete` 返回 `deleted=true, agent_cleanup={matched:1, removed:["workspace"], errors:[], sessions_kept:true}`；随后 WebXUI `wb_project_list` 不再包含 `verify305proj`，Agent `projects_list` 不再包含该工作区；工作区目录、`.scratch` 与 `.workbench/project.json` 仍存在。验证未创建 Agent 会话（会话保留语义来自 `delete_scratch:false` 与 Agent 既有行为/测试）；验证后临时目录与登记已清理。

## 后续修订（#308：会话不再保留）

- ADR-0212 修订上述“不删除 Agent 会话”的决策：删除复杂项目时会先预检运行中会话与活跃 delivery/bugfix flow（有则拒绝删除），再按工作区匹配删除 Agent 会话并移除项目登记；`agent_cleanup` 不再返回 `sessions_kept`，改为 `sessions_matched/sessions_deleted/sessions_failed/sessions_skipped_running`。`.scratch`、工作区文件、deck 历史与 flow run 仍保留。
