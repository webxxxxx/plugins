# 0218 托管 Attempt 记录最新 turn，恢复不得用旧 turn 的 final 完成 WorkUnit

- 日期：2027-01-03
- 状态：Accepted
- 关联 issue：#314
- 关联代码：`plugins/agent/src/plugin/managed/attempt_state.rs`、`attempt.rs`、`recovery.rs`、`runner.rs`
- 后续修订：Partial 恢复的用户输入语义由 ADR-0221（#320）改为 `RetryLastStep`；本 ADR 关于最新 turn 判定与免模型 Final 收口的决策继续有效。

## 背景与事实

flow 托管 Worker 把 Attempt 的执行状态写到 `managed-worker.json`。`AttemptRecord.turn_id` 是中断/失败恢复时定位 transcript 回合的唯一指针：

- `record_turn_started` 在每次托管模型回合启动后调用（`runner.rs`），但当前实现是 `if record.turn_id.is_none()` 才写入，因此一个包含多个模型 turns / segments 的 Attempt 永远只记录**第一个** turn。
- 中断恢复时 `attempt.rs` 取 `previous_record.turn_id` 调用 `inspect_interrupted_turn`；该函数扫描该 turn 的 transcript 记录，若最后一条 assistant 消息无 tool_calls，就返回 `RecoveredTurn::Final { text }`。`recovered_final_outcome` 随即把该文本当作整个 WorkUnit 的最终结果并 `completed`，不再启动模型回合。
- 若首个 turn 已完成了一段工作（有 final 文本），而 Attempt 后来继续执行了第二段/新 turn 并在后者中途中止，恢复会误用首个 turn 的 final，导致整单提前完成。`mark_attempt_interrupted` 与 `run_attempt` 中的若干写入同样是 `if record.turn_id.is_none()` 才补写，保持旧值的倾向。

现场事实（#314，2027-01-03）：PdfCraft `run-1798903374007-0` 的 dev Attempt `att-wu-run-1798903374007-0:dev:1:3` 记录 `turn_id=turn-5`，对应较早的“票 4 已完成”final；该 session 的最新 turn 实际是 `turn-7`（正在处理票 6，transcript 末尾是工具结果）。插件升级重启导致 Attempt 中断后，operator 提交 recovery retry 创建 Attempt `:4`；`:4` 走 `recovered_from_transcript`，输出票 4 的旧文本，dev 节点提前 succeeded，随后 `dev_check` 失败：`development 阶段仍有 2 张实施票未完成`（#06/#07 open）。该问题不是 ADR-0217 直接交互改动引入的，但会被任何插件重启、升级或 lease 丢失触发。

## 决策

1. **记录最新 turn**：`record_turn_started` 每次都用当前 turn 覆盖 `AttemptRecord.turn_id`；`mark_attempt_interrupted` 与 `run_attempt` 的补写优先采用调用方提供的最新 `turn_id`（`Some` 时覆盖，`None` 时保留已有值）。这样 `managed-worker.json` 的 `turn_id` 始终指向 Attempt 实际最近启动的 turn。
2. **恢复侧防御**：`inspect_interrupted_turn` 在判定 `Final` 前，扫描最近 transcript 记录中所有带 `turn_id` 的记录，取最大 turn；若传入的 `turn_id` 不是最新 turn，直接返回 `Partial`，走既有的 `RECOVERY_CONTINUATION_PROMPT` 续跑路径，禁止用旧 turn 的 final 完成整个 WorkUnit。只有记录指向的 turn 就是 transcript 最新 turn，且该 turn 最后是已完成的 assistant 文本（无 tool_calls）时，才允许 `RecoveredTurn::Final` 的免模型恢复。
3. **保守优先**：无法确认（记录缺失、turn 不在最近记录窗口、存在更新的 turn）时一律 `Partial` 继续，让模型先核对会话与工作区再继续；宁可多一次模型调用，也不把未完成的多段工作误判为完成。单 turn、finish 丢失且 transcript 已有 final 的旧恢复路径保持“不重跑模型”。

## 取舍

- 选择在恢复入口做 transcript 最新 turn 校验，而不是只在写入侧修 `record_turn_started`：旧版本落下的 stale `turn_id` 仍可能被新版本读取，恢复入口必须防住。代价是用户若在流程 turn 完成后又在同一托管会话直接对话，较新的用户 turn 会让恢复走续跑而不是直接采用旧 final；这是偏安全的代价，continuation prompt 要求先核对状态。
- 只读取最近 1000 条 transcript 记录：超出窗口的 turn 视为无法确认，走续跑；避免为恢复全量扫描大 transcript。
- 不改 `recovered_final_outcome` 的 gate/question 处理；只有在 turn 校验通过后它才会被调用。

