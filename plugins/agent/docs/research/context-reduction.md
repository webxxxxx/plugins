# 在不损害任务效果的前提下减少上下文占用：主流 Agent 框架调研

- 检索日期：2026-12-21（在线文档与 API 会变化，Beta 接口名与默认值以文末来源为准）。
- 调研对象：Claude Code / Claude Agent SDK / Claude Developer Platform、OpenAI Agents SDK / Responses API、LangChain、LlamaIndex、DeepSeek Harness（DSH）、OpenHands、SWE-agent、Aider。
- 本仓库基线：`plugins/agent` 调研时 HEAD `3721b61`（已包含自动压缩、超大工具结果修剪、上下文溢出重试、`read_file`/`grep`/`glob`、`subagent`、prune 记录的恢复应用）。本文件只记录调研与建议，不修改插件代码。
- 证据标签：
  - `[事实]`：官方文档、官方 API 参考、官方源码或论文摘要直接陈述。
  - `【推断】`：我基于已查事实做的比较、归因或风险判断，不等于官方结论。
  - `【建议】`：针对本仓库的具体建议。

> 核心结论：最稳妥的顺序通常是**先无损外置与检索化（spill / 按需读取 / 子代理隔离），再修剪旧工具结果，最后才做摘要压缩**。工具结果清理和结构化摘要能以较低成本延长会话；但摘要应被视为“有损检查点”，必须配套近期窗口、工具调用配对、原文可回读、失败/溢出恢复与收缩校验。现有公开评测多为厂商内部评测或特定基准，不能直接外推到“任意编码任务都不会掉效果”。

---

## 1. 工具输出边界：截断、分页、溢出写文件与提示

### 1.1 对比总览

| 实现 | 单次输出边界与截断形态 | 原文可恢复方式 | 分页 / 检索提示 |
|---|---|---|---|
| Claude Code | Bash 约 30,000 字符内联；超出后给 spill 文件路径与最多 2,000 字符预览，输出工作文件超过 64 MiB 后截断；Read 有 token 上限，整文件超过 256 KB 或分页读取超限时报错；Glob 有结果数上限并带截断标志 | Bash 完整输出写工作文件，模型用 Read/Grep 读；后台任务输出也通过 Read 读输出文件 | Bash/Read 的截断提示明确指路；Read 支持 `offset`/`limit`，超限给 `PARTIAL view`；Grep 默认 `files_with_matches`，并支持 `content`、`count` 与 `offset`；Glob 命中上限时提示缩小模式 [S6][S7] |
| Anthropic API context editing | API 不负责单次工具输出截断；按 token 阈值清除**旧工具结果**，替换为占位文本；可用 `clear_at_least` 要求至少回收一定 token；默认只清结果，可选连工具调用参数一起清 | 原文不在 API 侧保留（由客户端自行外置；官方另提供 Memory tool） | `keep` 保留最近 N 个 tool use、`exclude_tools` 排除特定工具；清除会使 prompt cache 失效，所以提供 `clear_at_least` 让清理达到值得失效缓存的规模 [S1] |
| OpenAI Agents SDK | 内置 `ToolOutputTrimmer` 在每次模型调用前修剪**旧轮次**中超限的工具输出，默认保留最近 2 个用户轮次及其后全部内容，超过 500 字符的结果替换为最多 200 字符预览；没有在官方文档中看到内置通用 spill 文件机制 | 完整历史仍在 Session 中（修剪只发生在模型输入过滤器）；原始输出可由应用保存 | `RunConfig.call_model_input_filter` / `session_input_callback` 可在模型调用前改写输入；`SessionSettings(limit=N)` 只取最近 N 项，但官方明确警告可能截断一个轮次 [S17][S18] |
| OpenAI Responses API | `ModelSettings.truncation="auto"` 让服务端在上下文溢出时丢弃最旧 item（需显式设置，不是默认）；`/responses/compact` 与服务端 `context_management.compact_threshold` 返回不透明加密 compaction item | context 压缩项是压缩后状态，不是原文回读工具；独立 compact 端点是无状态、ZDR-friendly | Responses 服务端压缩 `compact_threshold`；Agents SDK Sessions 可做 compaction [S20][S22] |
| LangChain | `trim_messages` 可在模型调用前按 token/消息数裁剪；`ContextEditingMiddleware` 默认 `ClearToolUsesEdit(trigger=100000, keep=3)` 清除旧工具输出为 `[cleared]` 占位符 | 依赖应用保存原始 transcript；文档未提供内置 spill | `trim_messages` 推荐 `strategy="last"`、`start_on="human"`、`include_system=True`，并明确提醒 ToolMessage 必须跟在其 AIMessage tool call 之后；Context editing 可 `exclude_tools`、`clear_tool_inputs`、`clear_at_least`、自定义 `placeholder` [S23][S25][S26] |
| DSH | 可选 `spill-policy`：结果超过 `maxInlineBytes` 时保存全文，模型看到预算内的 head/tail 预览 + 省略字节数 + 文件定位 + 读取/搜索提示；`read` 结果不 spill 以避免 read→spill→read 循环；`compaction-tool-result-pruner` 在压缩阈值触发后把超过 8,192 码点的工具结果剪为前 4,096 + 标记 + 后 1,024 | spill 文件可由 read/grep 读；修剪只改模型表面，完整原始事件仍在追加式会话日志中，并可用 `sourceEventSeqs` 精确回放 | `output-retention` 提供 `TextRetainer`（head/tail/headTail 字节窗口）、`ItemRetainer`（head 窗口+精确省略计数）；工具自己提供恢复指引；DSH 的 read 工具是 `offset`/`limit` 行窗口并带行号与 `totalLines`，glob/grep 负责收集完整结果到 spill 文件 [S30][S31][S32][S33] |
| 本仓库 Agent 插件（现状） | `read_file` 单次最多 128 KB，先整文件读入内存再截断；`grep` 最多 200 条、每行 300 字符、总计 64 KB；`glob` 最多 1,000 条；`exec` 默认最多 1 MiB 且只保留头部；后台 job 256 KB；宿主工具调用 64 KB；MCP 工具结果 256 KB；没有统一 spill 文件 | 工具原始结果留在会话 JSONL；最新提交新增 `ToolResultPruned` 记录并把原始 Tool 记录保留在日志中，恢复时会重放修剪 | `read_file` 有 `offset`/`limit` 与截断提示，但没有总行数/下一页游标；`grep` 无 `files_with_matches`/`count`、无分页；`glob` 无分页；`exec` 没有中段省略提示或原文路径 [L1][L2][L3][L4] |

### 1.2 官方文档/源码事实

**Claude Code**

- `[事实]` Bash/PowerShell 会把命令输出流式写入工作文件；命令输出超过 5 GB 会被终止。有效结果内联阈值约 30,000 字符；超出后模型拿到保存路径、最多 2,000 字符预览，工作文件超过 64 MiB 的部分被截断，模型需要时用 Read 或 Grep 读取。失败命令的摘录来自 read-back window，可用 `BASH_MAX_OUTPUT_LENGTH`（默认 30,000，最大 150,000）或 `bashOutputMaxChars`（最大 128,000）调整。一些云会话的预览显示开头和结尾 [S7]。
- `[事实]` Read 返回带行号内容，支持 `offset`/`limit`；整文件超出 token 限制时返回第一页与 `PARTIAL view` 提示，告诉模型收到了多少以及如何继续分页；整文件超过 256 KB，或分页读取超 token 上限时，直接报错让模型改用更小范围或 Grep。`allow_large: true` 会按会话剩余上下文的容量决定而不是默认上限（较新版本）[S7]。
- `[事实]` Grep 有三种输出模式：`files_with_matches`（默认，仅路径）、`content`（带文件:行号:内容）、`count`（每文件匹配行数与总数）；支持 `offset`，若 offset 超过最后一个匹配，会明确返回 `No entries at this offset` 而不是让模型误以为没有匹配。Glob 结果按修改时间排序并有上限，命中上限时结果内有截断标志，供模型缩小 pattern [S7]。
- `[事实]` 后台任务的旧 `TaskOutput` 工具已移除，文档指示用 Read 读取后台任务的输出文件；这进一步把“大输出”统一到文件系统路径与按需读取上 [S7]。

**Anthropic API context editing**

