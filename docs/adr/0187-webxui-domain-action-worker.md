# ADR-0187：WebXUI 领域动作 worker 接入 flow.worker.*（首期）

- 状态：Accepted（2027-01-01；已实现，验证结果与未解决项见文末）
- 关联：ADR-0186 §5/§6/§8、ADR-0083（plugin-manager）、ticket #277、`plugins/webxui`、`skills/svcd-plugin/SKILL.md`
- flow 侧事实基线：plugin-manager `333e18f0`（`docs/flow-semantics.md` §4.2/§4.3/§8/§9/§10、`docs/run-contract.md` §8、`docs/adr/0083-durable-activity-and-work-ledger.md`）

## 背景与当前代码事实

- WebXUI 目前的工作台领域能力集中在 `plugins/webxui/src/workbench/`：
  - `worktree.rs`：`prepare` / `prepare_key` 创建或复用 `ticket/*` worktree；`merge_branch`、`push_main`、`cleanup_if_safe` 负责集成；进程内 `worktree::lock()` 串行 git index/merge（新路径另用可取消的 `try_lock` 等待）。
  - `dev.rs`：`wb_dev_ticket_start` 会创建 Agent execution/session、把 deck 票据改为 doing；`wb_dev_ticket_finish`/`complete` 依赖 execution 记录并可能写回执行状态；`wb_dev_ticket_fail` 会创建 `agent.failure` Decision；`wb_dev_run` 是旧后台调度器。它们仍属于未迁移旧路径。
  - `tracker.rs`：deck 是票据正文/状态/标签的权威；工作台只经 `snapshot` / `issue_get` / `issue_update` / `issue_patch` 映射与回写。
  - `tasks.rs`：`Workbench` 持有 `BackgroundRuntime`、Agent/Tracker 适配、配置路径；`spawn_task` 承载发布与后台任务。
  - `src/main.rs`：插件能力 `publish` 先返回 `accepted + task_id`，实际发布在后台任务里执行；`publish_unified`/`publish_workspace`/`publish_app` 是同步实现。
- flow 侧已经提供保留服务 `flow`（`svcd.call` 的 `service: "flow"`，不注册到服务表/管理工具/flow target）：
  - `worker.register { provider, capacity? }` → `{ session_id, capacity, lease_ms, heartbeat_ms }`；provider 必须等于插件 id；session 只在当前 daemon 启动代次内有效。
  - `worker.claim { session_id, request_id, max }` → `{ grants: [{ attempt_id, work_unit_id, lease_id, fence, lease_expires_at_ms, provider, node, uses, binding, input?, input_blob?, input_preview?, worker_context? }], retry_after_ms? }`；非阻塞；同一 `request_id` 重试返回同一有效 grant。
  - `worker.heartbeat { session_id, leases: [{ attempt_id, lease_id, fence }] }` → 每个 lease 的 `cancel_requested`；心跳只续内存租约。
  - `worker.finish { session_id, attempt_id, lease_id, fence, status, output?, error?, request_group?, worker_context? }`；`status` 为 `completed`/`needs_input`/`failed`/`cancelled`；只有匹配 session/lease/fence 才生效，同 fence/payload 幂等。
  - 非幂等/写能力在失败、租约丢失或超时后由 flow 自动生成 `recovery` RequestGroup；recovery 只能由 operator 经控制面/HTTP/CLI/MCP 裁决，Worker 插件即使能查询也不能自答 retry/mark_success。
  - Worker 槽由宿主 `flow_worker_slots = provider=capacity,...` 按 provider 限制，默认 4；`flow_max_runs` 不统计 parked，也不作为 worker 并发控制。