## 验证方式

- 回归一（记录最新 turn）：托管 Attempt 用两段 `segments`；第一段模型返回 final，第二段模型调用阻塞在本地 mock gate。断言 Attempt 记录的 `turn_id` 已从第一段更新为第二段；随后 lease 过期、recovery retry，必须发送 `RECOVERY_CONTINUATION_PROMPT` 并调用模型，输出续跑文本，而不是第一段 final；不得出现 `recovered_from_transcript: true`。
- 回归二（旧记录防御）：在第二段已经启动后，测试强制把 Attempt 的 `turn_id` 写回第一段（模拟旧版本 stale 记录），再触发 lease 过期与 recovery retry；恢复仍必须走续跑，不能把第一段 final 当整单完成。
- 既有 `completed_turn_transcript_recovers_without_rerunning_model` 保持通过：单 turn 已完成、finish 丢失时仍不重跑模型。
- 部署验证：Agent 版本升级、构建 SPK、安装运行；确认 `managed-worker.json` 与新日志行为。

## 实现事实（2027-01-03）

- `plugins/agent/src/plugin/managed/attempt_state.rs`：`record_turn_started` 改为每次写入当前 turn；`mark_attempt_interrupted` 在调用方给出 `turn_id` 时覆盖记录（不再仅在 None 时补写）。
- `plugins/agent/src/plugin/managed/runner.rs`：`run_attempt` 的 lease lost / finish 前置落盘 / finish accepted 三条路径均在 `item.turn_id` 存在时写入它，避免保留旧 turn。
- `plugins/agent/src/plugin/managed/recovery.rs`：新增 `record_turn_id` 覆盖全部 `SessionRecord` 变体，`inspect_interrupted_turn` 在扫描前取最近 1000 条记录中的最大 turn；若传入 turn 不是最新，直接返回 `Partial`，走 `RECOVERY_CONTINUATION_PROMPT` 续跑。只有记录指向最新 turn 时才允许按 final 免模型恢复。
- 测试：新增 `interrupted_multiturn_attempt_records_latest_turn_and_continues_recovery`（两段 segments，第二段 block 后 lease 过期，断言 Attempt `turn_id` 更新到第二段、恢复续跑并调用模型）与 `recovery_rejects_stale_recorded_turn_when_newer_transcript_turn_exists`（第二段启动后强制把记录写回第一段，恢复仍续跑）。既有 `completed_turn_transcript_recovers_without_rerunning_model`、`lease_expiry_cancels_turn_without_rerun_and_recovery_continues`、`restart_interrupts_turn_without_rerun_then_recovery_continues_same_session` 保持通过。
- 当前分支 `fix/managed-recovery-latest-turn`；Agent 版本 **0.41.156**（与 #315 横幅移除同版本发布，避免二次重启）。

## 验证记录

- `cargo test --offline`：**266 passed / 0 failed**（含两条新回归；一次并行跑中既有 `notify_reports_failed_and_cancelled_turns` 出现调度超时，单测与随后全量均通过）。
- Node：`flow-requests.test.mjs`、`managed-session.test.mjs`、`question-recommendation.test.mjs` 通过。
- JS 语法检查通过；`ui-dom.test.mjs` 的托管相关新用例通过（见 #315 记录），全量仍停在既有 `running state sync` 基线失败。
- 构建/安装：Agent **0.41.156** SPK 12,655,104 B（sha256 `fec0e6ad68997b682a3b47446238615ef787cb3c7ba74e5190590e655ae035ea`）构建通过，安装为 PID **12388** running；安装的 `agent.exe` 与分支构建产物 sha256 一致，`agent.js`/`agent-flow-requests.js/css`/`agent-managed-session.js`/`index.html`/`agent.css` 与源码哈希一致。安装前 Agent 托管运行中 Attempt 为 0，未中断其他流程。
- 现场限制：PdfCraft `run-1798903374007-0` 的 dev 节点已在旧代码下提前完成并 `dev_check failed`；本修复不会自动复活该 run，需后续选择继续完成 #06/#07 后 retry `dev_check`，或新建 delivery run。