- `[事实]` `clear_tool_uses_20250919` 在会话 token 数达到配置阈值后生效，按时间顺序清除最旧的工具结果，并把每个被清除结果替换为占位文本，使 Claude 知道内容已被移除；默认只清工具结果，`clear_tool_inputs: true` 时连同工具调用参数一起清 [S1]。
- `[事实]` 可配置 `trigger`（如 `input_tokens`）、`keep`（保留最近 N 个 tool use）、`clear_at_least`（至少回收多少 token，否则不执行，避免为很小清理破坏缓存）、`exclude_tools`。文档明确说明工具结果清除会使缓存前缀失效，因此 `clear_at_least` 用来判断“这次清理是否值得打断 prompt cache” [S1]。
- `[事实]` 官方同时提供 Memory tool：由客户端在受控目录实现 `view`/`create`/`str_replace`/`insert`/`delete`/`rename` 等文件命令，让模型把跨会话信息写到上下文之外；`view` 支持 `view_range` 按行读文件 [S3]。

**OpenAI Agents SDK / Responses API**

- `[事实]` 默认 Session 在每个 run 前取回全部会话历史；`SessionSettings(limit=N)` 可只取最近 N 项，让 `RunConfig.session_settings` 按单次运行覆盖。文档明确提示“item 数量限制可能截断一个轮次”，并示例说明需要回调跳过开头的半个轮次。`session_input_callback` 可改写“历史 + 新输入”的合并结果；`call_model_input_filter` 在每次模型调用前最后改写输入 [S17]。
- `[事实]` OpenAI Agents SDK 的 Context management 文档明确区分“本地 context”（仅应用/工具可见）与“LLM 可见 context”；会话状态应通过 `result.to_input_list()`、session、`conversation_id` 或 `previous_response_id` 等机制携带，而不是把本地上下文对象混入模型上下文 [S21]。
- `[事实]` 内置 `ToolOutputTrimmer` 是一个 `call_model_input_filter`：保留最近 `recent_turns`（默认 2）个用户消息及其后全部内容不变；更早的、超过 `max_output_chars`（默认 500）的工具输出替换成最多 `preview_chars`（默认 200）字符的预览；`trimmable_tools` 可限定工具名，缺省所有工具都可修剪。文档说明结构化输出按模型可见文本负载计长，预览也会控制在 `max_output_chars` 内 [S18]。
- `[事实]` `ModelSettings.truncation` 可取 `"auto"` 或 `"disabled"`，默认 `None`；`"auto"` 让 Responses API 在上下文将溢出时丢弃最旧会话 item，而不是让请求失败（官方文档与模型参考）[S20]。
- `[事实]` Responses API 的 Compaction 指南区分两种形态：服务端 compaction（在 `POST /responses` 请求里设置 `context_management` 的 `compact_threshold`，超过渲染 token 阈值时服务端自动压缩，不另发 `/responses/compact`）与独立 compact 端点（无状态、ZDR-friendly，返回紧凑窗口，其中含不透明的加密 compaction item；可保留部分原 item）。在本次检索到的页面中未找到 `compact_threshold` 的默认值说明 [S22]。
- `[事实]` Agents SDK 的 `OpenAIResponsesCompactionSession` 包装一个 Session，在每轮结束后根据 `should_trigger_compaction` 决定是否调用 `responses.compact`；默认规则不是 token 阈值，而是**除用户消息和 compaction item 之外的候选 item 达到 10 个**。它支持 `compaction_mode="previous_response_id"`、`"input"` 或默认 `"auto"`（`store=False` 时回退到 input），并明确不要包裹 `OpenAIConversationsSession` [S17][S19]。
- `[事实]` 该包装器把 clear-and-rewrite 当作可恢复替换：替换失败或被取消后会尝试恢复旧历史；对 `add_items`/`pop_item`/`clear_session` 与整个压缩过程串行化；并记录 generation，发现另一个 run 已更新历史时跳过“过期压缩”。代价是自动压缩完成前 run 不会结束，流式场景下输出 token 结束后可能再等数秒 [S17]。

**DSH**

- `[事实]` `spill-policy` 的 `maxInlineBytes` 默认省略（即默认禁用）。启用后，对最终、已接受、纯文本且超过上限的结果：先经 `ctx.spillStore` 保存全文，再把模型可见结果替换为“有界 head/tail 预览 + `(Omitted N bytes. Full formatted result stored at: <locator>. Use read with offset/limit, or grep this path to search within it.)`”；整个替换（含通知）不超过 `maxInlineBytes`。`read` 结果不参与 spill（防循环），嵌套调用、非文本块、被阻止的结果也不参与；spill 失败时保留原始结果，绝不把成功工具调用变成错误。只有模型可见副本变化，规范程序化返回值不变 [S31]。
- `[事实]` `output-retention` 明确区分“预算事实”和“上游不完整”：`truncated` 仅表示因为上限而漏掉了本可获得的内容，不表示权限失败、二进制跳过、提供方部分失败等。`TextRetainer` 按 UTF-8 字节切 head/tail，切割不留下无效 UTF-8；`ItemRetainer` 保留有序头部并可精确报告省略数量（调用方继续消费直到结束）。库不带工具自有恢复指引，恢复措辞由各工具提供 [S32]。
- `[事实]` `compaction-tool-result-pruner` 仅在压缩触发条件满足后运行（压力或溢出确认后、选择待压缩内容之前），默认把超过 8,192 Unicode 码点的文本工具结果替换为前 4,096 + “middle pruned”标记 + 后 1,024；替换保留工具调用、步骤、错误和元数据，只改文本内容。完整原始结果保留在追加式日志中，替换事件通过 `sourceEventSeqs` 引用它，便于回放和检查；未达到压力阈值的对话完全不动 [S33]。
- `[事实]` 只有达到压力阈值时才修剪，可以只靠确定性修剪把上下文压回阈值内，从而跳过摘要模型调用；修剪结果若无法记录，运行会失败，但已经应用的修剪保持有效 [S33]。

**LangChain**

- `[事实]` `ContextEditingMiddleware` 默认使用 `ClearToolUsesEdit`：`trigger=100000`、`keep=3`、`clear_at_least=0`、`clear_tool_inputs=False`、`exclude_tools=()`、`placeholder="[cleared]"`；其参数语义与 Anthropic context editing 的 tool result clearing 类似。`clear_tool_inputs=True` 会把 AI 消息中的工具调用参数替换为空对象 [S23][S25]。
- `[事实]` `trim_messages` 在直接配合聊天模型时，文档建议 `strategy="last"` 保留近期消息、`start_on="human"` 让裁剪后历史从人类消息（或 system 后跟人类消息）开始、`include_system=True` 保留系统消息；并特别说明通常 ToolMessage 只能出现在带 tool call 的 AIMessage 之后 [S26]。
- `[事实]` LangGraph 场景下，短期记忆由 checkpointer 持久化消息状态；LangChain 文档给出的减负路径是在 `@before_model` 中间件里用 `RemoveMessage` 删除旧消息，或使用 `SummarizationMiddleware` 摘要。文档同时指出，纯裁剪/移除消息可能丢失被移出队列的信息，这正是需要摘要等更精细手段的原因 [S27]。

### 1.3 对比与推断

- `【推断】` 工具输出层最有效的做法不是“把字符串砍到 N 字节”，而是**同时满足四件事**：模型看到的内容有界且保留头尾；省略事实可核对（省略了多少、为什么）；完整内容有可检索的落点；元数据（退出码、错误、文件路径、工具调用 id）不丢。Claude Code 与 DSH 的一手文档分别展示了“spill 工作文件 + 路径提示”和“head/tail + 省略字节数 + 定位与检索提示”两种成熟形态 [S7][S31]。
- `【推断】` 只做 head 截断（如本仓库 `exec` 的当前实现）在失败日志上尤其危险：异常栈、测试失败摘要、最终编译错误通常出现在尾部；只保留尾部又可能丢掉命令头和早期警告。`head+tail` 或失败时偏尾部预览，比单纯 head 更稳健 [L4][S31]。
- `【推断】` 工具结果修剪与 spill 是互补而非替代：修剪让模型当前上下文更小；spill 让“我需要再确认那一行”仍然可恢复。若原始结果只在会话 JSONL 中但模型没有读取工具，模型实际上无法恢复它 [L1][S31]。

---

## 2. 压缩 / 摘要式上下文管理

### 2.1 对比总览