- 事实缺口（plugin-manager `333e18f0`）：
  1. **没有资源租约原语**：`flow-semantics.md` §10 明确“资源租约（worktree/合并/发布串行）”属于 ADR-0186 后续票；`flow.worker.*` 只有 register/claim/heartbeat/finish，没有 acquire/renew/release 命名资源或跨 run 串行队列。因此本票无法把共享资源串行建立在 flow 事实源上，只能保留/补齐 WebXUI 进程内的防互斥护栏，并明确其不跨 worker 进程、不跨宿主重启、不跨 provider。
  2. **插件能力不能声明幂等**：manifest 能力只有 `effect: read|write`，plugin loader 对插件能力投影 `idempotent: false`（`kernel/registry.rs` / `manage/ops/component.rs`）。本票新增的写动作在 flow 眼里都是非幂等写，租约丢失/失败会进入 recovery Request，而不是自动重试；这是安全但保守的行为。
  3. **WebXUI Request/恢复 UI**：属于 ticket #278，本票只保证 Worker 不越权回答 recovery；真实宿主端到端属于 #279。

## 决策

### 1. Worker 形态与注册

1. WebXUI 进程内新增一个后台任务（`flow_worker`），用 `BackgroundRuntime` 的独立运行时承载常驻循环，不占能力调用线程，也不创建 watcher/triage-followup/dev-run/独立恢复循环。启动时注册 provider `webxui`，成功后循环 `claim` → 执行 → `heartbeat`/`finish`。
2. 不使用新插件配置项。注册时不指定 capacity（传 `capacity` 时宿主会按 `flow_worker_slots` 夹取；不传则直接用宿主按 provider 配置的容量），以注册响应里的 `capacity` 决定本地并发上限；`lease_ms`/`heartbeat_ms` 也来自注册响应。`flow_max_runs` 完全不参与。缺失 `capacity` 时保守回退 4；本地并发夹在 1..=1024。
3. Worker 只处理 `uses` 归一化后（去掉 `@major` 与 `webxui.` 前缀）命中本票领域动作白名单的 Attempt；其他 `webxui.*` 能力（包括旧的 `wb_dev_run`/`wb_dev_ticket_start`/`wb_agent_execution_watch` 等）一律上报失败，不代跑旧编排。这样旧 flow/旧 task 节点与新 activity 节点不会因为同一 provider 被误执行。
4. claim 使用唯一 `request_id`；网络超时等不确定结果复用同一 `request_id` 重试，由 flow 的幂等保证不产生新 grant。本地另维护当前已持有的 `attempt_id` 集合，重复 grant 不重复执行。同一 Attempt 的 `finish` 只上报一次（相同 payload 的重试由 flow 幂等处理）。
5. 心跳线程按 `heartbeat_ms` 续租：看到 `cancel_requested` 就取消本地动作并在租约仍有效时 `finish cancelled`；心跳返回冲突/租约过期、或本地时间超过 `lease_expires_at_ms` 时视为 lease lost，停止动作且不再调用 `finish`（迟到 finish 会被 flow 拒绝，也不应再产生副作用）。插件停止时同样不 `finish`，交给 flow 的租约过期/重启恢复。
6. Worker 不调用 `flow.requests.answer`；recovery 只能由 operator 处理。Worker 支持把领域动作的 `needs_input`（携带 question/approval RequestGroup）原样上报，供后续接入使用；首期领域动作不主动创建 recovery。
7. claim 返回 `Conflict`（session 失效）时，Worker 同时取消本地全部 in-flight 动作的取消令牌并取消旧 session 心跳；同一个 Worker 循环随后重新 `worker.register` 并继续领取，不退出。心跳线程创建失败时显式上报 `heartbeat_unavailable` 失败（或按已停止/失效直接放弃 finish），不静默继续执行。
8. 当前不支持的输入/输出形态：`Grant.input_blob` 形式的 activity 输入被显式拒绝（`finish failed`，class `input_blob_unsupported`），不做静默回退；Worker 不解析 `worker_context`，也不回传 `worker_context`。这些属于首期限制，后续需要时再按 flow 契约扩展。

### 2. 领域动作白名单

