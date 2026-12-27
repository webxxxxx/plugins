# ADR-0046：子会话状态以 live 打开状态为准，并补齐 running/done 图标

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/agent/core/src/registry.rs`、`plugins/agent/core/src/core.rs`、`plugins/agent/src/plugin/subagents.rs`、`plugins/agent/package/payload/web/agent.js`、`plugins/agent/package/payload/web/agent.css`、`plugins/agent/tests/ui-dom.test.mjs`

## 背景

用户反馈 subagent 状态显示一直不准确：明明运行中却显示黄色中断图标，有时还没有图标。

## 事实

- `collect_subagent_children`（agent/src/plugin/subagents.rs）对每个子会话只调用 `child_session_status(&loaded.records)`：从日志尾部推断 `done`/`failed`/`interrupted`，不看子会话是否真的仍在运行。
- 运行中的子会话末条记录通常还是工具调用/未收尾的 assistant 消息 → 被判 `interrupted`。直接子代理在父会话有 pending tool_call 时进入 `pending`（前端显示 spinner）看似正常；但 `subagent` 工具超过同步等待窗口转入后台后，父 transcript 里是 `{status:running, job_id}`（无 `session_id`），`subagent_references` 视为已解析，pending 为空，子会话由候选扫描进入 `children` → 显示黄色“已中断”；嵌套运行中的子会话同样不在 root pending 里 → 黄色。
- 前端 `childTone` 只处理 `failed`/`interrupted` 两类；`done` 返回空 class。`agent.css` 后段 `.agent-session-dot { background: transparent; }` 覆盖基础圆点，所以 `done` 子会话无图标；`running` 状态也没有对应 class/文案。
- 头部子会话按钮的 `runningSubagents` 只数 `pending.length`，不数 `children` 中 running 项。
- 子会话由 core 内部 `SessionSubagentSpawner` 打开，plugin 的 `active/background` 只跟踪顶层会话；core `CoreRegistry` 已为每个打开会话（含 `SessionKind::Subagent`）保留 registration/session_id，直到子会话关闭释放，可据此得到真实打开中的子会话 id。

## 决策

1. **核心提供打开中的子会话 id**
   - `CoreRegistry::open_subagent_ids()`：遍历 `sessions`（kind=Subagent）及 `pending` 中 kind=Subagent 的 registration，用 `session_ids` 映射返回仍打开的 `SessionId` 集合；`Core::open_subagent_ids()` 暴露给 agent 插件（返回 `HashSet<SessionId>`）。
2. **backend 优先 live 状态**
   - `collect_subagent_children` 开始时从 `state.core.open_subagent_ids()` 取运行中子会话集合；
   - 直接/嵌套/候选扫描出的每个 child：若 `running_ids.contains(child_id)` 则 `status="running"`，否则沿用 `child_session_status` 的 `done`/`failed`/`interrupted`；
   - 仍保留 direct pending 逻辑（父会话未收到 tool result 时）；后台运行子代理会以 children 中 `status=running` 出现。
3. **前端状态呈现**
   - `childTone` 映射：`failed→failed`、`interrupted→interrupted`、`running→running`、`done→done`；详情状态文本：failed 失败、interrupted 已中断、running 运行中（done 保持不额外写状态文字，避免改变既有 done 详情格式）；
   - `endedSubagentChildren` 继续只把 done/interrupted/failed 视为可删除的已结束子会话，`running` 不可删除；
   - `updateHeaderControls` 的运行中子代理计数改为 `pending.length + visibleSubagentChildren().filter(status==="running").length`，显示运行圆点；
   - done 子会话用绿色 done 圆点、running 用蓝色脉动圆点，不再出现透明无图标；CSS 基础圆点保持透明不影响带 class 的状态。
4. **测试**
   - core 测试：子代理运行期间 `open_subagent_ids()` 包含其 session_id，结束后清空；
   - 后端/UI DOM：子会话 running 显示 `.agent-session-dot.running` + “运行中”，done 显示 `.agent-session-dot.done`（同时保留既有 interrupted/failed 断言）；
   - 版本只升 agent（agent-core + agent 插件）。

## 取舍

- 用 core 打开会话注册表作为 live 真相，而不是按日志最后一条猜运行状态；后台/嵌套子代理也能正确显示 running。
- 运行中子会话在弹窗中显示为 children 行的 running 点，不再伪装成 pending spinner（直接 pending 仍保留 spinner）。
- 不改变子代理启动/取消/后台任务语义，也不改 `child_session_status` 对已结束子会话的 done/failed/interrupted 判定。

## Implementation

- 实施分支 `fix/144`（#144）；agent 0.41.145（agent-core + agent 插件）。
- core：`CoreRegistry::open_subagent_ids()` 遍历已提交/ pending 的 `SessionKind::Subagent` registration，用 `session_ids` 返回仍打开的 id 集合；`Core::open_subagent_ids()` 暴露；新增核心测试 `open_subagent_ids_tracks_running_child_and_clears_after_finish`。
- agent backend：`collect_subagent_children` 获取 live ids，新增 `status_for_child(running, records)`，直接/嵌套/候选子会话若仍打开则 `status="running"`，否则沿用 `child_session_status`；新增单测 `live_running_child_status_overrides_transcript_tail`。
- agent UI：`childTone` 支持 `running`/`done`/`failed`/`interrupted`；详情文案 running=运行中、failed=失败、interrupted=已中断（done 保持原格式）；`updateHeaderControls` 运行数 = pending + visible running children；`endedSubagentChildren` 仍排除 running（不能删除）。
- UI DOM 测试扩展 `subagent naming` 用例：新增 running 子会话断言（蓝色 running 点、运行中文本、无删除按钮）、done 子会话断言（done 绿点）、头部运行圆点；通过（后续既有 `md expected true` 预存失败与本票无关）。

## Verification

- agent 全量 `cargo test`：**186 passed**；agent-core `cargo test --test subagent`：**9 passed**（含新增 live ids 测试）；新增 helper 单测通过。
- agent UI DOM 套件：`subagent naming test passed`（含 running/done 图标、运行中文案、头部运行点新断言）；套件后续在既有 `md expected true` 失败处退出，该失败为修改前既有问题，与本票无关。
- 真实宿主（2026-12-27，agent 0.41.145）：安装目录 `payload/web/agent.js` 含 `child.status === 'running'` 分支（grep 命中 3 处，覆盖 childTone/详情文本等），version 0.41.145 运行中；真实后台/嵌套子代理状态由后续使用确认。
- 限制：done 子会话仍不额外显示“已完成”文案（保持原详情格式），但显示绿色 done 圆点；core 打开会话集合只覆盖通过 core registry 运行的子代理（生产路径）；旧孤儿子会话仍按日志末尾判断。