| 实现 | 触发方式与默认阈值 | 保留策略 | 失败、溢出与摘要质量机制 |
|---|---|---|---|
| Claude Code | 接近 auto-compact window 时自动压缩；未配置时通常到模型上下文上限，原生 1M 模型默认约 400K（部分情形更晚）；可 `/autocompact`、`CLAUDE_CODE_AUTO_COMPACT_WINDOW` 等调整 [S9][S14] | 摘要替代旧历史，保留近期上下文与关键信息；压缩后自动重载 CLAUDE.md、auto memory、技能描述、git 快照、plan 等；最多给出最近 5 个被读/改文件的**路径**；已调用技能按每技能前 5,000 token、总计 25,000 token 重挂，旧的先丢 [S6][S11][S14] | 摘要本身是独立请求（可复用热前缀缓存）；过早丢细指令可能影响后续；连续多次压缩后上下文立刻再次填满会报 “Autocompact is thrashing”，官方给出分段读、带 focus 压缩、交给子代理、调高窗口或 `/clear` 的恢复路径 [S8][S10][S13] |
| Claude Agent SDK | 复用 Claude Code 的 auto-compact window；自动压缩后发出 `system` / `compact_boundary` 消息；`/compact` 可按需触发；`PreCompact` hook 可归档完整 transcript [S14][S15] | 与 Claude Code 相同；SDK 文档强调早期具体指令可能不保留，持久规则应放 CLAUDE.md（每次请求重新注入）或压缩说明中 [S14] | 支持通过 CLAUDE.md 写 summarization instructions、`/compact` 加 focus；`PreCompact` hook 触发前执行自定义逻辑 [S14] |
| Anthropic API Compaction | `context_management.edits` 中使用 `compact_20260112`；阈值 compaction 的 `trigger` 默认 150,000 input tokens，最小 50,000；可自定义 `instructions`；`pause_after_compaction` 可在生成摘要块后暂停以插入保留消息 [S2] | 服务端把较早上下文摘要为 compaction block；摘要块可跨请求复用；支持 thread 限制，thread 不接受 `instructions` [S2] | 若线程未生成摘要，API 仍停在触发点，compaction block 内容为 null，`stop_reason` 为 `compaction`（或被安全拦截时为 `refusal`）；实现需处理无摘要、重试与 thread 的限制 [S2] |
| OpenAI Agents SDK 压缩会话 | 默认在每个 turn 后检查；默认当候选 item（排除用户消息与 compaction item）≥ 10 个时压缩，非 token 阈值；可传 `should_trigger_compaction` 自定义、`{"force": true}` 强制 [S19] | 调用 `responses.compact` 重写 Session 历史；支持 previous_response_id/input/auto 三种历史提供方式 [S19] | 可恢复替换与并发保护、stale generation 跳过；自动压缩完成前流式 run 可能等待数秒；`RunState.from_json()` 恢复审批时自动压缩可能被跳过，需要后续 turn 再触发 [S17] |
| OpenAI Responses 服务端 compaction | 在 `POST /responses` 的 `context_management.compact_threshold` 设置阈值；渲染 token 越过阈值时服务端执行；独立 `/responses/compact` 可显式无状态压缩 [S22] | 返回加密 compaction item，携带关键先前状态与推理；不透明、非人类可读；紧凑窗口还可能包含保留的原 item [S22] | 不依赖客户端摘要模型；在本次检索页面未找到 `compact_threshold` 默认值/最小值的一手说明，需查最新 API 参考或实测 [S22] |
| LangChain SummarizationMiddleware | `trigger` 默认 `None`，即不配置就不自动触发；可单阈值、AND 字典、OR 列表；条件支持 `tokens`/`messages`/`fraction` [S23][S24] | `keep` 默认 `('messages', 20)`；按 AI/Tool 配对保持消息成对；`trim_tokens_to_summarize` 默认 4,000 token，超出时先裁剪待摘要历史 [S23][S24] | 摘要生成错误经 `Runnable.with_retry` 最多尝试 3 次（明显不可重试的 ModelError 除外）；摘要 prompt 超出模型窗口（`ContextOverflowError`）时，切掉历史中间部分后重试一次；仍失败则传播底层错误，**不伪造摘要**；多模态消息被摘要后只保留文本摘要 [S23][S24] |
| LlamaIndex Memory | 当前推荐的 `Memory` 类默认 `token_limit=30000`，`chat_history_token_ratio=0.7`；达到令牌上限时按优先级截断 memory blocks；旧 `ChatSummaryMemoryBuffer` 通过迭代摘要保留近期缓冲 [S28][S29] | 短程聊天历史+长期 memory blocks 合并后不超过总 token limit；长期 facts 超过上限时自动摘要压缩；较旧示例已标注 `ChatSummaryMemoryBuffer` deprecated，推荐 `Memory` [S28][S29] | 文档描述了块级 `truncate()` 与优先级，但本次检索未找到 LlamaIndex 自动摘要失败/上下文溢出重试的一手细节（见 §4.4） [S28][S29] |
| OpenHands SDK | 默认 condenser 为 `LLMSummarizingCondenser`；架构文档列出默认 `max_size=120` events、`keep_first=4` events；超过事件阈值时触发 [S34][S35] | 保留最早的 `keep_first` 个事件与近期消息，摘要中间事件；用 `Condensation` 事件记录 `forgotten_event_ids` [S34][S35] | 摘要用单独 LLM（可选更便宜模型）；官方指南宣称最高约 2x/turn 成本降低与“等价或更好”的软件工程表现，链接到厂商博客；本次检索未独立复核该评测 [S34] |
| DSH | 默认 `thresholdRatio=0.8`，触发阈值 `floor(min(W × 0.8, W − O − B))`，其中 W=上下文窗口，O=请求输出预留，B=`headroomTokens`（默认 65,536）；加 `modelPolicies` 可按 provider/model 覆盖；`/compact` 可强制 [S30] | 逐字保留近期历史的预算为 `W − O` 的 16%（`retainRatio=0.16`，与 `retainTokens` 互斥）；保留范围避开节点 0 的系统提示，且必须平衡；`compactionRetries=1` 表示首次摘要后压力仍高时额外再试 1 次 [S30] | `maxOverflowRetries=1`：仅对提供方确认的上下文窗口超限错误，绕过普通阈值与保留策略、尝试最大平衡头部缩减，并且只在表面替换成功后重试；摘要失败会保留最新持久表面；**拒绝不缩小源内容的摘要**；日志事务防止半提交，摘要调用只保存返回文本、排除推理与工具调用 [S30] |
| 本仓库 Agent 插件 | 默认 `context_window=128000`，触发阈值默认 3/4（合 96,000）；支持 `/compact` 强制；最新提交加入溢出错误后的压缩重试（最多 1 次）[L2][L1] | 保留最近最多 8 条消息且最近最多 16,000 token，至少 1 条；若保留窗口以 Tool 消息开头会向前扩，避免拆开工具交换；单组工具结果超预算时整组进摘要；已有摘要会带入下次摘要请求 [L2][L1] | 摘要 prompt 要求保留事实、路径、命令结果、未决问题、用户确认结论等；要求“不输出工具调用标记”；若输出 DSML/`<tool_call`/`"tool_calls"` 则重试一次，再降级到确定性摘要；空摘要/流中断/提供方错误会停止；摘要后计算 `tokens_after` 但当前未做“必须缩小”校验；摘要请求失败（含摘要请求自身溢出）当前未做专门恢复 [L1] |

### 2.2 关键机制拆解

#### （1）自动阈值不是统一答案，但都在给输出预留余量

- `[事实]` Claude Code 当前文档说明：未设置窗口时，通常压缩发生在模型上下文上限；对当前原生 1M 窗口模型，`auto` 默认接近 400K（某些情况更晚），且允许 `/autocompact`、环境变量或设置调整 [S9]。
- `[事实]` DSH 的公式把生效请求输出上限 `O` 与 65,536 token 的额外余量从窗口里扣掉，再取 `0.8×W` 与可用空间的较小值；保留预算再取 `W−O` 的 16% [S30]。
- `【推断】` 这三种策略的共同点是**不用满原始窗口**：给模型输出、工具 schema、系统提示和下一轮工具结果留空间。本仓库当前默认 3/4 触发、1/4 保留（约 16k token）与 DSH 的 16% 保留接近，但没有显式扣除“请求输出上限”和额外 headroom；接入不同 provider 时若 `max_tokens` 较大，可能触发过晚 [L2][S30]。

#### （2）摘要质量约束：结构化模板 + 精确事实 + 不缩小拒绝