首期新增 6 个 `wb_flow_*` 能力（manifest 声明 `effect: write`；它们是 flow activity 的领域动作，不驱动流程状态）：

| 能力 | 领域行为 | 不做什么 |
| --- | --- | --- |
| `wb_flow_worktree_prepare` | 只校验项目登记/项目形态与参数；按 `serial_development`/`fast_mode` 选择共享 key 或每票 key；在共享资源键与可取消 `worktree` 锁内创建或复用 worktree，返回 `worktree_key/path/branch/base_branch/serial_session` | 不读 deck 的 doing/done/顺序或票据状态做门禁；不创建 Agent execution/session，不改票据状态，不建 watcher |
| `wb_flow_ticket_project` | 把状态投影到 deck（todo→open、doing→claimed、blocked、done→close）、可选标签增删与评论；状态/标签无变化时跳过，变更后提交一次工作区 revision | 不创建 Decision、不写 execution、不处理恢复逻辑 |
| `wb_flow_verify` | 在项目主工作区或受管 worktree 内按显式 `commands` 执行验证命令；限制 cwd 在 workspace 内；捕获有界 stdout/stderr、退出码、超时/取消 | 不猜测试命令、不执行脚本外的工作流动作、不建后台任务 |
| `wb_flow_build` | 针对已登记复杂项目的 workspace 走 `standard_project::prepare_build` + `template.build`（临时 stage，`verify: true`），返回平台/前端模式/包摘要 | 不调用 store 发布、不改版本元数据 |
| `wb_flow_publish` | 同步执行现有 `publish_unified`（与旧异步发布共用 `publish_sync_with` 待发布记录维护；必要时按 `pending_id` 走 begin/finish/fail），返回发布结果 | 不创建 `workbench.publish` 后台任务、不额外建流程状态 |
| `wb_flow_worktree_integrate` | 在共享资源键与可取消 `worktree` 锁内提交 worktree 未提交改动、合并票据分支、有 remote 时 push，并按参数安全清理 worktree/分支；返回合并/推送/清理事实 | 不改票据状态、不写 execution、不创建 Decision |

这些动作保留 WebXUI 作为领域数据权威：项目、票据正文/标签、工件、发布记录、revision 都由 WebXUI/deck 保存；flow 只保存执行状态和输出引用。

### 3. 资源串行（诚实边界）

- WebXUI 进程内所有共享写动作收敛到同一把按键 `ResourceLocker`（`process_resources()`）：worktree 准备/集成、验证、构建、发布都先按“项目主工作区 + 传入 workspace”资源键串行；worktree 动作在资源键内再取 `worktree::lock`（与旧路径互斥），等待两者都可被取消。这样同一 WebXUI 进程内 merge/push 不会与 build/verify/publish 重叠（反之亦然）；不同项目/独立 worktree 的键不同，可并行。
- 旧异步发布任务 `workbench.publish` 也取同一资源键（旧路径只增加与新 flow 发布的互斥，不改变其异步/Dispatch 语义），并与 `wb_flow_publish` 共用 `publish_sync_with` 的待发布记录 begin/finish/fail 维护。
- 该锁**不是** flow 资源租约：不同插件进程、插件重启、多个宿主 worker 实例之间不能保证串行；没有 flow 侧排队/公平性/fencing。ADR-0186 §5.4 的“合并、发布、推送等共享资源用 flow 资源租约串行”在 plugin-manager 提供资源租约原语前无法完成，本票在验证结果中如实记录为未解决项，不把本地锁冒充 flow lease。
- 同一项目串行开发车道由领域配置 `workbench.serial_development`/`fast_mode` 决定：串行模式复用 `serial-session` worktree，非串行模式按票据独立 worktree。worktree 准备不读取 deck 的票据顺序/doing/done 投影来门禁；哪张票何时能开始由 flow 调度，deck 只由 `wb_flow_ticket_project` 做最终投影。等待人工 Request 的 Attempt 由 flow 结束并释放槽，Worker 侧不保留该租约。
- 构建/验证/发布在直接能力路径（`call_cancellable`）也观察取消：锁等待可取消、验证子进程可被杀死、构建在 `template.build` 前后检查取消；`template.build` / `store.publish` 的 peer 调用本身没有取消参数，发布一旦进入同步发布内部不伪造“取消成功”，只在开始前/边界检查取消（见未解决项）。

