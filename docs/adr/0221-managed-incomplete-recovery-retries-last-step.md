# 0221 托管 Attempt 未完成恢复重试上一回合，不追加用户输入

- 日期：2027-01-03
- 状态：Accepted
- 关联 issue：#320
- 关联代码：`plugins/agent/src/plugin/managed/attempt.rs`、`recovery.rs`、`runner.rs`、`managed/tests/cases.rs`
- 关联 ADR：ADR-0218
- 后续修订：任务失败（`finished_failed` / previous_failed）的重试语义由 ADR-0223（#322）拆分；本 ADR 的 `interrupted + Partial -> RetryLastStep` 决定继续有效，README 中“问题/审批回答与已有失败 Attempt 的恢复路径不变”一句由 ADR-0223 修订。

## 背景与事实

- flow 托管 Attempt 被中断或租约过期后，`daemon`/Agent 的恢复协议先用 recovery RequestGroup 请操作员选择 `retry`；Agent 收到 `recovery_request {command:"retry"}` 后创建恢复 Attempt。
- 恢复 Attempt 在 `plugins/agent/src/plugin/managed/attempt.rs` 用 `inspect_interrupted_turn` 检查上一 turn：
  - `Final`：transcript 中该 turn 已有无 tool_calls 的 assistant final，且它仍是最新 turn，可直接按完成收口（ADR-0218）。
  - `Partial`：任务未完成（例如 transcript 最后是工具调用/工具结果，或记录的 turn 不是最新 turn）。当前代码却把 `RECOVERY_CONTINUATION_PROMPT` 作为全新的用户 Prompt 调 `run_turns_for_attempt`，因此：
    1. 会话 transcript 会多出一条用户消息“上一次回合因插件/宿主重启或租约过期被中断……”；
    2. 这不是平台已有 `/retry` 的语义；`chat.rs::retry_turn` 与 `TurnStart::RetryLastStep` 明确采用“原地重试上一个模型步骤，不追加 user 消息”；
    3. 失败的原始用户任务仍应是唯一用户输入，恢复只是继续执行未完成步骤。
- 其他恢复分支（等待问题的回答、等待审批后的续跑、旧 Attempt 已失败）不都属于“中断且任务未完成”，它们要么本来就需要回答用户输入，要么已有 `previous_failed` 的 `RetryLastStep` 分支，不能混为一谈。
- 现场事实（2027-01-03）：PdfCraft 的旧 dev 会话 `session-1798904479258637800` 在中断被直接对话续跑后，会话里出现了操作员追加的长用户输入“继续完成实施票 #06 和 #07……”。这与期望的恢复语义不一致，也让 UI 看到伪造的用户任务。

## 决策

1. **未完成中断恢复走 `TurnStart::RetryLastStep`**：`RecoveredTurn::Partial` 分支不再构造 `Prompt { RECOVERY_CONTINUATION_PROMPT }`，改为 `TurnStart::RetryLastStep`。复用 `run_turns_for_attempt` 已有的重试路径，重试上一个模型步骤；不记录新 user turn，不新增 `user_prompts`。
2. **已完成 transcript 保持免模型收口**：`RecoveredTurn::Final` 与 `recovered_final_outcome` 不改，避免单 turn 已完成、finish 丢失时重复调用模型。
3. **非中断恢复路径不改**：问题回答、审批回答、已有 `previous_failed` 的恢复仍按原逻辑发送必要的回答或重试；只修正“中断且 Partial”的续跑输入语义。
4. **保留恢复可观测性**：Attempt 仍记录同一 session、最新 turn；`turns` 计数按实际模型回合写入。删除对 `RECOVERY_CONTINUATION_PROMPT` 作为用户输入的依赖后，测试改为断言“模型请求次数增加、未新增用户消息、会话仍复用同一 session”。

## 取舍

- 选择 `RetryLastStep` 而不是保留一段隐藏的用户提示：隐藏提示仍会改变 transcript 的用户任务边界，且可能与原任务冲突。重试上一回合由模型看到原始用户任务 + 已发生的工具结果，符合 `/retry` 的语义。
- 不把 `RECOVERY_CONTINUATION_PROMPT` 改写成 system 消息：本次只改恢复输入的类别，避免扩大模型上下文协议变更。
- 该修复不自动复活已经由旧逻辑完成/失败的旧 flow run；旧 run 的状态与票据数据由后续数据修复处理，通用恢复逻辑先落地。

## 验证方式

- 单测：中断未完成恢复后，模型请求数增加，但会话 transcript 的 user 消息数不增加；恢复后仍复用原 session，最终输出来自重试回合。
- 单测：多段 segments 在第二段中断后，恢复重试第二段的未完成步骤，不会重新发送第一段/第二段的用户 prompt。
- 单测：transcript 已有最新 turn 的 final（finish 丢失）仍免模型完成；旧 turn final 不得完成多段 WorkUnit。
- 验证后 Agent 版本 bump、构建安装、检查运行中 Attempt。

## 实现记录

- `plugins/agent/src/plugin/managed/attempt.rs`：`RecoveredTurn::Partial` 分支改为 `TurnStart::RetryLastStep`，注释说明与 `/retry` 同义、不追加用户消息；不再在该分支构造 `RECOVERY_CONTINUATION_PROMPT`。
- 单测 `plugins/agent/src/plugin/managed/tests/cases.rs`：
  - 新增 `transcript_user_messages` 辅助读取会话 transcript 的 user 消息。
  - `restart_interrupts_turn_without_rerun_then_recovery_continues_same_session`、`lease_expiry_cancels_turn_without_rerun_and_recovery_continues`、`interrupted_multiturn_attempt_records_latest_turn_and_continues_recovery`、`recovery_rejects_stale_recorded_turn_when_newer_transcript_turn_exists` 四个恢复用例改为按模型请求序号返回恢复结果，断言重试请求仍是原始用户任务、没有恢复说明用户消息、transcript user 消息数不变、session 复用。
  - `completed_turn_transcript_recovers_without_rerunning_model` 保持免模型收口：模型请求数仍为 1，输出 `recovered_from_transcript=true`。
- `cargo test --offline managed::tests -- --test-threads=1`：**30 passed / 0 failed**（2027-01-03）。
- Agent 版本 **0.41.159**；README、changelog、Cargo/manifest 同步。

## 验证记录

- `cargo test --offline --bin agent managed::tests -- --test-threads=1`：30 passed（目标单测全部通过）。
- 全量 `cargo test --offline -- --test-threads=1`：**266 passed / 0 failed**（2027-01-03）。
- 部署：Agent 0.41.159 SPK 12,654,080 B，sha256 `b5b47b89db107c70c6e0b595863192ccbba836974fcee36a33b0b9863661ed09`；安装后 `agent.exe` 与分支构建产物 sha256 一致，PID 4992 running。部署时没有运行中的托管 Attempt，未打断其他流程；旧 dev 会话此时已正常结束。