- `[事实]` DSH 的摘要指令要求冻结的 Markdown 结构（Primary Request and Intent、Key Technical Concepts、Files and Code、Errors and Fixes、Pending Jobs、Current Work、Next Step、Critical Context），并明确要求保留精确文件路径、命令、错误字符串、标识符、数值、函数签名与语法片段；若对话已含旧 `<compacted-summary>`，要求“不要把旧检查点原样抄一遍：保留仍为真的事实、丢弃过期事实、合并新信息” [S30]。
- `[事实]` DSH 在替换前验证摘要必须比被遮蔽内容更小，否则报错并不提交；摘要请求只保留返回文本，排除推理与工具调用；替换使用 `compaction/start` → 摘要 → `compaction/summary`+替换 → `compaction/end` 的先记录标记事务 [S30]。
- `[事实]` LangChain 明确不伪造摘要：三次重试（含摘要输入超窗口时的“切掉中间”重试一次）仍失败就抛出底层错误；摘要时保持 AI/Tool 成对 [S24]。
- `[事实]` Anthropic 的工程博客建议：在复杂 agent trace 上先最大化摘要召回，再迭代提高精度；过激压缩会丢掉“重要性稍后才显现”的细节；清理工具结果是“最安全、最轻量”的压缩形式 [S5]。
- `【推断】` 摘要模板不是格式装饰，而是把“路径/命令/错误/标识符”变成显式必填项，降低模型自由发挥时漏掉精确信息的概率。但模板本身不能保证正确，仍需收缩校验、原文回读与评测。

#### （3）多次压缩、增量摘要与“压不下去”的重试

- `[事实]` Claude Code 允许连续压缩，但若单个大文件或工具输出让上下文在压缩后立刻回满，连续几次后报告 thrashing error，而不是无限循环；恢复建议包括分段读、带 focus 的 `/compact`、把大文件工作移到子代理、调高窗口或 `/clear` [S8][S13]。
- `[事实]` DSH 的摘要请求会把已存在摘要作为前序，要求合并新旧并丢弃过期事实；`compactionRetries` 仅在“替换成功但仍高于阈值”后追加尝试；`maxOverflowRetries` 在提供方确认溢出后最多重试一次，且只有表面替换成功推进才授权重试 [S30]。
- `[事实]` OpenAI 的 compaction wrapper 在替换失败或取消后尝试恢复旧历史，并通过 generation 避免旧压缩覆盖新历史；回滚本身若也失败会记录日志并可能无法恢复 [S17]。
- `[事实]` LangChain 的摘要失败重试不针对所有 `ModelError`：认证、请求非法等明显不可重试错误不会重试；若摘要 prompt 超出上下文，切掉历史中段重试一次，仍失败就向上抛 [S24]。
- `【推断】` “摘要请求本身也会溢出”是常被忽略的边界：待摘要历史可能正好在窗口边缘，加上摘要指令就超限。先裁剪摘要输入（按消息/总量预算）并在溢出时切中段重试，比直接让整个用户回合失败更稳妥；但不能用“伪造摘要”掩盖失败。

#### （4）缓存与摘要的相互影响

- `[事实]` Claude Code 文档：压缩会替换消息历史，使“对话层”缓存失效；但生成摘要的请求会复用系统提示、工具与被摘要历史的热前缀缓存（若缓存还热），所以压缩请求本身通常比看起来便宜；压缩后下一轮需要重建较短历史的缓存。Claude Code 还把由其自身 compaction 或清理旧工具结果造成的缓存未命中计为 “expected rebuilds”，与意外的缓存失效分开统计 [S10][S16]。
- `[事实]` DSH 在摘要调用中逐字回放系统提示、工具与待遮蔽消息，使辅助摘要调用成为会话的真实前缀，从而复用提供方热前缀缓存；替换后从第一个被替换历史 token 起缓存失效，之前未变前缀仍可复用 [S30]。
- `[事实]` Anthropic context editing 文档指出工具结果清除会使缓存前缀失效，`clear_at_least` 用来保证一次清理值得缓存失效；LangChain 也提供 `clear_at_least` 同名参数 [S1][S25]。
- `[事实]` SWE-agent 文档直接提醒：`LastNObservations` 这类每次改写历史中间内容的处理器会破坏 prompt caching；并且现代长上下文模型下它不一定还需要 [S36]。
- `[事实]` DSH spill 是追加式替换，位于可复用前缀之后，因此不会使既有 KV cache 失效 [S31]。
- `【推断】` 对支持缓存的 provider，**压缩频率与触发点的选择本身是成本优化问题**：在自然任务边界压缩、批量清理旧工具结果、避免每步改写前缀，通常比“接近上限才被动压缩”更可控；但缓存前缀复用不能以牺牲任务正确性为代价。

---

## 3. 修剪、清理、检索式按需加载与上下文隔离

### 3.1 按需加载与渐进披露

- `[事实]` Anthropic 的 context engineering 文章描述了 agentic search / just-in-time context：Claude Code 通过 `CLAUDE.md` 预先加载少量稳定规则，用 glob/grep 按需发现文件；文章还提到 agent 可以做目标查询、存储结果，并用 Bash 的 head/tail 分析大数据而不把完整对象拉进上下文 [S5]。
- `[事实]` Claude Code 的 context window 文档列出了启动时加载的内容：系统提示、auto memory、MCP 工具名、**技能描述**（不是技能正文）、CLAUDE.md 等；技能正文在调用时进入对话，调用后保持到后续轮次；auto-compaction 时对已调用技能按每技能前 5,000 token、总 25,000 token 上限重挂，最旧的先丢 [S6][S11]。
- `[事实]` Claude Code 的子代理在自己的上下文窗口运行，主对话只看到最终结果/摘要；非 fork 子代理不继承主对话历史，fork 则继承完整系统提示、工具和历史，且首个请求可复用父会话的 prompt cache；fork 的工具调用和输出仍留在子代理一侧，只把最终结果回传 [S12]。
- `[事实]` Claude Agent SDK 的 session fork 会复制原会话历史但互相独立；sessions 文档明确会话只保存对话，不保存文件系统状态 [S15]。
- `[事实]` Anthropic 的 structured note-taking 建议把进度、决策、未完成事项写入上下文外的文件（如 `NOTES.md`）或在后续需要时再拉回；Memory tool 让 Claude 在专属目录创建/读取/更新/删除持久文件；官方推荐按任务类型选择：需要来回对话用 compaction，迭代开发且有清晰里程碑用 note-taking，复杂并行研究用多代理架构 [S3][S5]。
- `[事实]` Claude Code 文档建议把需要长期生效的规则放在 CLAUDE.md 等每次请求重新注入的位置，而不是放在易被摘要掉的初始对话；压缩后还会重读项目规则、auto memory、无 scope 规则、git 状态与 plan；文件内容本身不会恢复，只给最近最多 5 个文件的路径让人重读 [S6][S8][S14]。
- `[事实]` Aider 在每次请求中附带仓库地图（repo map），只包含关键符号和签名；由依赖图排序选取最相关部分，`--map-tokens` 默认 1k token，并会随聊天状态动态扩展；模型需要更多细节时再要求把文件加入聊天 [S37]。
- `[事实]` OpenHands 的 condenser 默认保留最早 `keep_first=4` 个事件与最近的交换，摘要中间事件，并用 `forgotten_event_ids` 跟踪被压缩事件；架构上 condenser 可替换、可流水线组合 [S34][S35]。
- `[事实]` SWE-agent 的 history processor 可在请求前裁剪历史：`LastNObservations` 只保留最近 n 个 observation（被省略的替换为 “Old environment output: (n lines omitted)”），`RemoveRegex` 按正则移除历史内容（如 `<diff>...</diff>`），`CacheControl` 只标记最近消息以配合缓存；文档明确指出 `LastNObservations` 在原始论文中保留最近 5 个 observation，且会破坏 prompt caching [S36]。
- `[事实]` OpenAI Agents SDK 的会话恢复与持久化警告：取消/超时可能导致会话历史里缺少“工具调用—结果”中的结果；文档提醒新 tool call ID 不能代替业务幂等键，需按应用语义处理。Session 还提供 `pop_item` 纠正最近条目 [S17]。
- `【推断】` 渐进披露的共同原则是：**常驻的是索引/契约，不是正文**。技能只常驻名称与描述、工具只常驻少量高频 schema（其余走搜索/激活）、文件只常驻路径或 repo map、子代理只回传摘要、历史只保留当前任务所需证据。本仓库已有的宿主工具 `host_tools_search` / `host_tools_describe` / `host_tools_call` 与会话级动态激活已体现这一原则，可以继续沿用 [L1][L2]。

### 3.2 清理、修剪与原文可回读

