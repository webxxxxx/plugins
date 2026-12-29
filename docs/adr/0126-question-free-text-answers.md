# ADR-0126：question 每题支持自由填写且不必选择选项

## 背景与当前事实

- Agent 内置 `question` 交互由 `plugins/agent/src/interactions/question.rs` 解析：题目必须有 1..50 个选项；`pending_interactions` 只返回题目、选项与单选/多选信息。
- Agent 交互响应由 `plugins/agent/src/interactions/mod.rs::InteractionResponse` 表示，当前只有 `kind`、`interactionId`、`sourceMessageIndex` 与 `selected`。`parse_responses`/`validate_shape` 要求 `selected` 为 1..32 项；`QuestionKind::validate_response` 还要求单选题恰好选择一项；序列化给模型时只包含 `selected`。
- Agent 前端内置 question 扩展（`plugins/agent/package/payload/web/extensions/question/index.js`）为每个选项渲染 radio/checkbox；`agent-interaction-store.js` 的待选记录只有 `selected`，`collectResponses` 跳过没有选择的记录，因此界面和协议都没有“只填写想法”的入口。
- WebXUI 工作台把 Agent 的 pending question 聚合成 `agent.question` Decision（`plugins/webxui/src/workbench/agent.rs::interaction_check`），题目保存在 `questions[]`。工作台 UI（`workbench-view.mjs`）只渲染选项，`workbench-model.mjs::decisionAnswer` 与后端 `decisions.rs::parse_question_answer` 都要求每题至少选一个选项；旧 `allow_free_text` 只用于非 question 的普通待办，不能用于 `questions[]` 里的每一题。
- 现有选项、单选/多选、题号、幂等 Decision 与回写路径应继续工作；历史 Decision 与旧 transcript 只包含 `selected` 时仍要能读取和显示。

## 决策

1. **协议增加可选自由文本**：`InteractionResponse` 增加默认空的 `freeText`（Rust 字段 `free_text`，camelCase 序列化）。`selected` 与 `freeText` 至少有一项非空；两者可以同时存在。选项存在时仍校验选项 id、单选/多选和重复规则；仅填写自由文本时不要求选择选项。自由文本去除首尾空白后必须非空，最多 4000 字符，保留换行。
2. **question 语法不新增字段**：`question` 仍要求提供选项，所有 question 默认允许自由填写，不需要模型声明开关；`freeText` 是用户响应，不是题目定义的一部分。
3. **Agent 交互回显与提交**：Agent 首页每个 question 卡片增加可选的多行输入框；输入内容与 `selected` 一起按会话/key 保存在 interaction store（包括本地未提交草稿），任一非空即可发送。响应在有自由文本时携带 `freeText`；摘要、已答锁定和历史回放都显示自由文本。模型收到的受控序列化在自由文本非空时包含 `freeText`。
4. **WebXUI 待办逐题填写**：工作台每个 `wb-question` 卡片增加可选多行输入框，进度与提交按钮按“已选选项或已填文字”判断完成；答案项为 `{"key", "selected", "free_text"}`（空文本可省略）。仅填写文字也通过前端与后端校验；单选仍最多选一个选项，允许选择后再写补充。工作台重绘待办时把逐题文字与选项草稿一起缓存并在恢复后刷新进度，避免输入中途刷新丢失。
5. **Decision 存储与回写兼容**：`parse_questions_answer` / `parse_question_answer` 读取每题 `free_text`（兼容 `freeText`）并保留到 `answer.answers[]`；单题快捷路径同时在顶层保留 `free_text`。`wb_agent_apply_decision` 写回 Agent 的 `interaction_responses` 时携带 `freeText`；Agent 界面直接回答后同步 Decision 时也从 transcript 读取 `freeText`。无效/历史只有选择的数据保持原样可读。
6. **不改变普通待办**：没有 `questions[]` 的 Decision 继续按 `options`/`allow_free_text` 处理；本次不把普通待办的自由文本开关扩展到所有 question，因为 question 默认支持自由填写。

## 取舍与边界

- 自由文本不受选项约束，模型必须把 `freeText` 视为用户明确表达的想法；它不替代选项的幂等/单选校验，也不是新选项 id。
- 文本上限设为 4000 字符，避免把超长内容直接写入协议/模型上下文；UI 用 `maxlength` 与后端双重限制。
- 历史 Decision、旧 transcript 和旧客户端不传 `freeText` 时行为不变，不需要数据迁移。
- 本轮不改原型、开发阶段 prompt 的题面格式，不改 question 的选项数量/长度限制，不新增“纯自由问答”的 `question` 类型；跳过/取消待办时草稿按原语义丢弃。

## 验证方式

- Agent Rust 单测：仅自由文本、仅选项、两者并存、两者皆空、单选多选、选项仍校验、空白/超长文本、旧格式默认空、`freeText` 序列化与模型上下文。
- Agent JS：interaction store 的草稿保存/恢复、自由文本与选项组合、`collectResponses`、已答锁定；question 扩展的输入框/摘要/已答回放（浏览器 DOM 测试与静态/纯逻辑断言）。
- WebXUI：`decisionAnswer` 与 UI 测试覆盖逐题自由文本、只填文本、选项+补充、空文本拒绝、单选校验；Rust 测试覆盖 Decision 解析、历史读取、`wb_agent_apply_decision` 与 transcript 同步写入 `freeText`。
- 全量命令：`cd plugins/agent && cargo test --offline`、`cd plugins/webxui && cargo test --offline -- --test-threads=1`、相关 Node 测试、`node tools/size-lint.mjs`、`git diff --check`；部署后用真实宿主验证两个界面的自由填写提交与回显。
- 验证结果（2026-12-30，#205）：Agent 全量 212 passed（包含 `chat` 持久化 `freeText` 与模型上下文、交互协议/题目校验/序列化回归）；WebXUI 串行全量 194 passed；`workbench-ui-test.mjs` 33 passed；新增 `interaction-store.test.mjs` 通过（草稿只填文字、选项+文字、取消选择保留文字、跨创建恢复、已答锁定、transcript 重放）；`node tools/size-lint.mjs` 仍为既有 5 条违规无新增，`git diff --check` 通过。完整 `plugins/agent/tests/ui-dom.test.mjs` 本机仍因 Edge `--dump-dom` 返回空 DOM 无法执行；改用已安装资产通过 Edge CDP 做了真实 DOM 冒烟：Agent question 输入框可只填文字并启用发送、WebXUI 两张题目卡可只填文字、进度变 2/2，点击提交收到逐题 `freeText`。已构建并替换安装 Agent 0.41.153 与 WebXUI 0.3.211，安装二进制 SHA-256 与构建产物一致。