### 4. 与旧路径共存

- 新路径只走 `wb_flow_*` 动作与 flow Worker 协议；不创建 watcher、triage-followup、dev-run、Decision、旧的 `workbench.publish` 后台任务。
- 旧路径（`wb_dev_run`、`wb_agent_execution_watch`、`wb_dev_ticket_*`、`wb_pipeline_start`、旧 flow 定义）保持不变，不双写同一阶段同一任务状态；旧阶段逐步迁移，迁移前不删除旧入口。
- 新动作不读取旧 execution 作为执行事实（worktree prepare 也不写 execution，也不以 deck 票据投影门禁）；串行车道顺序由 flow 调度承担。

## 验证方式与结果

计划验证（实现后回填命令、计数与未解决项）：

- `flow_worker` 协议单测（假 flow + 假领域动作）：claim/heartbeat/finish、`needs_input`、取消、lease lost/重启、重复 grant/迟到 finish、4 并发槽位与排队/释放、资源键串行。
- `workbench::flow_actions` 单测：worktree 准备/集成幂等、串行车道/独立 worktree、票据投影幂等（状态/标签）、验证命令成功/失败/取消/越界 workspace、旧执行/Decision 不创建。
- 构建/发布动作用注入替身验证调用参数与同步行为，真实构建/发布仍由现有模板/store 测试与 #279 真实宿主覆盖。
- `cargo test`（插件全量，含旧路径回归）、`cargo fmt --check`、`node tools/size-lint.mjs`（仓库基线与本次改动都记录）。

### 实现回填（2027-01-01）