- `[事实]` Anthropic 工程博客把工具结果清理称为最轻量的 compaction 形式，并说明 Claude Code 的 compaction 会保留架构决策、未解决 bug、实现细节，同时丢弃冗余工具输出；“compaction 后的上下文”在 Claude Code 中还会附带最近访问文件的路径（官方文档明确为最近修改的最多五个文件路径）[S5][S6]。
- `[事实]` DSH 的推荐组合是 token 测量 + `compaction-tool-result-pruner` + `compaction-basic`：在摘要之前先做无需模型调用的 head/tail 修剪，若压力已解除就不调用摘要模型；未达到压力阈值的会话不修剪 [S30][S33]。
- `[事实]` DSH 的 `spill-policy` 把完整输出存到 spill 文件，并在通知里明确告诉模型用 `read` 的 offset/limit 或 `grep` 该路径；`read` 类结果不参与，避免自我循环；spill 失败不影响原工具成功 [S31]。
- `[事实]` OpenAI 的 `ToolOutputTrimmer` 用“保留最近轮次全文、旧工具输出只留预览”的方式减轻历史负担；但它是模型输入层的临时视图，不提供持久 spill 定位 [S18]。
- `[事实]` OpenAI 的 `call_model_input_filter` / `session_input_callback` 给应用提供了在模型调用前过滤、裁剪、注入的钩子；这比在业务工具里零散截断更集中 [S17][S18]。
- `[事实]` Claude Code 的 `PRECompact`/SDK PreCompact hook 可在压缩前归档完整 transcript [S14][S15]。
- `【推断】` “修剪 + 外部原文”要形成闭环，至少要满足：①修剪结果里有稳定可读的定位；②模型可用的工具能读取/搜索该定位（或能重跑原工具）；③日志保留未经修剪的原始事件；④恢复/回放时同一 `tool_call_id` 的修剪结果被一致地重放。DSH 的 `sourceEventSeqs` 和本仓库最新提交的 `ToolResultPruned` 记录+恢复重放都在朝这个方向走，但本仓库还缺“模型能读回原文”的路径 [L1][S30][S31][S33]。

### 3.3 子代理 / fork 的隔离效果与语义差异

- `[事实]` Claude Code 文档称子代理适合“会淹没主对话的搜索结果、日志、文件内容”，子代理在独立窗口里工作、只返回摘要；主会话看不到中间工具调用和输出。非 fork 子代理从零上下文开始，需要主代理提供任务上下文；fork 继承完整对话，适合尝试并行方案，且因为系统提示/工具相同可复用父缓存 [S12]。
- `[事实]` Anthropic 官方工程博客认为子代理常能把探索过程压缩为给主代理的 1,000–2,000 token 摘要，使主代理只保留高层计划 [S5]。
- `[事实]` 本仓库的子代理也有独立会话上下文，工具调用结果不进入父会话；但返回给父模型的 payload 里除最终 `output` 外，还包含 `session_id`、`workspace`、`usage` 以及过滤掉 `Model` 事件后的完整事件列表 Debug 文本（其中可能包含压缩摘要、错误、被插话的消息、工具完成统计等）[L5][L8]。
- `【推断】` 子代理的上下文收益取决于**回传负载**。如果父模型仍收到完整事件列表的 Debug 文本或没有上限的最终输出，隔离节省会被显著抵消；保留最小元数据 + 有界最终结果 +（可选）完整记录路径，才更接近 Claude Code/Anthropic 描述的“只返回压缩摘要”效果 [L5][S12][S5]。

---

## 4. 效果与风险证据

### 4.1 有论文或官方评测支撑的做法（以及不能过度推广的边界）

| 证据 | 结论 | 适用边界与注意点 |
|---|---|---|
| Liu et al., *Lost in the Middle: How Language Models Use Long Contexts*（TACL 2023）[S38] | 多文档 QA 与键值检索中，相关信息位于输入**开头或结尾**时表现常最好，位于长上下文中部时显著下降；即使长上下文模型也如此 | 不是 agent 压缩实验；不能直接推出“任何摘要都更好”，但支持保留头尾、近期信息、减少中间噪声、注意关键信息位置 |
| Chroma Technical Report, *Context Rot: How Increasing Input Tokens Impacts LLM Performance*（2025）[S39] | 在控制的简单任务上评测 18 个模型，输入越长，表现越不稳定且常下降；并非简单 NIAH 能覆盖 | 厂商技术报告而非同行评审；作者自述任务简单、非真实世界全覆盖、机制未解释；支持“上下文不是越长越好”，不等于“具体压缩算法都无损” |
| Anthropic, *Managing context on the Claude Developer Platform*（2025-09-29）[S4] | 内部 agentic search 评测：仅 context editing 相对 baseline +29%；memory tool + context editing +39%；在 100-turn web search 评测中，context editing 使本会因上下文耗尽失败的工作流完成，并减少 84% token 消耗 | 厂商内部评测，公开文章未给完整任务集、baseline、置信区间或独立复现；只能说明在特定 agentic search 任务上有收益，不能保证编码任务同等幅度 |
| Kang et al., *ACON: Optimizing Context Compression for Long-horizon LLM Agents*（ICML 2026）[S40] | 在 AppWorld、OfficeBench、Multi-objective QA 上，通过失败分析迭代优化自然语言压缩指南，峰值 token 用量降低 26–54%，相对既有压缩基线提升任务成功率；小模型在特定设置下最多提升 46% | 学术论文，但任务不是通用编码 agent；方法含针对 agent 失败轨迹优化压缩指南，部署成本与泛化需评估；不能直接推断本仓库的 head/tail 修剪参数 |
| Kovács, *Squeez: Task-Conditioned Tool-Output Pruning for Coding Agents*（arXiv 2026 预印本）[S41] | 在由 SWE-bench 交互记录与合成工具输出构建的 11,477 个样本（618 手工测试集）上，微调小模型按任务查询抽取最小证据块，达到 0.86 recall、0.80 F1，同时移除 92% 输入 token，优于较大零样本模型与启发式基线 | 单作者、7 页预印本，未同行评审（至少检索时如此）；测的是“证据块识别”而非端到端编码任务成功率；说明任务条件化修剪有潜力，但不等于简单 head/tail 足够 |
| 各框架官方文档（Claude Code、OpenAI、LangChain、DSH 等）[S1]–[S37] | 描述了大量机制、默认值与失败处理；部分文档给出工程经验或内部评测，但通常没有公开的同条件消融实验 | 应视为“设计事实”和“官方经验”，不应把默认值当成已验证最优；不同模型/任务/provider 需要自己的 A/B 评测 |

### 4.2 常见失败模式、证据与缓解

