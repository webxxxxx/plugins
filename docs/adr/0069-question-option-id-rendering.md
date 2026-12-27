# ADR-0069：question 选项 id 宽松化与不静默丢弃

- 状态：Accepted（2026-12-28；实施票 #168）
- 关联：`plugins/agent/src/interactions/question.rs`、`plugins/agent/src/plugin/question_events.rs`、ADR-0062

## 背景

todo 需求拆解时 agent 一次输出 13 道 ```question``` 围栏，但工作台只收到 11 道：`version`（选项 id 为 `0.2.0`/`0.1.4`/`0.1.3`）和 `page-change-record`（选项 id 含 `changelog+comment`）没有进入待办 Decision，用户看不到问题，agent 只能在下一轮换 id 重问。

## 事实

- `question.rs` 的 `parse_questions` 逐围栏解析，`parse_question` 失败时静默忽略该围栏；没有日志/提示。
- `parse_question` 用 `valid_slug` 同时校验 `question.id` 与 `option.id`，字符集仅允许小写字母、数字、`_`、`-`。
- 因此 `0.2.0`、`changelog+comment` 等自然选项 id 使整道题被丢弃；`pending_interactions` / 工作台 Decision 都看不到该题。
- 现有测试 `parses_question_fences_and_ignores_malformed_ones` 只覆盖了非法 JSON 被忽略，没有覆盖合法 JSON 因选项 id 字符集被丢弃的路径。

## 决策

1. **选项 id 放宽**：`question.id` 继续用严格 slug（小写/数字开头，小写字母、数字、`_`、`-`，≤64 字符）；`option.id` 改用独立校验，允许首字符为 ASCII 字母或数字，其余允许 ASCII 字母、数字、`_`、`-`、`.`、`+`，≤64 字符。这样版本号 `0.2.0`、`0.1.4`、`0.1.3` 和 `changelog+comment` 可直接作为稳定选项 id，答案与选项一一对应，不需要改写或丢弃题目。
2. **不静默丢题**：`parse_question` 的校验错误继续作为非法围栏处理（错误 JSON/缺字段仍不生成可答问题），但选项 id 不再因点号/加号被误判；补测试锁定合法 JSON + 这类选项 id 会被完整解析。
3. **测试**：在 `question.rs` 单测加入用户报告的两道原题形状（含 `0.2.0` 等和 `changelog+comment`），断言 `parse_questions` 返回 2 题且选项数量/ id 原样保留；回归原有畸形 JSON 忽略用例。

## 取舍

- 不把所有字符串都接受为选项 id：仍限制为无空格/控制字符的 ASCII 安全集合。若未来需要中文或任意 id，再单独放宽并补协议校验。
- 未改 question 围栏的其它长度/字段上限；本次只解决选项 id 字符集导致的静默不渲染。

## Implementation

- `plugins/agent/src/interactions/question.rs`：新增 `valid_option_id`（首字符 ASCII 字母/数字，其余允许 ASCII 字母/数字/`_`/`-`/`.`/`+`），`parse_question` 的选项校验从 `valid_slug` 切到它；`question.id` 仍用 `valid_slug`。
- 单测 `option_ids_with_dots_and_plus_are_accepted`：使用 `0.2.0`/`0.1.4`/`0.1.3` 与 `changelog+comment` 两道题，断言两题及选项原样解析。

## Verification

- agent `cargo test`：**187 passed**（含新增 `option_ids_with_dots_and_plus_are_accepted`；原有畸形 JSON 忽略用例保持通过）。
- 已合并 main、推送并 release agent v0.41.152（本机部署）。