- 实现文件：`plugins/webxui/src/flow_worker.rs`（协议/池/租约/心跳/并发；`tests.rs` 覆盖协议）、`plugins/webxui/src/flow_domain.rs`（WebXUI 动作与发布/构建适配、`publish_sync_with` 共用发布记录维护、进程内资源键；`tests.rs` 覆盖替身与资源串行）、`plugins/webxui/src/workbench/flow_actions.rs`（worktree/投影/验证）、`plugins/webxui/src/workbench/worktree.rs`（可取消 `try_lock`）、`plugins/webxui/src/main.rs`（启动、`call_cancellable`、能力分发与旧异步发布共用资源键/发布记录维护）、`plugins/webxui/src/workbench/mod.rs`（白名单分发）、`plugins/webxui/package/manifest.json`（6 个新能力）、`plugins/webxui/README.md`、`skills/webxui/REFERENCE.md`、`GLOSSARY.md`。
- 单测结果：
  - `cargo test flow_worker::`：12 passed（claim/heartbeat/finish、取消、lease lost、重复 grant、迟到 finish、重启 recovery 不自答、4 并发槽位与排队、`needs_input` 释放槽、幂等失败由 flow 新 Attempt 重试、未知能力拒绝旧 `wb_dev_run`、`input_blob` 显式拒绝、live session 失效取消 in-flight 并重注册）。
  - `cargo test flow_domain::`：5 passed（同步 build 分发、同 app 发布串行/不同 app 并行、失败/取消映射、未知能力、资源锁原子等待）。
  - `cargo test workbench::tests::flow_`：16 passed（worktree 幂等/不写旧 execution、worktree 不读 deck 投影/顺序、串行车道共享 worktree、worktree 与 publish 共享资源键串行、票据投影幂等且不建 Decision、集成合并清理、验证命令成功/失败/越界 workspace/取消杀子进程）。
  - `cargo test flow_capability_lists_stay_in_parity`：1 passed（`FLOW_CAPABILITIES`/manifest/`CAPABILITIES`/`workbench::CAPABILITIES` 与 effect 对齐）。
  - 全量 `cargo test -- --test-threads=1`：337 passed / 0 failed（本环境系统临时目录写入被拒，测试命令把 `TEMP`/`TMP` 指向 worktree 内 `target/test-tmp/system-temp`）。
  - `node tools/size-lint.mjs`：本仓库基线已有 5 个与本次无关的失败（`plugins/agent` 的 `core/src/tools/mcp_provider.rs`、`package/payload/web/agent.js`、`agent-panel-host.js`、`src/plugin/files.rs` 与 stale whitelist）；本次未触碰 `plugins/agent`，新增文件不在 size-lint 范围。
  - 新文件 `rustfmt --edition 2021 --check` 通过；仓库级 `cargo fmt --check` 仍有既有未格式化文件（如 `src/assets.rs`），未做无关格式化。
  - 包级 DoD（本机 Windows）：`plugin-tools build --platform x86_64-pc-windows-msvc` 成功产出 `webxui-0.3.211-x86_64-pc-windows-msvc.spk`（283 files，13,754,880 bytes）；`plugin-tools check` 通过（`ok: true`，unsigned）；`plugin install` 成功；`plugin start/status` 为 running；HTTP `POST /api/v1/call` 调用 `webxui.status` 与 `webxui.wb_project_list` 成功，调用 `webxui.wb_flow_worktree_prepare` 对不存在项目返回预期领域错误；`plugin stop` 后为 stopped，再 `plugin start` 恢复 running。
  - 包级 DoD 限制：本机运行中的 svcd 宿主对 `flow.worker.register` 返回“flow worker 服务不可用”（日志 provider 已是 `webxui`），即当前宿主二进制不暴露 plugin-manager `333e18f0` 的保留服务 `flow`；因此真实宿主上的 Worker 注册/领取未能在本机冒烟，需宿主升级/重启到包含该 companion 实现的版本后由 #279 覆盖。
- 未解决项/阻塞：
  1. **flow 资源租约原语缺失**（本 ADR 决策 3）：无法实现跨插件进程/重启/多 worker 的 worktree/合并/发布串行；当前只保证 WebXUI 进程内锁，flow 侧资源租约需 plugin-manager 后续票。
  2. **插件能力幂等声明缺失**：所有新写动作在 flow 里是 `idempotent=false`，失败/租约丢失走 recovery Request；若后续要让验证/构建等安全重试自动恢复，需要 plugin-manager 扩展契约或由 flow 定义显式配置。
  3. `wb_flow_ticket_project` 的评论追加没有 deck 级幂等键，operator 重复 retry 可能重复评论；状态/标签投影已幂等。
  4. `wb_flow_worktree_integrate` 在 `cleanup:true` 已清理 worktree+分支后再次调用会因分支不存在失败；迟到 finish/重复 Attempt 由 flow fencing/Worker 侧保证不重复执行，若需要 operator 重试成功需先保留 worktree（`keep_worktree:true`/`cleanup:false`）或由 operator 核对 git 后 mark_success。
  5. **真实宿主端到端与 Request/恢复 UI** 不在本票：分别在 #279、#278；旧阶段/旧 flow 路径仍按 ADR-0186 §8 共存，未删除 watcher/followup/dev-run/Decision。本机宿主缺少 `flow` 保留服务，Worker 注册在真实宿主冒烟中只能确认“退避重试且不阻塞插件启动/能力调用”。
  6. **首期输入形态限制**：`Grant.input_blob` 明确拒绝为 `input_blob_unsupported`；`worker_context` 不解析/不回传。`call_cancellable` 对 `wb_flow_verify` 能杀死验证子进程，对 `wb_flow_build`/`wb_flow_publish` 只能取消资源锁等待与边界检查，`template.build`/`store.publish` peer 调用本身不可中断。