| 失败模式 | 证据（官方文档/源码/论文） | 缓解实践 |
|---|---|---|
| 丢失精确路径、标识符、版本号、错误字符串 | Claude Code 文档承认早期具体指令在 compaction 后可能丢失，并给出“持久规则放 CLAUDE.md、文件只给路径重读”的补救 [S6][S8][S14]；DSH 摘要指令显式要求原样保留路径/命令/错误字符串/标识符/数值/签名 [S30]；`trim_messages` 与 `SummarizationMiddleware` 都提醒工具消息与 AI tool call 配对 [S24][S26] | 摘要用结构化字段；明确列出“必须逐字保留”的标识符与文件路径；给最近文件路径和可读回路径；对摘要做事实清单抽检；把长期规则从对话移到系统/工作区规则（本仓库已有 `AGENTS.md`/`GLAD.md` 注入）[L2] |
| 摘要错误被固化为后续前提（“错误摘要固化”） | `【推断】` DSH 已专门处理“已有摘要”的合并（保留仍真、丢弃过期、合并新信息），说明多轮摘要会继承前序错误/过时事实是现实风险 [S30]；LangChain 在摘要失败时选择传播错误而不是编造摘要 [S24] | 摘要时同时提供“已有摘要 + 待摘要历史”，要求核对并丢弃过期结论；保留原始 transcript 与原文检索入口；重要阶段做用户可见检查点/可回退；不要把一次摘要当不可变真相 |
| 过度裁剪最近消息或拆散工具调用 | OpenAI Sessions 文档明确 `SessionSettings(limit=N)` 可能截断一个轮次，并示例需跳过开头的半个轮次；取消/超时可能留下缺失的 tool result [S17]；`trim_messages` 文档要求 ToolMessage 跟随对应 AIMessage tool call [S26]；本仓库在保留窗口以 Tool 开头时向前扩，并对恢复时的缺失工具结果做合成补齐 [L1] | 保留窗口必须在工具调用边界对齐（成对保留或整组移除）；除消息数外设 token 下限；不要用“只保留最近 N 条”作为唯一策略；对恢复/截断后的序列做合法性校验 |
| 破坏 tool call / tool result 配对 | LangChain `trim_messages` 架构说明；OpenAI Sessions 关于 Chat Completions 可能拒绝缺失结果的警告；DSH 布局中对平衡范围与工具配对的处理 [S26][S17][S30] | 执行前/请求前验证每个 assistant tool_call 有对应 tool 结果（或明确的合成中断结果）；压缩和修剪都按整组工具交换移动；保留 tool_call_id 与调用参数，除非明确选择 `clear_tool_inputs` |
| 压缩/清理导致缓存失效，成本反而上升 | Claude Code prompt caching 文档：压缩使对话层缓存失效，摘要请求本身可复用热前缀 [S10]；Anthropic context editing 提示清除会使缓存失效，设 `clear_at_least` [S1]；SWE-agent 明确 `LastNObservations` 会破坏 prompt caching [S36]；DSH 说明 spill 追加式不破坏缓存，压缩从替换点失效 [S30][S31] | 批量清理并设最小回收量；在自然任务边界压缩；避免每步改写前缀；让摘要请求复用系统提示/工具/热历史前缀；监测 cache read/write 与缺失原因；对不支持缓存的 provider 不强行照搬缓存优化 |
| 摘要请求自身溢出、超时或失败 | LangChain 文档：摘要 prompt 超出模型上下文时切掉历史中段重试一次，仍失败则传播错误 [S24]；DSH 设 `maxOverflowRetries=1`、`compactionRetries=1` 并保留失败时的持久表面 [S30]；本仓库摘要请求出错/流中断/空摘要会直接停止回合 [L1] | 对待摘要输入按字符/ token 预算逐条裁剪并限制总量；对摘要请求的上下文溢出做一次“切中段”或缩小范围的恢复；区分可重试错误（429/超时/溢出）与不可重试错误（认证/参数非法）；恢复后校验表面确实缩短 |
| 压缩 thrashing（压完立刻回满）或无效摘要覆盖原历史 | Claude Code 文档的 thrashing 错误与恢复步骤 [S8][S13]；DSH 明确拒绝不缩小源内容的摘要 [S30]；本仓库目前只计算 `tokens_after`，未校验是否缩小 [L1] | 摘要替换前要求估算/计量 token 严格下降（最好设最小降幅）；失败则不写检查点并保留原历史/原摘要；限制连续压缩次数；优先把超大工具结果 spill/修剪，而不是靠反复摘要消耗；向用户/日志暴露失败原因 |
| 摘要模型输出工具调用标记或非自然语言内容 | 本仓库有 `SUMMARY_INSTRUCTION` 禁 tool 标记、`summary_contains_tool_markup` 重试与确定性降级 [L1]；DSH 摘要机制只保存返回文本、排除推理与工具调用 [S30] | 摘要请求不提供真实工具（最好也设置无工具/禁用 tool choice 的服务端参数）；提示词禁止标记；输出校验与有限重试；降级摘要需明确标记为降级并保留原文；不要盲目把模型输出当摘要写入 |
| provider 溢出错误分类不准 / token 估算偏差 | 本仓库 `is_context_window_exceeded` 通过错误文本包含 “maximum context length” 等关键词加 HTTP 400/413 判定 [L7]；DSH 文档说明溢出分类由适配器维护、不同提供方措辞会变；DSH 维护者备注承认 4 字符/token 启发式会低估 CJK 与 JSON Schema [S30]；本仓库用 3 字符/token + provider usage anchor 缓解 [L2] | 在 provider 适配层把上下文溢出归一化为稳定错误码（保留原始错误文本），不要只在会话层做字符串猜测；针对实际用到的 provider 维护测试样本；用 provider 返回的 input_tokens 锚定估算并预留输出 max_tokens/headroom；对 CJK/JSON 场景校准 |

### 4.3 工程实践清单（综合上述证据）

1. `[建议]` **先外置、后摘要**：工具输出超过内联预算时，先写 spill 文件并返回定位 + head/tail 预览；达到压力阈值时先修剪/清除旧工具结果，若已解除压力就不调用摘要模型 [S30][S31]。
2. `[建议]` **保留头尾与元数据**：文本输出默认 head+tail，省略中段；保留退出码、stderr、错误、文件路径、工具调用 id；对长失败输出偏尾部 [S31][S7]。
3. `[建议]` **最近的完整、久远的精简**：最近 N 轮或 token 预算内保持完整；更早工具结果才修剪/清除；不要拆散 AI/Tool 配对 [S17][S18][S26]。
4. `[建议]` **摘要模板化、可验证**：固定章节（目标/文件与代码/错误与修复/未完成/当前工作/下一步/关键约束），显式要求精确路径、命令、错误字符串、标识符、数值与签名；合并旧摘要并丢弃过期事实；校验摘要确实缩小上下文 [S30]。
5. `[建议]` **失败不伪造、溢出可恢复**：摘要请求自身超限时切中段/缩小范围重试；不可重试错误直接暴露；恢复重试有次数上限；只有替换成功后才重试原请求 [S24][S30]。
6. `[建议]` **外部记忆与可回读**：原文/日志/笔记有稳定路径和检索工具；会话日志保留原始事件，模型可从摘要/修剪通知跳转到原文；不要只保留 JSONL 而模型无法读取 [S31][S5][S3]。
7. `[建议]` **用子代理隔离高噪声操作**：把大范围搜索、日志分析、测试输出放到子代理；父会话只收最终摘要与必要元数据；fork 仅用于确实需要继承完整历史和缓存的并行尝试 [S12]。
8. `[建议]` **把稳定规则从对话移出**：项目规则、长期约束放系统/工作区规则文件，每轮重新注入；摘要只承担任务状态，不承担永久规则 [S6][S14]。
9. `[建议]` **缓存与压缩协同**：优先在自然任务边界压缩，批量清理并设最小回收量，避免每步重写前缀；摘要请求复用系统提示/工具/热历史前缀；监控缓存命中与重建 [S10][S30][S1]。
10. `[建议]` **评测与回滚**：用真实任务回放或专门评测集比较“无压缩 / 仅修剪 / 修剪+摘要 / 修剪+摘要+spill+重读”，观察任务成功率、工具错误、精确标识符保留、平均/峰值 token、压缩失败与溢出重试、缓存命中；保留开关和旧路径以便回滚 [S4][S40][S41]。

### 4.4 未找到一手来源 / 明确的不确定项

- 未找到独立、可复现、同条件的评测，能证明 Claude Code、OpenAI Agents SDK、LangChain、DSH 或本仓库的 compaction/修剪策略在通用编码任务上“无损”或彼此优劣；现有官方数字多为厂商内部评测或特定基准（见 §4.1）。
- 在本次检索到的 OpenAI Compaction 指南中未找到 `context_management.compact_threshold` 的默认值和允许范围；实现前应核对最新 API 参考或实测。
- 未找到 LlamaIndex 关于通用工具输出截断/spill 的一手文档；LlamaIndex 的一手文档重点在 Memory 的 token 预算、短期比例与 memory block 截断/长期事实摘要 [S28][S29]。
- 未在 Claude Code 官方文档中找到名为 “microcompact” 的稳定公开 API/默认值；能找到的公开机制是 auto-compaction、context editing（工具结果清除）及会话文档中提到的 tool-result clearing。若指内部实现细节，需要特定版本源码或官方说明，不能从公开文档推断具体策略。
- OpenHands 指南中的“最高约 2x/turn 成本降低、等价或更好表现”来自其官方指南引用的厂商博客，本次未独立复核任务集、模型与统计口径 [S34]。

---

## 5. 针对本仓库 Agent 插件的建议清单（按投入/收益排序）

### 5.1 现状盘点（基于当前工作树源码，截至 #1143）

