# 会话与项目删除清理 job 快照和子会话

- **Date:** 2026-12-29
- **Status:** accepted
- **Related:** [plugins#188](https://github.com/webxxxxx/plugins/issues/188)

## Context

`agent` 插件的数据目录 `plugins/agent` 的 `data/` 下有 `sessions/`、`attachments/`、`context/`、`session-index/`、`jobs/`、`tmp/`。删除会话/项目的现有实现事实如下：

- `session_delete`（`plugins/agent/src/plugin/session_ops.rs`）逐个清理会话日志与孤儿 blob、`turn-leases.json`、审批策略、`session-meta.json`、会话附件、`context/sessions/<id>/` 与 `session-index/<id>.json`；它没有清理 `jobs/`，也没有按会话清理其它派生数据以外的 job 快照。
- `project_delete`（`plugins/agent/src/plugin/projects.rs`）默认 `delete_scratch=false` 只从 `projects.json` 注销项目，明确保留会话、附件、上下文、索引和 job；`delete_scratch=true` 会遍历 `catalog.sessions_in_project()`，删除各会话的日志、附件、上下文和索引，但没有清理 `jobs/`。
- `JobManager::with_persistence(data_dir.join("jobs"))` 在启动时加载 `jobs/*.json`；现有删除入口只有按 job id 的 `remove_for`、UI 的 `background_tasks_clear`（仅当前会话的已结束任务）和容量淘汰。没有按 session 清空 job 的方法；`session_delete` 也不检查该会话是否还有 running/stopping 的后台 job。
- `jobs/*.json` 一旦留下会成为孤儿：会话目录已不存在，`jobs_list` 仍按会话过滤，无法从已删除会话里访问；重启时 JobManager 仍会加载它。
- `webxui` 的 `wb_project_delete` 通过 `workbench::agent::cleanup_project` 按执行记录里的 session 和 agent `sessions_list` 匹配根会话，再逐个调用 agent `session_delete`；`sessions_list` 会过滤掉子会话（`root_session_id` 非空或索引里的 child_ids），而 agent `session_delete` 只删除传入的单一 id。之后 webxui 调 `project_delete { delete_scratch: false }` 只注销项目登记。因此有子会话的 webxui 项目删除后，子会话的 `sessions/`、`attachments/`、`context/`、`session-index/` 和 job 都会残留。
- `webxui` 的需求删除（`cleanup_requirement_sessions`）只删空会话、归档非空会话，同样依赖 agent `session_delete`，无法清掉空会话的 job 或子会话。
- 本机 `D:\svcd\data\plugins\agent\data\jobs` 实际有 9 个 job JSON，属于 5 个已不存在的 session；`sessions/`、`session-catalog.json`、`session-meta.json`、`turn-leases.json` 均无这些 session。其余目录当前没有孤儿目录。

## Decision

1. **JobManager 增加按会话清理。**
   - 新增 `remove_for_sessions(&[SessionId]) -> Result<usize, String>`（以及单会话便捷方法 `remove_for_session`）：在任务表锁内先检查这些会话是否有 `running`/`stopping` 的任务；有则整个操作失败并返回包含仍在运行 job id 的明确错误，不删除任何任务/文件；全部已终止时从内存移除匹配 entry、删除对应 `jobs/<id>.json`，按受影响会话发出 `changed` 通知并返回删除数量。
   - 保持现有 `remove_for`、`background_tasks_clear`、容量淘汰的行为和 API 不变。
2. **`session_delete` 按根会话级联子会话，并清理 job。**
   - 读取目标会话元数据；只有目标会话是根会话（`root_session_id.is_none()`）时，合并 `catalog.children_of_root(id)`（覆盖全部 `root_session_id` 指向该根的子会话，不受展示去重影响）与已有 `collect_subagent_children`（补嵌套子会话及旧数据中仅能按首条 prompt 关联的孤儿子会话），把根会话与全部子会话作为本次删除目标。
   - 直接删除一个子会话时仍只删除该 id：子会话弹窗的前端已经逐个删除子树 id，避免改变现有 API 语义和二次调用。
   - 删除前统一检查所有目标的回合是否运行（`session_running`）以及 `state.core.open_subagent_ids()` 中是否仍有运行中的子代理；任一运行则拒绝并保持所有会话数据不变。
   - 删除任何 store 目录前调用 `jobs.remove_for_sessions(&targets)`；有运行中的后台 job 时拒绝删除，不留下“会话已删但后台任务还在跑”的状态。
   - 随后对每个目标执行原有的日志/孤儿 blob、turn lease、审批策略、`session-meta`、附件、`context/sessions/<id>/`、`session-index/<id>.json` 清理；活动会话切换逻辑只针对原来的根目标。
3. **`project_delete delete_scratch=true` 清理项目会话及子会话的 job。**
   - 先取 `catalog.sessions_in_project()`，再对其中每个根会话复用同一删除目标集合补全其子会话（包括使用独立 workspace/worktree 的写子代理）；在删除任何会话目录前对合并后的全部 id 调用 `jobs.remove_for_sessions(&targets)`；有运行中的 job 时拒绝删除且不删除任何会话。随后删除 targets 中全部会话及其派生数据。
   - `delete_scratch=false` 继续只注销项目登记，完整保留所有会话数据，包括 job。
4. **拆分删除能力模块。**
   - 把 `session_delete` 从 `src/plugin/session_ops.rs` 拆到 `src/plugin/session_delete.rs`，把 `project_delete` 从 `src/plugin/projects.rs` 拆到 `src/plugin/project_delete.rs`；先做纯移动、保持行为不变，再在同一分支上提交上述行为变化。新模块保持现有能力分发入口不变，不新增/修改 manifest 能力名。
5. **webxui 不新增清理协议。**
   - webxui 的 `wb_project_delete` 继续按现有方式对根会话调用 agent `session_delete`；根会话级联后，子会话及其附件、上下文、索引、job 会随根会话删除。`project_delete(delete_scratch:false)` 仍只注销 agent 项目登记，工作区文件继续保留。
6. **验证。**
   - `core/src/jobs/mod.rs` 单测覆盖按会话移除已结束 job 及文件、保留其他会话、拒绝 running job 且不删除文件。
   - agent 插件测试覆盖：`session_delete` 清掉该会话 job 文件；删除根会话同时删除子会话的 session/context/index/job；有 running 后台 job 时拒绝删除；`project_delete(delete_scratch:true)` 删除项目内会话及跨 workspace 子会话的 job，`delete_scratch:false` 保留 job。
   - 运行现有 agent 单测与 webxui workbench 删除相关测试，确认既有删除语义不回退。

## Consequences

- 正常删除会话或项目后，`jobs/` 不再留下无法访问的孤儿快照；根会话删除后其子会话日志与派生数据也不会残留。
- 有 running/stopping 后台任务的会话不能直接删除，用户需先停止或等待完成；这取代了此前“会话删掉、后台任务继续写”的隐式行为。远程调用 job 处于 running 时同样拒绝。
- 本改动不追溯清理历史上已经失去会话的 job 文件；这类旧残留仍需一次性手工清理（或后续单独做启动孤儿清理）。
- 删除根会话时需要先收集子会话树，删除操作会多一次会话读取/索引计算；直接删除子会话时语义不变。
- 现有 `session_delete` API 名称和参数保持不变；agent 的 manifest 能力清单不需要变更。`project_delete(delete_scratch:true)` 也会删除项目根会话名下的跨 workspace 子会话，避免写子代理 worktree 会话残留。`project_delete` 拆分后 `projects.rs` 行数下降。

## Verification

- agent 插件：`cargo test --offline --bin agent`（`plugins/agent`）— 197 passed，0 failed（含新增 `session_delete_tests` 6 个用例）。
- agent core：`cargo test --offline --manifest-path core/Cargo.toml`（`plugins/agent`）— 全部测试二进制通过（本地汇总 377 passed、1 ignored，忽略项为需要显式配置 provider 的 live context eval）；新增 `jobs::tests` 2 个用例通过。
- webxui：`cargo test --offline --manifest-path plugins/webxui/Cargo.toml project_delete` — `workbench::tests::project_delete_cleans_agent_execution_records_and_sessions` 通过；webxui 本身无需改动，删除仍走 agent `session_delete` / `project_delete`。
- `node tools/size-lint.mjs`：`projects.rs` 原有的 714 行超预算违规已通过拆分消除；本次新增/拆分文件均未超预算。其余 7 个既有违规（`core/src/store.rs`、`core/src/tools/mcp_provider.rs`、`agent-panel-host.js`、`agent.js`、`files.rs`、stale whitelist）在本分支保持与基线一致，没有扩大。
- 限制：未在本机正在运行的 svcd 上安装/重启验证（会替换正在运行的 agent 实例）；历史已经失去会话的 9 个 job JSON 不会被本次代码自动清理。
