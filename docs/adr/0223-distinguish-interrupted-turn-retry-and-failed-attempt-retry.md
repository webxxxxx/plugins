# 0223 区分会话中断 retry 与任务失败 retry

- 日期：2027-01-03
- 状态：Accepted
- 关联 issue：#322
- 关联代码：`plugins/agent/src/plugin/managed/attempt.rs`、`plugins/agent/README.md`、`plugins/agent/src/plugin/managed/tests/cases.rs`
- 关联 ADR：ADR-0221、ADR-0222

## 背景与事实

- 现有恢复分支把两类不同的事都当成“上一次 turn 的 retry”：
  1. **会话中断**：Attempt 状态为 `interrupted`（lease lost、插件/宿主重启等），上一模型回合已经开始/产生 transcript，但还没跑完。ADR-0221 已把主路径的 `RecoveredTurn::Partial` 改为 `TurnStart::RetryLastStep`，不追加 user 消息。
  2. **任务失败**：Attempt 状态为 `finished`、`outcome=failed`（包括 `turn_failed`、max model steps、工具/构建失败），或者回答 Attempt 失败。它已经是“跑完但失败”，不是会话中断；但当前 `attempt.rs` 的 `finished_failed` 分支和 answers 分支的 `previous_failed` 分支仍使用 `TurnStart::RetryLastStep`。
- `RetryLastStep` 只把会话最后一步重新发给模型，不注入上一次失败的错误文本；因此失败 Attempt 重试时模型看不到上次为什么失败。这与会话中断 retry 的语义混在一起，无法携带日志。
- `AttemptRecord.error: Option<String>` 已保存上一次失败的错误详情（例如 `turn exceeded max model steps`、工具/构建错误）；`run_with_hidden_context` 已有“系统隐藏上下文”机制（runner 的 step-limit continuation、审批结果复用同一机制），可以用于把失败错误注入下一次 Attempt，而不产生新的 user 消息。该机制不把隐藏上下文显示为用户输入。完整 stderr 由宿主日志保存，给模型的只应是短摘要（上限 2,500 字符）。
- 回答/审批分支中 `interrupted` 且 `RecoveredTurn::Partial` 的路径也会重试上一模型步骤；`NotStarted` 或没有 `turn_id` 的路径仍可能需要新的 continuation prompt（此前连回合都没开始，没有“上一回合”可重试）。

## 决策

1. **会话中断 retry**：`interrupted` 且 `RecoveredTurn::Partial` 一律走 `TurnStart::RetryLastStep`（含 answers 分支的 `previous_interrupted` Partial 路径）；不新增 user 消息。`RecoveredTurn::Final` 继续免模型收口；`NotStarted`/无 turn_id 的路径保留原有的 continuation prompt。
2. **任务失败 retry**：`finished_failed` 和 answers 分支的 `previous_failed` 不再走 `RetryLastStep`。改为 `TurnStart::Prompt { prompt: "", hidden_context: failed_attempt_context(record), responses: [], replay_calls: [] }`：新 Attempt 复用同一会话，模型看到一条 system 隐藏上下文，内容包含上一 Attempt 的 `error`（截断到 **2,500 字符**并带截断标记），不把它变成新的 user 消息。
3. **失败上下文的格式**：`[上一次 Attempt 失败]\n上一次执行失败。以下是上一 Attempt 记录的错误/日志摘要；请先核对并修复原因，不要重复已经成功的步骤：\n<error>`。这是 system 上下文，不是交互答案，也不写入 `user_prompts`。
4. **不改 flow 的 retry 分类**：`flow.runs.retry` 仍只负责节点/阶段恢复；错误详情由宿主 hook/activity 生成。若错误详情包含 stderr（宿主 #1198），它会原样进入 Agent 隐藏上下文。
5. **不自动重试所有失败**：恢复仍由操作员/flow recovery 决定；Agent 只负责“新 Attempt 如何拿到失败上下文”，不改变 flow 的重试策略。

## 取舍

- 选择隐藏 system 上下文而不是新 user prompt：避免把恢复说明变成用户任务，保持用户输入只有一个；同时让模型看到真实失败原因。对需要重新回答问题的场景，保留原 answers 分支的 `responses_present`/answer-turn 处理。
- 只带 `AttemptRecord.error` 的前 2,500 字符摘要（含宿主提供的日志路径），不把完整日志塞进模型上下文；完整 stderr 留在轮转的宿主 hook 日志（#1198）。
- 回答分支的 `NotStarted` 仍使用 `RECOVERY_CONTINUATION_PROMPT`，因为此时没有已开始的上一回合，`RetryLastStep` 会报“没有可重试的用户输入”；这是“从没开始”而不是“可原地重试的中断”。

## 验证方式

- `managed_turn_step_limit_without_workspace_progress_opens_recovery` 之后的恢复：新 Attempt 的模型请求最后一条为 system，含 `[上一次 Attempt 失败]` 与 `max model steps` 错误；不新增 user 消息；模型能据此返回完成文本。
- `interrupted_answer_attempt_retries_last_step_without_new_user_message`：中断的 answer 回合恢复后，请求仍是同一 [交互选择] 回合、user 消息数不增加，不出现 recovery 说明 user prompt；回答不会再次提交（flow request 仍 resolved/answer group 不再新建）。
- 既有 `completed_turn_transcript_recovers_without_rerunning_model`（Final 免模型）、中断 Partial 的 `RetryLastStep`、gate/answers 用例继续通过。
- `cargo test --offline managed::tests -- --test-threads=1` 全量通过。

## 实现记录

- `plugins/agent/src/plugin/managed/attempt.rs`：
  - 新增 `FAILURE_CONTEXT_CHARS=2500` 与 `failed_attempt_context()`，生成 `[上一次 Attempt 失败]` 的 `Message::system`，错误过长时带截断说明；成功重试上下文不写入 user 消息。
  - answers 分支 `previous_failed` 改走隐藏失败上下文的 `TurnStart::Prompt`；`previous_interrupted` 的 `RecoveredTurn::Partial` 新增 `RetryLastStep` 分支（`Final` 仍免模型，`NotStarted` 保留原 continuation prompt）。
  - 主分支 `finished_failed` 从 `RetryLastStep` 改为隐藏失败上下文的 `TurnStart::Prompt`；中断 `RecoveredTurn::Partial` 保持 `RetryLastStep`。
- 测试 `plugins/agent/src/plugin/managed/tests/cases.rs`：
  - 新增 `failed_attempt_retry_uses_hidden_failure_context_not_retry_last_step`：step-limit 失败恢复后断言第二个模型请求最后一条为 system、含 `[上一次 Attempt 失败]` 与 `max model steps`，user 消息数不变。
  - 更新 `interrupted_answer_attempt_retries_last_step_without_new_user_message`：中断回答恢复重试上一回合，最后请求仍为 `[交互选择]` 用户回合，无 recovery 说明 prompt，user 消息数不变。
- 版本/文档：Agent **0.41.160**；README、ADR-0221 后续修订、ADR-0223、changelog 同步。
- 验证：目标失败重试/中断回答用例通过；全量 `cargo test --offline -- --test-threads=1` **269 passed / 0 failed**（含 `failure_context_tests` 的截断/空错误摘要两项）。期间两个既有 session_addressing 用例在并行负载下各偶发一次超时/竞态，单独复跑与随后全量均通过，与本票改动无交集。