- `[事实]` 自动压缩：默认按 `min(0.8W, W − output_reserve − headroom)` 推导阈值、近期保留为可用窗口 16%，可配置；压缩前先按最近消息向前修剪超大工具结果（默认 8,192 字符→头 4,096+尾 1,024）并支持最小回收量缓存闸门；提供方上下文溢出归一化为 `ModelError::ContextWindowExceeded` 并按配置重试；摘要模板为固定七章节，写入前校验缩小与最小回收量，失败按配置重试并降级确定性摘要；首次摘要请求精确回放稳定系统前缀、已有摘要、活跃状态与待摘要旧消息原文，再把摘要指令作为新后缀（对齐 DSH 的待摘要历史热前缀复用），超安全上限或重试/溢出时回退有界截断；`/compact`、`/clear` 与回滚开关可用 [L1][L2][L7]。
- `[事实]` 预览质量闸门：spill/修剪/子代理预览带 never-worse 双门控（≤72% 字节、至少省 500B、估算 token 严格下降否则保留原文）、错误输出翻倍阈值、省略区日志错误行 ±1 上下文与表格采样行（带原始行号）保留；状态汇总 `context_savings`；跨轮重复大工具结果在 `context_dedupe_ttl_secs` 窗口内替换为引用原 spill 的 stub（逐字节校验，仅内存记录）。
- `[事实]` spill 与原文回读：会话级 spill 目录（单文件 16MiB、每会话 64 文件/64MiB、写前清理最旧文件）；工具结果/修剪原文/`exec` 超限/子代理大输出可落盘并在预览中给路径与 `read_file`/`grep`（或 `byte_offset/byte_limit`）读取提示；spill 失败保留内联/原文；`read_file` 流式逐行分页并带 `total_lines/has_more/next_offset`，`grep` 支持模式与分页，`glob` 支持分页 [L3][L4][L7]。
- `[事实]` 子代理：独立上下文，成功载荷只回传有界 `output`（>8000 字符写父会话 spill 并给路径）、`session_id`、`workspace`、`access`、`usage`、`status` 与极简统计；Debug `events` 不再回传，完整事件留在子会话；失败传播与 Error 记录保留 [L5][L8]。
- `[事实]` 技能与会话笔记：`Skill`/`/skill:` 正文受 `skill_max_chars` 限制，重复 `Skill` 返回已加载提示；压缩后活跃技能按 `skill_reload_budget_chars` 重挂；`session_note` 工具维护会话级笔记并隐藏注入路径，可被 `read_file` 只读访问 [L6]。
- `[事实]` 活跃状态与审计：压缩时确定性提取最近文件/目录、活跃技能、运行中后台任务、会话笔记路径与最近用户约束为 `active_state` 随 Summary 持久化；修剪/spill/溢出恢复/摘要重试与降级/活跃状态重挂产生 `ContextMaintenance` 事件与持久化记录，状态接口返回上下文策略与缓存计量，UI 展示维护与命中率。
- `[事实]` 宿主工具：默认通过 `host_tools_search`/`host_tools_describe`/`host_tools_call` 按需检索，并支持会话级激活（上限 8 个）与 resident 工具上限 16 个 [L1][L2]。

### 5.2 建议清单（先做高收益、低投入）

> 落地状态（2026-12-21）：下表 1–10 项已分别由 #1139（预算/溢出归一化/缓存计量）、#1140（spill/分页/回读）、#1141（摘要/活跃状态/技能/笔记）、#1142（子代理瘦身）、#1143（审计 UI/评测/回滚开关）实现；真实任务成功率的 A/B 仍建议在后续长任务中持续采样，本表保留为设计依据与验收清单。

| 排序 | 建议 | 投入 | 收益 | 落地要点与依据 |
|---:|---|---|---|---|
| 1 | **瘦身子代理返回负载** | 小 | 高 | 父会话默认只收 `output`、`session_id`、`workspace`、`usage` 与极简事件统计；删除/大幅裁剪 `events` 的 Debug 文本；完整记录留在子会话日志，可在需要时通过会话查看入口读取。对 `output` 也加合理上限并在超限时给记录路径。依据：Claude Code/Anthropic 子代理只回传摘要 [S12][S5]；当前 `events` 会重复父上下文 [L5]。 |
| 2 | **修剪与 spill 绑定，给模型原文入口** | 小-中 | 高 | 当 `exec`/MCP/宿主/子代理工具输出或 prune 超过阈值时，将全文写入按会话隔离的 spill 文件，替换文本中带“省略多少 + 文件路径 + 用 read_file/grep 查询”的提示；`read_file` 结果本身不要再次 spill（避免循环）；spill 失败保留内联结果。保留当前原始日志与 `ToolResultPruned` 重放机制，同时让模型能按路径读回。依据：Claude Code Bash spill 路径 + DSH spill-policy 的“原文定位/检索指引”、pruner 的“原文留在日志” [S7][S31][S33]。 |
| 3 | **摘要结构化 + 收缩校验** | 小 | 高 | 在 `SUMMARY_INSTRUCTION` 中采用固定章节（目标/关键概念/文件与代码/错误与修复/未完成/当前工作/下一步关键约束），明确要求精确路径、命令、错误字符串、标识符、版本号、数值与签名；要求合并旧摘要并丢弃过时事实；写入检查点前验证摘要后估算 token 明显小于摘要前（至少严格小于，最好设最小降幅）；不满足则重试/放弃并保留旧摘要，不写日志、不替换历史。依据：DSH 结构与“不缩小即拒绝” [S30]；当前只计算未校验 [L1]。 |
| 4 | **给工具输出加真正的边界与分页** | 中 | 高 | ① `read_file` 改为流式/按需读取，返回 `start_line`、`end_line`、`total_lines`、`has_more`、`next_offset`，单页默认上限降到约 32 KB 或按 token 预算，保留 `offset`/`limit` 且超限明确指路；② `exec` 内联默认降到约 30–50 KB，采用 head+tail（失败时偏 tail）并写 spill，保留退出码与 stderr；后台 job 同样有界并给路径；③ `grep` 默认/支持 `files_with_matches`、`count`、`content` 模式，加 `offset` 分页与“结果已截断，请缩小 pattern/范围”提示，并可将完整匹配写 spill；④ `glob` 加 `offset`/total 与截断提示。依据：Claude Code 的 ~30k 字符内联 + spill + Read/Grep 模式与分页、DSH ItemRetainer/TextRetainer [S7][S32]。 |
| 5 | **溢出分类与摘要失败恢复加固** | 小 | 中 | 在 provider 适配层把上下文溢出归一化为明确错误码（保留原始错误），减少 `error.rs` 纯关键词猜测的漏判；对摘要请求自身发生溢出时，切掉待摘要历史中段/缩小范围重试一次；对不可重试错误直接暴露并保留现状态。当前普通请求的溢出重试 1 次已实现，此处补齐摘要请求与分类健壮性。依据：LangChain 摘要中段裁剪重试、DSH adapter 归一化、当前代码摘要请求错误即停 [S24][S30][L1][L7]。 |
| 6 | **压缩后重新注入活跃任务状态** | 中 | 高 | 压缩后除摘要外，重新挂载：① 最近讨论/修改的最多 5 个文件路径（不自动重读正文）；② 活跃技能正文或引用（如每技能前 5,000 token、总 25,000 token，最旧先丢），或至少注入路径与关键约束；③ 仍在运行的后台任务/subagent 提示；④ 当前审批/模式/工作区约束（现有系统上下文已覆盖部分）。用结构化状态记录而非依赖摘要“记得”。依据：Claude Code 的压缩后重载与技能重挂预算 [S6][S11]。 |
| 7 | **技能正文预算与渐进披露** | 小-中 | 中 | `Skill` 工具返回正文时设上限（例如 20k 字符或按 token），超限保留开头并给完整技能文件/资源路径（当前技能已有资源根与按需读取机制）；提示技能作者把关键指令放前面；重复调用同一技能时可注明“已加载”而不重复注入。依据：Claude Code 技能描述常驻、正文按需且压缩后按预算重挂 [S6][S11]；当前技能正文无上限 [L6]。 |
| 8 | **缓存感知的压缩节奏与摘要前缀复用** | 中 | 中 | 若 provider 支持 prompt cache：压缩尽量在自然边界/压力阈值触发（当前已如此），避免每一步改写前缀；清除工具结果时批量处理并设最小回收量；摘要请求尽量复用当前系统提示、工具定义与待摘要历史的前缀，而不是只发一个孤立摘要指令，从而复用热前缀缓存；记录 cache read/write 与压缩导致的重建。若 provider 不支持缓存，保持正确性优先。依据：Claude Code 与 DSH 的摘要热前缀复用设计 [S10][S30]。 |
| 9 | **轻量外部笔记/记忆约定** | 中 | 中 | 为长任务提供会话级笔记文件（如工作区 `.agent/notes.md` 或数据目录可读路径），由模型用现有 `read_file`/`write_file`/`edit_file` 按需维护与读取；只提供路径和简短使用提示，不把整文件自动注入上下文；在摘要中保留该路径。依据：Anthropic structured note-taking 与 memory tool [S3][S5]；Claude Code auto memory [S6]。 |
| 10 | **压缩/修剪评测与回滚闸门** | 中-大 | 中-高 | 在现有本地 OpenAI SSE mock 和 `context.rs` 测试基础上增加回放评测：用真实长任务 transcript（含大工具输出、路径/标识符、工具配对、CJK/JSON）比较无压缩/仅修剪/修剪+摘要/spill+重读；指标包括任务成功、工具错误、关键标识符保留、峰值/平均 token、摘要失败/溢出重试次数、连续压缩次数、缓存命中。为压缩阈值、prune 阈值、保留比例提供配置开关与回滚默认值。依据：官方评测只覆盖各自任务，必须验证自身场景；ACON/Squeez 也显示压缩方法存在任务与实现差异 [S4][S40][S41]。 |

