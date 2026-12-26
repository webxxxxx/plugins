# Agent 会话寻址、按会话审批/交互与 `chat.notify`

## Status

Accepted（2026-12-26，S4 前置 spike；workbench 主线接线前的最小实现）。

## Context

flow 直接调 `agent.chat` 需要按会话寻址；现状有几个限制：

- `session_new` 默认抢活动会话；`chat`/`cancel` 只对 active 生效（`ensure_session`/`state.active`），后台会话（切走时仍在运行、保存在 `state.background`）无法按 `session_id` 对话、取消或读取状态；
- `state` 是写操作（没有活动会话会新建）且返回全量 transcript；`pending_approvals` 只是 `state`/`session_view` 的字段，且只覆盖活动会话；`approve` 代码已支持 `session_id`/`remember` 但 manifest 未声明；
- agent 提问（question 围栏）没有按会话查询的待答列表，回写只能经 `chat.interaction_responses`；
- 回合结束只有广播通知（`turn_done` 等），没有确定性的 flow 回调；
- 审批默认 300s 自动拒绝，工作台规则/待办尚无对接点。

## Decision

1. **会话状态机**：
   - `session_new` 新增可选 `active`（默认 true，保持原行为）；`active=false` 时只在后台新开会话（不抢 active、不复用空会话、不改活动项目），返回 `session_id` 与 `active:false`。
   - `chat` 新增可选 `session_id`：目标可为 active 或驻留后台会话；不在内存但已登记的会话会 `resume_session` 后放入 `state.background`（不切换 active）。运行状态/并发计数按 active+background 一起判断；`pump_run` 结束逻辑同时处理两者。
   - `cancel` 新增可选 `session_id`：取消 active 或指定驻留会话（后台会话也可取消）；未指定时维持取消 active。
   - `state` / `session_state` 新增可选 `session_id`：可读 active/驻留后台会话，**不切换 active**；指定但不驻留时返回错误，指引用 `session_view`/`session_status`。不带参数行为不变。
2. **按会话查询与回写**：
   - 新能力 `session_status`：轻量读状态（running/turn_started_at_ms/active/background/project/workspace/pending_approvals 数量/策略/标题），不加载 transcript、不写会话、不切换 active；
   - 新能力 `pending_approvals`：按 `session_id`（缺省 active）列出等待中的工具审批（含 tool_call_id/tool_name/arguments/permission）；
   - 新能力 `pending_interactions`：按 `session_id` 读取未回答的 question 交互（kind/interactionId/sourceMessageIndex/题号/title/description/multiple/options）；回写仍走 `chat.interaction_responses`（按来源消息与选项校验后持久化）；
   - `approve` manifest 补 `session_id` 与 `remember` 声明（代码原有校验保留）；待审批键按会话，后台会话的审批可用 `session_id` 精准回写；`remember` 仍只在同一会话内有效（会话元数据持久化），**需求 revision 变化后的清理由工作台负责**（换会话/清 overrides）。
   - `session_view` 的只读结果增加 `pending_approvals` 与 `pending_interactions` 字段。
3. **事件**：现有 `transcript`/`turn_done`/`state`/`approval_request`/`approval_timeout`/`agent_event` 通知都带 `session_id`（宿主镜像到插件 UI 事件流）；消费方按 `session_id` 过滤。`turn_done` 增加终态 `status`（`completed`/`failed`/`cancelled`）；取消路径先发 `Cancelled` 再发 `Error(CoreError::Cancelled)`，终态保持 `cancelled`。
4. **`chat.notify`**：可选对象 `{run_id, wait_id?, signal?, key?}`（`run_id` 必填；`signal` 默认 `agent.turn_done`）。回合结束（成功/失败/取消三路径）在终态落定后由 `pump_run` **确定性调用一次**宿主 `svcd.flow_run_signal`：`{id: run_id, wait_id?, payload: {signal, key, status, session_id, turn_id}}`；失败只记日志，不改变会话终态。`steer` 与 `notify` 同时出现直接拒绝。当前宿主 `flow.runs.signal` 仍要求 `wait_id`；等 per-run 事件信箱按名字投递落地后，`wait_id` 会改为可选、`payload.signal` 承接名字语义。
5. **审批策略边界**：agent 保留现有 `auto_approve`/`approval_timeout_secs`（默认 300s）与审批桥语义，**不在 agent 内做路径/命令规则引擎**。工作台后台 worker 按 `session_id` 轮询 `pending_approvals`（或消费 `approval_request` 事件）后按安全规则 `approve {session_id}` 或转 Decision；超时前未处理会被 agent 自动拒绝并产生 `approval_timeout`，工作台记录该分支并走失败/重试。复杂项目可通过预设把 `approval_timeout_secs` 调大（主线配置），本 spike 不改默认值。
6. **技能路径**（事实澄清）：agent 包 `payload/skills` 已自带 matt 技能；`skills_root` 配置优先于随包目录。v1 工作台把 matt + svcd-plugin + webxui 技能汇总成共享目录并设 `skills_root` 即可（不改 agent 扫描逻辑、不做启停 UI），相关接线在主线的技能/宿主前置票里。

## Compatibility

- 所有新增参数都是可选的；`session_new`/`chat`/`cancel`/`state`/`session_state` 不带新参数时行为与原来一致（含 session_new 默认抢 active、复用空会话；state 无参仍可新建会话）。
- `session_view`/`state` 响应只增加字段；manifest 只扩 schema。已有 agent 测试（165 项）全部通过。
- 后台会话结束会被 `pump_run` 移出内存（原逻辑），此时 `state{session_id}` 会提示改用 `session_view`/`session_status`；再次 `chat{session_id}` 会自动恢复。

## Verification

新增 `src/plugin/session_addressing_tests.rs` 4 项集成测试（真实协议外壳 + mock 模型 + 假宿主）：后台会话 `session_new active=false` → 按 `session_id` chat/状态读取且 active 不变、`chat.notify` 成功路径；`pending_interactions` 查询与 `chat.interaction_responses` 回写；后台会话的 `pending_approvals`/`approve{remember}`；`notify` 的 failed（401 模型错误）与 cancelled（取消后台回合）路径。全部 agent 测试通过。

## 不在本 spike / 已知限制

- 工作台侧审批规则引擎、Decision 映射、超时联动与 revision 失效清理（S3/S4 后续接线）；
- `chat` 启动回合前的同步失败不触发 notify（当前仅在运行回合终态通知）；
- 事件仍是插件级广播，只保证带 `session_id`；没有按会话的独立事件订阅通道；
- 会话级预设/技能隔离、workspace lease、任务队列不在本票（S4 明确不做）。