### 5.3 排序理由与“不建议”

- `【推断】` 第 1、2 项先做，是因为当前代码已有日志/修剪基础设施，补齐“回传瘦身”和“原文可读回”的改动面小、对上下文压力的直接收益高；第 3、5 项是防“压缩后更糟/卡死”的正确性闸门；第 4 项改动面最大但长期收益高；第 6–9 项提升长任务连续性与缓存经济性；第 10 项用于证明前 9 项没有伤害任务效果。
- `【建议】` 不建议用“频繁把最近消息也压成摘要”来代替工具输出修剪；近期完整消息与 AI/Tool 配对是任务正确性的核心，Claude Code、OpenAI、LangChain、DSH 都把近期窗口/配对保护作为默认设计 [S17][S24][S30]。
- `【建议】` 不建议摘要失败时总是生成确定性降级摘要并静默继续。当前工具标记降级有兜底价值，但应显式记录“降级摘要”并在 UI/日志可见；认证、参数非法、摘要请求自身溢出等错误需要可恢复/可回滚的路径，而不是用更差摘要固化历史 [S24][S30][L1]。
- `【建议】` 不建议把 `exec` 的 1 MiB 内联上限仅靠压缩阶段兜底：模型请求前虽会触发修剪，但工具结果在存储、估算和摘要输入中仍然是 1 MiB 级负载；从工具边界就应实现“统一上限 + spill + head/tail” [L4][L1]。
- `【建议】` 不建议把“系统提示/工具定义”纳入自动摘要：系统提示与工具定义在 DSH 中被明确排除在可遮蔽范围之外并逐字回放；压缩应只处理历史对话范围 [S30]。

---

## 6. 参考来源（标题 + URL）

### Anthropic / Claude Code / Claude Agent SDK

- [S1] Context editing — <https://platform.claude.com/docs/en/build-with-claude/context-editing>
- [S2] Compaction at a token threshold — <https://platform.claude.com/docs/en/build-with-claude/compaction-threshold>
- [S3] Memory tool — <https://platform.claude.com/docs/en/agents-and-tools/tool-use/memory-tool>
- [S4] Managing context on the Claude Developer Platform — <https://claude.com/resources/articles/context-management>
- [S5] Effective context engineering for AI agents — <https://www.anthropic.com/research/effective-context-engineering-for-ai-agents>
- [S6] Explore the context window — <https://code.claude.com/docs/en/context-window>
- [S7] Tools reference — <https://code.claude.com/docs/en/tools-reference>
- [S8] How Claude Code works — <https://code.claude.com/docs/en/how-claude-code-works>
- [S9] Model configuration — <https://code.claude.com/docs/en/model-config>
- [S10] Prompt caching — <https://code.claude.com/docs/en/prompt-caching>
- [S11] Extend Claude with skills — <https://code.claude.com/docs/en/skills>
- [S12] Create custom subagents — <https://code.claude.com/docs/en/sub-agents>
- [S13] Troubleshooting — <https://code.claude.com/docs/en/troubleshooting>
- [S14] How the agent loop works（Claude Agent SDK）— <https://code.claude.com/docs/en/agent-sdk/agent-loop>
- [S15] Work with sessions（Claude Agent SDK）— <https://code.claude.com/docs/en/agent-sdk/sessions>
- [S16] Manage costs effectively — <https://code.claude.com/docs/en/costs>

### OpenAI

- [S17] Sessions（OpenAI Agents SDK）— <https://openai.github.io/openai-agents-python/sessions/>
- [S18] Tool Output Trimmer（OpenAI Agents SDK）— <https://openai.github.io/openai-agents-python/ref/extensions/tool_output_trimmer/>
- [S19] OpenAI Responses Compaction Session（OpenAI Agents SDK 参考）— <https://openai.github.io/openai-agents-python/ref/memory/openai_responses_compaction_session/>
- [S20] Model settings（OpenAI Agents SDK 参考）— <https://openai.github.io/openai-agents-python/ref/model_settings/>
- [S21] Context management（OpenAI Agents SDK）— <https://openai.github.io/openai-agents-python/context/>
- [S22] Compaction（OpenAI API 指南）— <https://developers.openai.com/api/docs/guides/compaction>

### LangChain

- [S23] Prebuilt middleware（含 Summarization 与 Context editing）— <https://docs.langchain.com/oss/python/langchain/middleware/built-in>
- [S24] SummarizationMiddleware（API 参考）— <https://reference.langchain.com/python/langchain/agents/middleware/summarization/SummarizationMiddleware>
- [S25] ClearToolUsesEdit（API 参考）— <https://reference.langchain.com/python/langchain/agents/middleware/context_editing/ClearToolUsesEdit>
- [S26] trim_messages（API 参考）— <https://reference.langchain.com/python/langchain-core/messages/utils/trim_messages>
- [S27] Short-term memory（LangChain 文档）— <https://docs.langchain.com/oss/python/langchain/short-term-memory>

### LlamaIndex

- [S28] Memory（LlamaIndex 文档）— <https://developers.llamaindex.ai/python/framework/module_guides/deploying/agents/memory/>
- [S29] Memory（LlamaIndex API 参考）— <https://developers.llamaindex.ai/python/framework-api-reference/memory/memory/>

### DeepSeek Harness（DSH）

- [S30] @deepseek-ai/dsh-compaction-basic README.zh.md — <https://github.com/deepseek-ai/deepseek-harness/blob/fcc0ad462172522aaf5c93a7b2e01f6b9f0b0159/packages/compaction/compaction-basic/README.zh.md>
- [S31] @deepseek-ai/dsh-spill-policy README — <https://github.com/deepseek-ai/deepseek-harness/blob/008ae0c01e9bbf0dfc8ea4711d8833da6337ae68/packages/spill/spill-policy/README.md>
- [S32] @deepseek-ai/dsh-output-retention README.zh.md — <https://github.com/deepseek-ai/deepseek-harness/blob/477b4f420553e8a52c2fbccc464d7561b239c443/packages/util/output-retention/README.zh.md>
- [S33] @deepseek-ai/dsh-compaction-tool-result-pruner README.zh.md — <https://github.com/deepseek-ai/deepseek-harness/blob/4b399c39a6d1479cd84ca591b4d7c88e24d38a96/packages/compaction/compaction-tool-result-pruner/README.zh.md>

### 其他开源 Agent 框架

- [S34] Context Condenser（OpenHands SDK 指南）— <https://docs.openhands.dev/sdk/guides/context-condenser>
- [S35] Condenser（OpenHands SDK 架构）— <https://docs.openhands.dev/sdk/arch/condenser>
- [S36] History processor configuration（SWE-agent）— <https://swe-agent.com/latest/reference/history_processor_config/>
- [S37] Repository map（Aider）— <https://aider.chat/docs/repomap.html>

### 论文 / 技术报告

- [S38] Liu et al., Lost in the Middle: How Language Models Use Long Contexts（TACL 2023）— <https://arxiv.org/abs/2307.03172>
- [S39] Hong, Troynikov & Huber, Context Rot: How Increasing Input Tokens Impacts LLM Performance（Chroma Technical Report, 2025）— <https://www.trychroma.com/research/context-rot>
- [S40] Kang et al., ACON: Optimizing Context Compression for Long-horizon LLM Agents（ICML 2026）— <https://arxiv.org/abs/2510.00615>
- [S41] Kovács, Squeez: Task-Conditioned Tool-Output Pruning for Coding Agents（arXiv:2604.04979，预印本）— <https://arxiv.org/abs/2604.04979>

### 本仓库源码（只读观察，基线 `3721b61`）

- [L1] [session.rs](../../core/src/session.rs)（压缩、prune、溢出重试）
- [L2] [context.rs](../../core/src/context.rs)（窗口/阈值/保留预算、摘要提示、估算与系统上下文）
- [L3] [file.rs](../../core/src/tools/file.rs)（`read_file`/`grep`/`glob` 上限）
- [L4] [exec.rs](../../core/src/tools/exec.rs)（`exec` 输出上限与头部截断）
- [L5] [subagent.rs](../../core/src/tools/subagent.rs)（子代理返回 payload）
- [L6] [skills.rs](../../core/src/skills.rs)（技能目录与 Skill 工具）
- [L7] [error.rs](../../core/src/error.rs)（上下文溢出错误分类）
- [L8] [subagent.rs（核心 spawn）](../../core/src/subagent.rs)（子代理事件收集）
