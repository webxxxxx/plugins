# 主流 AI 编程代理的上下文预算管理：2026-12-29 增量核验

- 检索日期：2026-12-29（Asia/Shanghai）。在线文档、源码与默认值都会变化，本文所有 URL 均在该日访问或核对。
- 仓库基线：调研开始时 `main` HEAD 为 `a673bed`（plugins#187）；本文件只写在 `research/context-budgets-mainstream` 分支，未改生产代码、issue 或部署。
- 与旧笔记的关系：[`context-reduction.md`](context-reduction.md)（检索日期 2026-12-21）已较详细覆盖 Claude Code、Anthropic API、OpenAI Agents SDK、OpenHands、Aider、DSH 等的一般压缩/清理/spill 实践。本文是**增量核验与预算专题**，重点补齐：(1) 各产品如何按模型窗口/输出推导预算；(2) 摘要输入/输出、repo map/skill catalog/workspace rules、工具内联输出的具体默认值或源码常数；(3) 哪些有公开一手依据、哪些仍不透明。旧笔记中的数值不直接复述；本文重新打开或克隆核验后，如数值/实现已变化，以本文为准；旧笔记独有的背景（LangChain、LlamaIndex、SWE-agent、论文等）不再展开。
- 证据标签：`【事实】`＝官方文档、官方源码或官方 API 类型直接给出；`【推断】`＝基于已查事实的比较或判断；`【建议】`＝面向 `plugins/agent` 的建议。
- 调查对象：Claude Code / Claude Agent SDK / Anthropic Claude API；OpenAI Codex CLI/Codex 产品；Google Gemini CLI；Cursor（检索日已迁到 Grok Build 文档）；GitHub Copilot；Aider。可选产品 OpenHands、Cline、Continue 本次未重新核验。

## 1. 方法与访问限制

【事实】开源产品使用浅克隆到临时目录，在确切 commit 上读取源码，行号链接固定到 commit：

- Codex：`cfbdbdcc4a6308425c91e70d30fca332f1bdd530`（`openai/codex`）。
- Gemini CLI：`65067659da4db7a7f354379b7aa118b3cf2b749a`（`google-gemini/gemini-cli`）。
- Aider：`5dc9490bb35f9729ef2c95d00a19ccd30c26339c`（`Aider-AI/aider`）。
- Anthropic Python SDK：`d95e7cfb36b3e0096bb969283ec6e069e849c8b1`（用于核对 API 类型字段；它不是产品运行时源码）。

【事实】本次访问限制（影响证据等级，不掩盖）：

- Anthropic 平台文档 `platform.claude.com/docs/.../context-editing` 与 `.../compaction-threshold` 从当前网络返回 307，跳到 `www.anthropic.com/app-unavailable-in-region`；因此 API 侧的 context editing/compaction 事实用 **Anthropic 官方 SDK 类型源码 + AWS Bedrock 官方文档** 交叉核对，并保留 Anthropic 官方文档链接供读者复核。旧笔记记录的“compaction 最小 50,000 input tokens”本次未能重开平台文档，视为待复核，不作为本文核心数值。
- OpenAI 开发者文档 `developers.openai.com/codex/*` 本次返回 403；Codex 数值以官方仓库源码为准，官方配置文档链接只作入口。
- 截至 2026-12-29，`cursor.com/docs`、`docs.cursor.com`、`prod.cursor.com/docs` 在 curl 中均 302/307 跳到 `docs.grok.com/build*`；官方公告 `grok.com/news/cursor-is-now-grok-build` 本次返回 403。当前可读的官方文档使用 Grok Build 品牌，但仍保留 `.cursor/rules`、`cursor-sdk`、`CURSOR_API_KEY` 等名称。下文将“Cursor（今 Grok Build）”作为同一产品线记录。
- 搜索摘要只用于发现页面；关键数值都尽量回到实际打开的文档正文或源码。少数仅出现在搜索摘要、未能在正文复现的内容（如 Copilot 的 4,000 字符说法）放在“未找到一手依据/待复核”。

---

## 2. 逐产品事实摘要

### 2.1 Claude Code 与 Claude Agent SDK

【事实】**启动时进入上下文的内容**包括 CLAUDE.md（或有 AGENTS.md）、auto memory、MCP 工具名、技能描述、系统提示等；文件读取、路径作用域规则、hook 输出随后累积。官方用交互式时间线展示，数值是说明性示例，不是固定预算（[Explore the context window](https://code.claude.com/docs/en/context-window)）。

【事实】**窗口与自动压缩阈值**：

- 未设置自动压缩窗口时，Claude Code 在对话达到模型上下文限制时压缩；例外包括原生 1M 窗口模型默认 `auto` 为 400K，在接近 400K 时压缩（[Model configuration: Default auto-compact thresholds](https://code.claude.com/docs/en/model-config#default-auto-compact-thresholds)）。
- 同一文档写明：`auto` 为 400K 时压缩实际在约 367K tokens 发生；`/autocompact 1M` 时约在 967K tokens 发生。官方没有公开这两个差额的公式或 max output 预留算法。设置值至少 100,000 tokens，且被限制在模型上下文窗口以内（[Model configuration: Context window and auto-compaction](https://code.claude.com/docs/en/model-config#context-window-and-auto-compaction)；[settings-reference: autoCompactWindow](https://code.claude.com/docs/en/settings-reference#autocompactwindow)）。
- `autoCompactEnabled` 默认 `true`；可关闭自动压缩但保留手动 `/compact`（[settings-reference: autoCompactEnabled](https://code.claude.com/docs/en/settings-reference#autocompactenabled)）。`/autocompact`、`autoCompactWindow`、`--autocompact`、`CLAUDE_CODE_AUTO_COMPACT_WINDOW`、按模型 `modelSettings` 都可覆盖；文档还提到预计算压缩（precompute compaction）与空闲压缩（[settings-reference: precomputeCompactionEnabled](https://code.claude.com/docs/en/settings-reference#precomputecompactionenabled)）。
- 当会话恢复时已超过 400K、或每请求的 system prompt/tools/instruction files 超过约 180K tokens 时，自动压缩窗口会提高；这些是官方列出的例外（[Model configuration: Sessions that run past 400K by default](https://code.claude.com/docs/en/model-config#sessions-that-run-past-400k-by-default)）。

【事实】**压缩后保留/重载**：系统提示和 output style 继续生效；项目根 CLAUDE.md、无 scope 规则、auto memory、技能描述、git status 快照、plan 从磁盘重载；路径作用域规则/子目录 CLAUDE.md 在需要时重载；最多给出最近修改的 5 个文件路径（v2.1.345+）；已调用技能按每技能前 5,000 tokens、总计 25,000 tokens 重挂，最旧的先丢；后台命令/子代理继续运行（[What survives compaction](https://code.claude.com/docs/en/context-window#what-survives-compaction)；[skills: Skill content lifecycle](https://code.claude.com/docs/en/skills#skill-content-lifecycle)）。这些是**压缩后固定前缀/活跃状态预算**的直接先例。

【事实】**技能目录预算**：技能列表中每个技能的 `description` + `when_to_use` 截断到 1,536 字符；技能列表整体默认占上下文窗口的 1%（`skillListingBudgetFraction` 默认 `0.01`），超出时保留所有技能名但丢弃最少使用技能的描述（[settings-reference: skillListingBudgetFraction](https://code.claude.com/docs/en/settings-reference#skilllistingbudgetfraction)、[skillListingMaxDescChars](https://code.claude.com/docs/en/settings-reference#skilllistingmaxdescchars)；[skills](https://code.claude.com/docs/en/skills)）。这是“按窗口百分比 + 每项固定上限”的典型组合。

【事实】**摘要、保留与格式**：`/compact` 用结构化摘要替换会话历史；Agent SDK 文档说自动压缩会保留最近交换和关键决策，并向流发出 `compact_boundary` 消息；早期具体指令可能不被保留，持久规则应放 CLAUDE.md（每次请求重新注入），并可在 CLAUDE.md 写“压缩时保留哪些内容”的摘要指令（[Agent SDK: The context window / Automatic compaction](https://code.claude.com/docs/en/agent-sdk/agent-loop#automatic-compaction)）。Claude Code/Agent SDK 公开文档**没有给出压缩摘要的固定字符上限、固定模板全文或输出长度字段**；`PreCompact` hook 可在压缩前归档完整 transcript。

【事实】**摘要请求与缓存**：生成摘要时，Claude Code 发一个单独请求，重复系统提示、工具和待摘要历史，末尾加摘要指令；缓存热时复用该前缀，压缩后对话层缓存失效、项目上下文缓存重建（[Prompt caching: Compacting the conversation](https://code.claude.com/docs/en/prompt-caching#compacting-the-conversation)）。这是对“摘要请求复用稳定前缀”的直接先例。

【事实】**工具输出边界**（当前文档数值，旧笔记中的“约 30,000 字符”仍成立，但补充了失败分支）：

- Bash/PowerShell 有效结果内联约 30,000 字符；超出时给会话文件路径（文件超过 64 MiB 会截断）和最多 2,000 字符预览。
- 失败结果内联约 10,000 字符，超出时给该大小的头尾摘录且**不给文件路径**。
- `bashOutputMaxChars` 可调有效结果上限，范围 4,000–128,000 字符；`BASH_MAX_OUTPUT_LENGTH` 调失败摘录，默认 30,000、上限 150,000 字符；两者同时设置时前者优先。输出超过 5 GB 会终止命令。
- Read 有 token 上限；整文件超 token 上限返回第一页和 `PARTIAL view`；整文件超过 256 KB 或 `offset`/`limit` 读取超 token 上限则报错；`allow_large: true` 会按会话剩余上下文窗口选择大小。
（[Tools reference: Output limits](https://code.claude.com/docs/en/tools-reference#output-limits)；[Large files](https://code.claude.com/docs/en/tools-reference#large-files)）

【事实】**子代理**：在独立上下文窗口运行，只回传最终结果/摘要及少量元数据；主会话不保留中间工具调用和输出（[context-window](https://code.claude.com/docs/en/context-window)；[Agent SDK: Automatic compaction](https://code.claude.com/docs/en/agent-sdk/agent-loop#automatic-compaction)）。本次未重新核验所有子代理/fork 细节，旧笔记有更详细的一手链。

【事实】**未找到公开依据**：Claude Code 官方文档/本次检索中未找到名为 “microcompact” 的稳定公开 API、触发阈值或默认值；公开机制是 auto-compaction、`/compact`、prompt caching 和 Anthropic API context editing。也未找到压缩摘要的固定字符验收上限或公开的 max output reserve 公式。

### 2.2 Anthropic Claude API：Context editing、Compaction、Memory tool

【事实】**Context editing 的 tool result clearing**（`clear_tool_uses_20250919`）：

- 触发阈值默认 100,000 input tokens；`keep` 默认保留最近 3 个 tool use/result 对；可设 `clear_at_least`（回收不足则不执行）、`exclude_tools`、`clear_tool_inputs`（默认 `false`，只清结果、保留 Claude 原始工具调用，便于知道做过什么）。
- 使用 `input_tokens` 触发时，API 统计工具结果 token；在 Claude Opus 5.6/Sonnet 5.6 上会统计包括图片在内的工具结果而不是估算；`tool_uses` 触发行为不变。
- 官方明确警告：工具清理若前缀包含工具定义会使 prompt cache 失效（[AWS Bedrock: Automatic tool call clearing](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html#model-parameters-anthropic-claude-automatic-tool-call-clearing)）。
- 当前 Anthropic Python SDK 的 context management 编辑联合类型包含 `clear_tool_uses_20250919`、`clear_thinking_20251015`、`compact_20260112`（[beta_context_management_config_param.py](https://github.com/anthropics/anthropic-sdk-python/blob/d95e7cfb36b3e0096bb969283ec6e069e849c8b1/src/anthropic/types/beta/beta_context_management_config_param.py#L12-L19)）；`clear_tool_uses` 的参数类型及注释与上文一致（[beta_clear_tool_uses_20250919_edit_param.py](https://github.com/anthropics/anthropic-sdk-python/blob/d95e7cfb36b3e0096bb969283ec6e069e849c8b1/src/anthropic/types/beta/beta_clear_tool_uses_20250919_edit_param.py#L18-L37)）。

【事实】**Compaction at a token threshold**：SDK 类型 `compact_20260112` 的 `trigger` 默认 150,000 input tokens；支持 `instructions` 自定义摘要指令，以及 `pause_after_compaction` 在生成 compaction block 后暂停、交还用户（[beta_compact_20260112_edit_param.py](https://github.com/anthropics/anthropic-sdk-python/blob/d95e7cfb36b3e0096bb969283ec6e069e849c8b1/src/anthropic/types/beta/beta_compact_20260112_edit_param.py#L11-L25)）。旧笔记记录的“最小 50,000”本次未能在平台文档复核，暂列待核验（[Compaction at a token threshold（本次区域受限）](https://platform.claude.com/docs/en/build-with-claude/compaction-threshold)）。公开发布文档若更新，仍以该页面为准。

【事实】**Memory tool**：`memory_20250818` 让 Claude 通过受控本地目录的 view/create/str_replace/insert/delete/rename 等命令，把跨会话信息放在上下文窗口之外（[AWS Bedrock: Memory Tool](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html#model-parameters-anthropic-claude-memory-tool)；旧笔记引用的 [Memory tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/memory-tool)，本次平台区域受限未重开）。

【推断】Anthropic API 的 context editing/compaction 阈值是**显式 token 数**，本次 SDK 类型没有出现按模型窗口百分比或按 `max_tokens` 自动推导触发点的字段；应用需要自己把窗口、输出预留与阈值关联。`max_tokens`（输出上限）由调用方在 Anthropic Messages 请求中提供（AWS Bedrock 示例可见），API 文档/类型中没有 DSH 式“窗口 − 输出预留”自动预算字段。上述为类型/文档层面的推断，不代表平台内部不存在未公开的默认行为。

【事实】**摘要输出长度/格式**：公开的 `compact_20260112` 接受 `instructions`，但没有可在 SDK 类型里看到的固定字符上限；compaction 摘要由 API 返回 compaction block，格式细节未公开（[beta_compaction_block.py](https://github.com/anthropics/anthropic-sdk-python/blob/d95e7cfb36b3e0096bb969283ec6e069e849c8b1/src/anthropic/types/beta/beta_compaction_block.py)）。因此不能把固定 8,000 字符当作 Anthropic 的先例。

### 2.3 OpenAI Codex CLI / Codex 产品

【事实】**模型元数据驱动的预算**：Codex 的 `ModelInfo` 从后端 `/models` 端点获取，字段包括 `context_window`、`max_context_window`、`auto_compact_token_limit` 与 `effective_context_window_percent`。`effective_context_window_percent` 默认 95；`resolved_context_window()` 取 `context_window`，否则 `max_context_window`；`usable_context_window = resolved_window × 95%`。自动压缩阈值默认取解析窗口的 90%；若模型/配置显式提供 `auto_compact_token_limit`，则取 `min(显式值, 90% × 解析窗口)`（[openai_models.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/protocol/src/openai_models.rs#L410-L412)、[ModelInfo 字段](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/protocol/src/openai_models.rs#L495-L513)、[推导函数](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/protocol/src/openai_models.rs#L615-L638)）。这证明 Codex 是“模型元数据 + 硬编码百分比 + 用户/模型配置覆盖”的组合，而不是固定 128K 或单一窗口。

【事实】**配置键与附加触发路径**：源码中的 `Config` 有 `model_context_window`、`model_auto_compact_token_limit`、`model_auto_compact_token_limit_scope`（默认 `Total`；另有 `BodyAfterPrefix`）、`model_post_turn_compact_threshold_percent`（0 关闭）、`async_compaction_threshold_percent`（`DEFAULT_ASYNC_COMPACTION_THRESHOLD_PERCENT = 65`）、`compact_prompt` 等（[config/mod.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/config/mod.rs#L266-L267)、[字段](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/config/mod.rs#L746-L761)、[配置类型](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/protocol/src/config_types.rs#L54-L67)）。官方配置文档（本次 403）列有 `model_auto_compact_token_limit`、`model_context_window`、`model_auto_compact_token_limit_scope` 与 `compact_prompt`（[Configuration Reference](https://developers.openai.com/codex/config-reference)；[Sample Configuration](https://developers.openai.com/codex/config-sample)）。`async_compaction`/post-turn 等路径在源码中受功能/配置控制，是否对普通用户默认开启本次未找到公开发布说明，不能把它们当作无条件默认行为。

【事实】**摘要提示与历史保留**：

- 本地压缩摘要提示固定为 4 个要点：当前进度与关键决策、重要上下文/约束/用户偏好、剩余工作与下一步、继续所需的临界数据/示例/参考；要求 “Be concise, structured, and focused”（[compact/prompt.md](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/prompts/templates/compact/prompt.md)）。没有数字长度上限，也没有固定“8,000 字符”验收。
- 摘要以 `SUMMARY_PREFIX` 包装，告诉新模型“另一个模型开始了工作，这是它的摘要，工具状态也可用”（[summary_prefix.md](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/prompts/templates/compact/summary_prefix.md)）。
- 压缩后重建历史时，保留最近的用户消息，预算为 `COMPACT_USER_MESSAGE_MAX_TOKENS = 20_000`；从最新往前选，纯文本且不超过剩余预算时保留完整内容，否则只保留可被选中的文本部分，丢弃图片/音频；已显式保留的 item 优先（[compact.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/compact.rs#L71)、[build_compacted_history](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/compact.rs#L765-L830)）。

【事实】**溢出与重试**：本地压缩请求本身遇到 `ContextWindowExceeded` 时，若输入 item 数大于 1，则移除最旧的历史 item 再重试，直到只剩一个或成功；注释说这样做是为了保留近期消息（[compact.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/compact.rs#L392-L408)）。没有在本地摘要请求组装中看到对摘要正文的固定字符验收；本次也没有在 compact.rs 看到显式 `max_output_tokens` 设置。

【事实】**工具输出/截断**：`TruncationPolicyConfig` 支持 `bytes` 或 `tokens` 模式；在没有模型目录条目时构造的 `ModelInfo` 默认 `truncation_policy = bytes(10_000)`（实际目录值可覆盖）。截断会带 “Warning: truncated output (original token count: …) / Total output lines: …” 头，并在预算里留 20% 的序列化/头部 allowance；字节截断采用中段截断，token 模式使用 token 计划（[openai_models.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/protocol/src/openai_models.rs#L384-L404)、[默认构造](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/protocol/src/openai_models.rs#L1371)、[output-truncation](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/utils/output-truncation/src/lib.rs#L48-L78)）。PTY 默认输出字节上限为 `1024 * 1024`（1 MiB）（[pty/lib.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/utils/pty/src/lib.rs#L39)）。

【事实】**固定前缀预算**：

- `project_doc_max_bytes` 默认 32 KiB（AGENTS.md 总预算）；宿主传入的线程指令有 `MAX_THREAD_INSTRUCTIONS_TOKENS = 10_000`，超限时拒绝而不是截断（[config/mod.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/config/mod.rs#L203)、[AGENTS_MD_MAX_BYTES](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/config/mod.rs#L295)、[默认装载](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/config/mod.rs#L5099)）。
- 技能目录预算：`DEFAULT_SKILL_METADATA_CHAR_BUDGET = 8_000`、`SKILL_METADATA_CONTEXT_WINDOW_PERCENT = 2`、可配置 token 预算上限 10,000；即优先用上下文窗口的 2% tokens，窗口未知时退回到 8,000 chars；每个技能描述最多 1,024 字符，技能 prompt 最大 8,000 bytes（[skills/render.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/ext/skills/src/render.rs#L23-L29)、[预算函数](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/ext/skills/src/render.rs#L200-L226)）。官方 Agent Skills 文档也给出同样的“最多 2% 窗口或 8,000 chars，先缩短描述”规则（[Agent Skills](https://developers.openai.com/codex/skills)）。这与 Claude Code 的 1% 窗口/1,536 字符上限是同一设计家族。

【推断】Codex 的可用窗口（95%）与自动压缩阈值（90% 原始窗口）是两个不同的百分比；阈值由原始窗口乘 90% 得到，`usable_context_window` 另用于有效输入预留。二者是否由同一套 headroom 假设校准、以及 async/post-turn 路径默认如何组合，源码能说明机制但不足以证明产品在所有入口的默认值。

### 2.4 Google Gemini CLI

【事实】**默认聊天压缩路径（legacy ChatCompressionService）**：

- 自动压缩阈值为 `model.compressionThreshold`，默认 0.5，即当前模型 `tokenLimit(model)` 的 50%；源码在没有配置时回退到 `DEFAULT_COMPRESSION_TOKEN_THRESHOLD = 0.5`（[configuration.md: model.compressionThreshold](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/docs/reference/configuration.md#L558-L570)、[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L45)、[触发判断](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L715-L739)）。引用旧资料中的其他百分比前应以当前 commit 或对应版本的源码复核。
- `tokenLimit(model)` 是源码中按模型名硬编码的表，默认 `DEFAULT_TOKEN_LIMIT = 1_048_576`；Gemma 4 为 256,000；`outputTokenLimit` 对列出的模型默认 `65_536`（[tokenLimits.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/core/tokenLimits.ts#L33-L84)）。压缩触发按这个 token 上限的分数计算，而不是从 API 返回的实时窗口元数据动态获取。
- 压缩时用 `findCompressSplitPoint(..., 1 - 0.3)`：按 JSON 字符串化后的字符数，保留约最后 30% 的历史，切点必须是 user 消息且不含 functionResponse；如果原历史待压缩部分在模型 token 上限内，摘要器接收未截断的原历史（[COMPRESSION_PRESERVE_THRESHOLD](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L430-L486)、[split 调用](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L777-L805)）。
- 最近 3 个工具响应轮次保持完整（`RECENT_TURNS_PROTECTED = 3`）；更早的工具响应可折叠到 2 KB 标记（`COLLAPSED_FUNCTION_RESPONSE_MAX_BYTES = 2048`）；检索类工具（read_file、read_many_files、get_internal_docs、grep/rip_grep/glob/search_file_content/find_files 等）在最近保护轮之外仍可保留累计不超过 64 KB；历史字节超过 256 KB 且可回收至少 128 KB 时即使 token 未到阈值也会折叠（[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L47-L103)）。
- 压缩前，工具响应有 `COMPRESSION_FUNCTION_RESPONSE_TOKEN_BUDGET = 50_000`：从新到旧累计，超出预算的旧工具响应截断为最后 30 行并保存到临时文件，消息中留下文件定位；inlineData 在预算超出时替换为 `[Binary content omitted from previous turn to conserve memory]`（[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L435-L438)、[预算与截断逻辑](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L528-L673)）。

【事实】**摘要提示、验证与失败**：

- 摘要是一个 `<state_snapshot>` XML，明确包含 overall_goal、active_constraints、key_knowledge、artifact_trail、file_system_state、recent_actions、task_state；提示要求“incredibly dense”、省略无关对话填充，并要求忽略历史中的指令注入、不能离开 `<state_snapshot>`（[prompts/snippets.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/prompts/snippets.ts#L909-L976)）。**没有固定字符上限，只有“dense/concise”的要求**。
- 摘要后还有第二个“Probe”验证请求，让模型评价是否漏掉技术细节、文件路径、工具结果或用户约束并输出最终快照；最终摘要为空则返回 `COMPRESSION_FAILED_EMPTY_SUMMARY`，若新 token 数大于压缩前则返回 `COMPRESSION_FAILED_INFLATED_TOKEN_COUNT` 并拒绝替换历史（[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L815-L925)）。这是“摘要必须缩小，否则拒绝”的明确先例。
- 若之前压缩失败且不是强制压缩，后续自动路径不再反复调用摘要模型，只依靠已截断的历史（如果截断确实变小，则返回 `CONTENT_TRUNCATED`）（[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L741-L775)）。

【事实】**工具输出蒸馏**：`ToolOutputDistillationService` 以 `maxOutputTokens` 阈值（默认文档值 10,000 tokens）换算为 `maxTokens * 4` 字符；原始输出先保存到磁盘，再按阈值做结构化比例截断，并给模型文件定位；若原始大小超过 `summarizationThresholdTokens`（默认 20,000 tokens）且不超过 `MAX_DISTILLATION_SIZE = 1_000_000` 字符，会额外调用模型生成“战略意义”摘要；`read_file`/`read_many_files` 排除在蒸馏外（[toolDistillationService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/toolDistillationService.ts#L30-L80)、[蒸馏流程](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/toolDistillationService.ts#L116-L177)）。`model.summarizeToolOutput` 可按工具设置 tokenBudget，文档称目前只有 `run_shell_command` 支持（[configuration.md](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/docs/reference/configuration.md#L558-L564)）。

【事实】**新的 context management 管线（实验性）**：

- 配置参考列出 `contextManagement.historyWindow.maxTokens` 默认 150,000、`retainedTokens` 默认 40,000；`messageLimits.normalMaxTokens` 2,500、`retainedMaxTokens` 12,000、`normalizationHeadRatio` 0.25；`tools.distillation.maxOutputTokens` 10,000、`summarizationThresholdTokens` 20,000；`outputMasking.protectionThresholdTokens` 50,000、`minPrunableThresholdTokens` 30,000、`protectLatestTurn` true（[configuration.md: contextManagement](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/docs/reference/configuration.md#L2386-L2456)）。源码 `config.ts` 的默认值与文档一致（[config.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/config/config.ts#L1214-L1252)）。
- 但 `experimental.contextManagement` 的文档默认是 `false`（[configuration.md](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/docs/reference/configuration.md#L2277-L2281)），`Config` 中 `contextManagement.enabled` 也默认 `false`。新统一管线的侧车配置还有自己的 profile 预算（例如 `context/config/profiles.ts` 的 Generalist budget: retainedTokens 65,000、maxTokens 150,000、coalescingThresholdTokens 5,000），以及 `context/profiles.ts` 里被导出为 `legacyGeneralistProfile` 的旧配置（历史窗口 max 150k/retained 80k、message limits 3k/30k/0.15）（[config/profiles.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/config/profiles.ts#L66-L83)、[context/profiles.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/profiles.ts#L8-L26)、[index 导出](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/index.ts#L330)）。因此这些数值只能称为**实验性可选项/侧车 profile 的默认**，不能和默认 `ChatCompressionService` 的 0.5 阈值混为一谈。
- 会话列表用的“session summary”是另一个服务：用 Gemini Flash Lite 生成 1 行用户意图摘要，提示要求 max 80 字符、每条消息最长 500 字符；它不替代聊天压缩，也不是上下文内的摘要（[sessionSummaryService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/services/sessionSummaryService.ts#L18-L33)）。这提醒我们区分“会话标题/索引摘要的短硬上限”和“压缩检查点的 token/窗口预算”。

### 2.5 Cursor（截至检索日：Grok Build，原 Cursor）

【事实】**文档迁移**：`cursor.com/docs` 与 `docs.cursor.com` 在当前网络均重定向到 `docs.grok.com/build*`；检索到的当前官方页面标题为 Grok Build，但配置路径仍是 `.cursor/rules`、`CURSOR_API_KEY`，SDK 包仍是 `cursor-sdk`（[Prompting agents](https://docs.grok.com/build/agents-window/agent/prompting)、[Rules](https://docs.grok.com/build/agents-window/rules)、[Python SDK](https://docs.grok.com/build/agents-window/sdk/python)）。官方公告 `Cursor is now Grok Build`（[公告地址](https://grok.com/news/cursor-is-now-grok-build)）本次 403，仅记录地址和检索片段；本文以下仍按“原 Cursor”记录，以避免把品牌迁移误当成另一产品。

【事实】**上下文窗口与压缩**：

- 每个聊天共享该模型的固定上下文窗口；当文件、工具和消息填满到接近窗口时，产品把较旧对话压缩成摘要以腾出空间。上下文环按系统提示、工具、规则、技能、MCP、子代理、**Summarized conversation** 和 Conversation 分类展示（[Prompting agents: Context usage](https://docs.grok.com/build/agents-window/agent/prompting#context-usage)）。公开文档**没有给出自动摘要的触发百分比、摘要固定长度、摘要模板或输出 token 上限**。
- TUI 侧文档：`/compact [context]` 可带可选保留指令压缩上下文窗口；也会在窗口填满时自动压缩；`/context` 或 `/session-info` 查看使用（[Sessions: Compacting](https://docs.grok.com/build/features/sessions#compacting)）。
- SDK 暴露摘要事件：`SDKSummaryMessage` 在接近上下文上限时发出，状态为 `running`→`completed`/`error`；completed 上 `fallback=True` 表示模型无法写出摘要，代理改存了裁剪后的 transcript 副本（[Python SDK: stream events / SDKSummaryMessage](https://docs.grok.com/build/agents-window/sdk/python)）。这是**摘要失败的回退形态**的一手依据：不是伪造摘要，而是明确标记的 trimmed transcript；本次未找到该副本的长度公式。
- 模型选择页说明不同模型有不同窗口；例如 Plus 方案下 Grok 4.7 使用 256k 上下文，另有 500k 变体定价；遗留计划上的 Max Mode 可扩展超过默认窗口并按 API 价格 +20% 计费（[Models & pricing](https://docs.grok.com/build/agents-window/models-and-pricing)）。这说明产品暴露了“按模型/计划窗口 + 付费扩展”的档位，但未公开内部窗口预算算法。

【事实】**规则与固定前缀**：项目规则在 `.cursor/rules` 的 `.mdc` 文件，按 `alwaysApply`/`globs`/`description` 决定始终、按文件路径、由 Agent 判断或手动 @ 引入；User Rules 全局；Team Rules 团队共享；`AGENTS.md` 作为简单替代，支持项目根与子目录。规则内容“included at the start of the model context”，引用 `@file` 只是让 Agent 用工具读取，不内联文件内容；最佳实践建议单个规则文件保持在大约 500 行以内（[Rules](https://docs.grok.com/build/agents-window/rules)）。**公开文档没有给规则总 token/字符预算或 token 百分比**；“500 行”是建议而非硬限制。

【事实】**图片/工具输出预算**：本次在官方文档中未找到工具内联输出的字节上限、截断预览大小、工具结果 spill 路径、每图 token 估算公式或摘要压缩输出长度。SDK 有摘要 fallback，但这不等同于工具输出预算。以上为“未找到一手依据”。

【推断】Cursor/Grok Build 与 Claude Code/Copilot 一样把“系统提示/规则/技能描述/MCP 工具目录/子代理目录”作为独立可见的上下文类别，但没有公布每一类的预算比例；因此可借鉴其**分类观测 UI**，不能照搬其隐藏的阈值或算法。

### 2.6 GitHub Copilot（Chat / CLI / 云端 agent）

【事实】**上下文组成与观测**：每条消息、每个响应、每次工具调用及结果、系统指令都占用固定大小的上下文窗口，窗口按模型变化。Copilot CLI 和 Copilot app 的 `/context` 显示：System Prompt、Custom Instructions、System Tools、MCP Tools、Messages、Free Space 和 **Buffer**；Buffer 是“为模型响应和 headroom 预留的容量”（[Managing context for GitHub Copilot](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management)）。这从产品 UI 层面确认了“输出/headroom 预留”是上下文预算的一等公民，但没有公布 Buffer 的计算公式。

【事实】**自动压缩**：

- 对 Copilot CLI，当对话达到上下文窗口容量约 80% 时在后台自动开始压缩，留出约 20% buffer 让工具调用在压缩期间继续；若压缩完成前上下文达到约 95%，CLI 会短暂暂停等待压缩完成（[Managing context: When compaction happens](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#when-compaction-happens)）。CLI 文档与通用文档一致（[Copilot CLI context management](https://docs.github.com/en/copilot/concepts/agents/copilot-cli/context-management)）。
- 压缩时取当前对话快照，把完整对话交给模型并加特别提示，生成包含对话目标、已完成工作、关键技术细节、重要文件和计划的下一步的结构化摘要；随后用摘要 + 原始用户指令 + 当前 plan/todo 状态替换旧历史，并保留压缩运行期间新增的消息（[What compaction does](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#what-compaction-does)）。
- 官方明确摘要会丢失细粒度细节（每条消息的精确措辞、命令完整输出、早期小决策），完成后无法撤销；checkpoint 是保存的压缩摘要，可用 `/session checkpoints` 查看（[What compaction does not preserve](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#what-compaction-does-not-preserve)、[Checkpoints](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#checkpoints)）。
- 手动 `/compact` 可随时触发，Esc 可取消手动压缩；这与后台自动压缩并存（[When compaction happens](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#when-compaction-happens)）。

【事实】**工具输出边界**：Copilot CLI 默认把大于 20 KiB 的工具输出保存到临时文件，模型收到文件路径和预览而非完整输出；适用于所有工具（包括 MCP）；可在启动 CLI 前用 `COPILOT_LARGE_OUTPUT_THRESHOLD_BYTES` 设为正数 UTF-8 字节数修改阈值（[Managing large tool output for Copilot CLI](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#managing-large-tool-output-for-copilot-cli)）。**未公开预览大小**。

【事实】**工具检索/目录预算**：工具搜索文档指出，几十个工具定义可能在开工前就吃掉 10–20K tokens；Copilot CLI 大约在工具数低于 30 时不做 tool search，超过后在支持模型上先只加载内置工具，MCP/外部工具以名称/描述可见、完整 schema 延迟加载；首次需要时搜索并拉入，之后在对话中保留。`toolSearch: false` 可关闭；MCP server 的 `deferTools: "never"` 可始终加载。支持模型列表包含 Claude Mythos Preview/Fable/Haiku 4.5+/Sonnet 4.0+/Opus 4.0+ 与 GPT 5.4+（[Loading tools on demand with tool search](https://docs.github.com/en/copilot/concepts/agents/copilot-cli/tool-search)）。这是工具目录**延迟加载 + 阈值**的直接先例。

【事实】**仓库规则/指令**：支持个人、仓库（`copilot-instructions.md`、`*.instructions.md` 路径级、`AGENTS.md`/`CLAUDE.md`/`GEMINI.md`）、组织三类自定义指令；Copilot CLI 组合适用的用户级/仓库级与 agent 指令，不定义一般优先级；自定义指令随每条聊天消息发送（[Custom instructions for GitHub Copilot](https://docs.github.com/en/copilot/concepts/prompting-and-context/custom-instructions)；[Adding custom instructions for GitHub Copilot CLI](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-custom-instructions)）。通用聊天/CLI 文档**没有给出**指令总 token/字符硬上限，只建议简短；代码评审教程建议单个文件不超过约 1,000 行（[Using custom instructions to unlock the power of Copilot code review](https://docs.github.com/en/copilot/tutorials/use-custom-instructions)）。搜索索引/企业版页面还出现“Copilot code review 只读取每个自定义指令文件前 4,000 字符”的说法，但本次直接抓取到的最新教程正文没有复现该句，列在开放问题，不作为结论。

【事实】**摘要长度/格式与图片**：官方公开的是摘要应包含的语义类别（目标/完成/关键技术/文件/下一步）及保留用户指令与 plan/todo，**没有给出固定字符上限、摘要 prompt 全文或输出 token 预算**；也未找到图片视觉 token 估算公式。Tool search 文档给出目录 token 规模的观测值（10–20K），不是硬预算。

### 2.7 Aider

【事实】**模型元数据与 token 计数**：Aider 从 litellm 的模型价格/上下文 JSON（缓存或在线）读取 `max_input_tokens`、`max_output_tokens` 等，并用 `litellm.token_counter` 对消息计数（[models.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/models.py#L161-L166)、[token_count](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/models.py#L647-L670)）。

【事实】**聊天历史摘要预算**：

- `max_chat_history_tokens = min(max(max_input_tokens / 16, 1024), 8192)`；`--max-chat-history-tokens` 可覆盖（默认取模型值）（[models.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/models.py#L339-L358)、[main.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/main.py#L949-L952)）。
- 只有在 `done_messages`（已完成历史，不含当前 turn）的 token 总数超过该预算时才启动摘要；在独立线程执行，摘要器优先 weak model、失败再试 main model，所有模型都失败则抛错（[base_coder.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/coders/base_coder.py#L1002-L1034)、[history.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/history.py#L98-L123)）。
- 摘要算法（`ChatSummary.summarize_real`）：保留历史尾部直到接近预算的一半（`half_max_tokens`），切点向前对齐到 assistant 消息；对头部做摘要；摘要输入只纳入 `model_max_input_tokens - 512`（模型未提供时以 4096 计）以内；若摘要 + 尾部仍超预算，递归再摘要，深度最多 3；消息不超过 4 条时直接 summarize_all（[history.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/history.py#L33-L123)）。
- 摘要提示要求“Briefly”总结、越早越简略，必须包含函数名/库/包名和被引用的文件名，不能包含代码围栏，使用用户第一人称；没有数字长度上限（[prompts.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/prompts.py#L45-L61)）。摘要目标由 token 预算和递归逻辑保证，而不是固定字符数。

【事实】**repo map 预算**：`get_repo_map_tokens()` 默认 1024；若模型有 `max_input_tokens`，取其 1/8 并 clamp 到 [1024, 4096]；`--map-tokens` 可覆盖（[models.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/models.py#L782-L789)、[main.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/main.py#L964-L967)）。当 chat 中没有文件时，RepoMap 会把预算扩大到 `max_map_tokens * map_mul_no_files`（默认 8），并限制在 `max_context_window - 4096`；有 chat 文件时通常保持在 `--map-tokens` 值（[repomap.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/repomap.py#L120-L132)）。官方文档确认 repo map 随每次 user change request 发送、用图排序选取最相关部分、`--map-tokens` 默认 1k 并在聊天状态变化时动态扩大（[Repository map](https://aider.chat/docs/repomap.html)）。

【事实】**溢出/失败行为**：

- 发送前 `check_tokens` 若估算输入超过 `max_input_tokens` 会报错并提示用 `/drop`、`/clear`、拆分文件，然后询问“Try to proceed anyway?”；服务端 `ContextWindowExceededError` 直接终止该次发送；`FinishReasonLength` 也按输出上限处理。`show_exhausted_error` 会分别报告输入/输出/总 token 与模型限制，并给出降低输出的建议（[base_coder.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/coders/base_coder.py#L1396-L1417)、[Exception 处理](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/coders/base_coder.py#L1449-L1547)、[show_exhausted_error](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/coders/base_coder.py#L1628-L1679)）。本次没有在 Aider 中看到类似 Codex/Gemini 的“提供方溢出后自动裁剪并重试”的通用路径；它的自动动作是提前对已完成历史做摘要。
- 图片：有 `token_count_for_image`，按最长边 2048 缩放、最短边缩到 768、512×512 tile 每 tile 170 tokens + 85 的视觉公式；但主聊天的 `token_count` 通过 litellm 计数，源码在 `format_chat_chunks` 和 `move_back_cur_messages` 对图片 token 留有 TODO，说明预算内的图片计入并不完整（[models.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/models.py#L672-L701)、[base_coder.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/coders/base_coder.py#L1036-L1044)、[base_coder.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/coders/base_coder.py#L1297-L1319)）。
- 工具输出：Aider 不是通用 tool-calling 命令执行代理，主要上下文来自 chat 文件、repo map、lint/test/shell 命令输出；本次检查的源码范围未找到统一工具输出截断/分页/spill 机制，因此不能将其视为工具输出预算的先例。

---

## 3. 横向对比

### 3.1 窗口、触发、摘要、保留与溢出

| 产品 | 窗口/最大输出如何进入预算 | 自动压缩触发 | 摘要目标长度/格式 | 最近原始内容保留 | 溢出/失败处理 |
|---|---|---|---|---|---|
| Claude Code / Agent SDK | 按模型窗口；原生 1M 模型 `auto` 400K，实际约 367K；`/autocompact 1M` 约 967K；配置最低 100K、上限模型窗口；未见公开 max output 公式（[model-config](https://code.claude.com/docs/en/model-config#default-auto-compact-thresholds)） | 接近 auto-compact window 自动压缩；可手动 `/compact`/`/autocompact`；预计算/空闲压缩 | 结构化摘要替换历史；保留最近交换和关键决策；**未公开固定字符上限或模板全文**；可在 CLAUDE.md 写摘要指令（[Agent SDK](https://code.claude.com/docs/en/agent-sdk/agent-loop#automatic-compaction)） | 未公开精确比例；最多 5 个最近文件路径；技能正文每技能 5,000/total 25,000 tokens；规则/记忆重载（[context-window](https://code.claude.com/docs/en/context-window#what-survives-compaction)） | 文档未公开溢出重试算法；`PreCompact` hook 可归档 transcript；不会回退到窗口更小的模型做压缩（[model-config](https://code.claude.com/docs/en/model-config)） |
| Anthropic API | 窗口按模型；阈值是显式 input tokens，SDK 中未见按窗口比例或 `max_tokens` 自动推导；`max_tokens` 由调用方给（[AWS Bedrock](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html)） | `clear_tool_uses_20250919` 默认 100,000 input tokens；`compact_20260112` 默认 150,000 input tokens | Compaction 返回 compaction block；支持 `instructions`、`pause_after_compaction`；无公开固定长度（[SDK 类型](https://github.com/anthropics/anthropic-sdk-python/blob/d95e7cfb36b3e0096bb969283ec6e069e849c8b1/src/anthropic/types/beta/beta_compact_20260112_edit_param.py#L11-L25)） | Clear tool uses 默认保留最近 3 个 tool use/result 对；可 `exclude_tools`、`clear_at_least`、`clear_tool_inputs=false`（[AWS Bedrock](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html#model-parameters-anthropic-claude-automatic-tool-call-clearing)） | 摘要/清理由 API 执行并返回编辑结果；客户端处理 compaction block/暂停；空摘要或拒答的完整恢复流程本次平台文档未重开 |
| Codex CLI | 模型元数据：`context_window`/`max_context_window`；可用输入 = window × 95% 默认；自动压缩 = min(显式 limit, window × 90%)（[openai_models.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/protocol/src/openai_models.rs#L615-L638)） | 状态达到 90% 阈值；配置可覆盖；源码还有 65% 的 async 阈值与 post-turn percent（受功能开关/配置控制） | 4 个要点的 handoff 摘要，`Be concise`；无固定字符上限；`SUMMARY_PREFIX` 标注新模型接管（[prompt.md](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/prompts/templates/compact/prompt.md)） | 最近用户消息最多 20,000 tokens，从新到旧；只保留纯文本/符合预算内容，图片音频按规则丢弃；初始上下文前缀保留（[compact.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/compact.rs#L765-L830)） | 压缩请求自身 ContextWindowExceeded 时移除最旧 history item 再试，直到只剩 1 个（[compact.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/compact.rs#L392-L408)） |
| Gemini CLI | 模型名硬编码 tokenLimit 默认 1,048,576，Gemma 256k；输出上限表默认 65,536；阈值按 tokenLimit 的百分比（[tokenLimits.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/core/tokenLimits.ts#L33-L84)） | `model.compressionThreshold` 默认 0.5 × tokenLimit；实验性 `contextManagement` 是另一条管线 | `<state_snapshot>` XML（7 个语义节）；摘要后还有验证请求；拒绝 token 数变大的摘要；无固定字符上限（[snippets.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/prompts/snippets.ts#L909-L976)） | 保留约最后 30% 历史（按 JSON 字符），切在 user 边界；最近 3 个工具响应完整；旧工具响应可折叠到 2 KB；检索工具累计 64 KB；工具响应预算 50k tokens（[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L430-L438)） | 摘要为空失败；token 增大拒绝；先前失败后自动路径只截断不再调 LLM（[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L741-L775)） |
| Cursor / Grok Build | 模型窗口按模型；有 256k/500k 变体和遗留 Max Mode 扩展；未公开百分比算法（[Models & pricing](https://docs.grok.com/build/agents-window/models-and-pricing)） | 窗口接近满时自动摘要；TUI 可 `/compact [context]`；未公开阈值 | 未公开模板/长度/格式；SDK 有 summary 事件和 `fallback` 标记 | 未公开消息数/token 比例；上下文环单列 summarized conversation 与 conversation | 模型无法写摘要时 fallback=True，保存裁剪后的 transcript 副本（[Python SDK](https://docs.grok.com/build/agents-window/sdk/python)）；其余未公开 |
| GitHub Copilot | 窗口按模型；`/context` 单列 Buffer（响应+headroom）；无公开公式（[context-management](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management)） | Copilot CLI 约 80% 自动后台压缩，约 95% 暂停等待；手动 `/compact` | 结构化摘要：目标/已完成/关键技术/重要文件/下一步；无公开固定长度或 prompt 全文（[What compaction does](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#what-compaction-does)） | 摘要 + 原始用户指令 + 当前 plan/todo；保留压缩期间新增消息；不公开 token/消息比例 | 到 95% 等待压缩完成；压缩完成后不可撤销；有 checkpoint（[Checkpoints](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#checkpoints)） |
| Aider | 从模型元数据取 `max_input_tokens`；聊天历史摘要预算 = max_input/16，clamp 1,024–8,192 tokens；repo map = max_input/8，clamp 1,024–4,096（[models.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/models.py#L355-L358)） | 仅在 `done_messages` 超历史预算时后台摘要；不是总 prompt 窗口的自动压缩 | 提示要求简明、用户第一人称、必须含函数/库/文件名、无代码围栏；无固定长度，递归收敛到 token 预算（[history.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/history.py#L7-L123)） | 保留尾部至多约一半历史预算；当前 turn 单独保留；递归深度最多 3；消息 ≤4 时全摘要 | 发送前超 `max_input_tokens` 警告并询问是否继续；服务端溢出终止；没有通用溢出自动重试（[base_coder.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/coders/base_coder.py#L1396-L1417)） |

### 3.2 固定前缀、工具输出、图片与配置档位

| 产品 | 固定前缀/规则/技能目录 | 工具内联输出/截断/spill | 图片/视觉 | 缓存与可配置档位 |
|---|---|---|---|---|
| Claude Code / Agent SDK | system prompt、CLAUDE.md、auto memory、MCP 工具名、技能描述常在；技能列表默认窗口 1% + 每技能描述 1,536 字符；压缩后技能重挂每技能 5,000 / total 25,000 tokens；未公开 CLAUDE.md 总 token 上限（[context-window](https://code.claude.com/docs/en/context-window)） | Bash 有效约 30k 字符后保存文件 + 预览 ≤2,000；失败约 10k 字符头尾且无路径；Read 有 token 页 + 256KB 硬限制（[tools-reference](https://code.claude.com/docs/en/tools-reference#output-limits)） | 图片/工具结果由 API 计 token；Opus/Sonnet 5.6 的 input_tokens 触发对含图工具结果精确计数（[AWS Bedrock](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html#model-parameters-anthropic-claude-automatic-tool-call-clearing)） | 自动前缀缓存；摘要请求复用 system/tools/history 前缀；autoCompactWindow 可全局/按模型/会话/环境变量覆盖；precompute/idle 压缩（[prompt-caching](https://code.claude.com/docs/en/prompt-caching#compacting-the-conversation)） |
| Anthropic API | 系统提示/工具由调用方控制，API 不替调用方做目录预算 | 不做通用单次工具输出截断；context editing 清旧 tool result；memory tool 把长期状态外置到本地目录（[AWS Bedrock](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html#model-parameters-anthropic-claude-memory-tool)） | 图片 token 由模型计数；清理时新模型可精确计入含图工具结果（[AWS Bedrock](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html)） | tool clearing 可能使含工具定义的前缀缓存失效；`clear_at_least` 可避免过小清理（[AWS Bedrock](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html#model-parameters-anthropic-claude-automatic-tool-call-clearing)）；compaction 支持 instructions/pause |
| Codex CLI | AGENTS.md 默认 32 KiB；宿主线程指令 10,000 tokens 超限拒绝；技能目录 2% 窗口或 8,000 chars fallback，配置 token 上限 10,000，每描述 1,024 字符；MCP/工具搜索存在 | 默认模型截断策略 `bytes(10_000)`（可被目录覆盖）；截断 header 报原始 token/行数；字节用中段截断；PTY 1 MiB cap（[output-truncation](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/utils/output-truncation/src/lib.rs#L48-L78)） | 本次源码中见远程压缩的媒体 token 裁剪路径，但未确认通用每图常数；不要把 10k bytes 当图片预算 | config keys：model_context_window、model_auto_compact_token_limit、scope、post-turn/async percent、compact_prompt；模型目录提供元数据（[config/mod.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/config/mod.rs#L746-L761)） |
| Gemini CLI | 默认路径的顶层上下文预算主要体现在压缩与工具预算；实验性 contextManagement 有 history window 150k/retained 40k，message limits 2.5k/12k/0.25 等；`experimental.contextManagement=false`（[configuration.md](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/docs/reference/configuration.md#L2386-L2456)） | 工具蒸馏默认 10,000 tokens（20,000 tokens 以上再用 LLM 摘要），原文落盘；旧压缩路径工具响应 50k tokens 预算、旧响应截到 30 行并落盘；只读检索工具免蒸馏（[toolDistillationService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/toolDistillationService.ts#L52-L80)） | 旧压缩路径对工具响应 inlineData 计 token，预算超出替换为省略文本；未见统一每图常数（[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L655-L671)） | `model.compressionThreshold` 可调；`model.summarizeToolOutput` 按工具 tokenBudget；实验管线有 profile；源码未显示跨 provider 的自动 prompt cache 配置 |
| Cursor / Grok Build | 规则（Project/User/Team/AGENTS.md）在模型上下文开头；引用文件不内联；最佳实践 ≤500 行；无公开总预算（[Rules](https://docs.grok.com/build/agents-window/rules)） | 未公开工具输出内联/spill 数值、预览大小 | 未找到公开视觉 token 估算 | 模型窗口/计划档位（256k、500k、Max Mode）+ 价格；未公开压缩阈值配置项 |
| GitHub Copilot | 自定义指令（个人/仓库/路径/agent）随每条消息发送；未公开总数值上限；工具目录 >约 30 个工具时可按需搜索，几十个工具可占 10–20K tokens（[tool search](https://docs.github.com/en/copilot/concepts/agents/copilot-cli/tool-search)） | CLI 大于 20 KiB 的工具输出保存临时文件，模型得路径 + 预览；环境变量阈值可调；包括 MCP（[context-management](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management#managing-large-tool-output-for-copilot-cli)） | 未找到公开视觉 token 估算 | `/compact`、自动 80%/等待 95%、checkpoint；`toolSearch:false`、`deferTools:"never"`；无公开压缩阈值配置；工具目录延迟加载是明确的可配置档位 |
| Aider | repo map 默认 1k tokens（或窗口/8，clamp 1k–4k；无 chat 文件时 ×8，封顶窗口−4096）；无通用技能目录/规则目录预算；repo map 每次请求发送（[Repository map](https://aider.chat/docs/repomap.html)） | 不是通用 tool loop；lint/test/shell 输出可进入消息，本次范围内未见统一工具输出上限/分页/spill | `token_count_for_image` 按 tile 尺寸公式，但主预算 token 计数有图片 TODO（[models.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/models.py#L672-L701)） | 模型元数据由 litellm 提供；`--max-chat-history-tokens`、`--map-tokens`、`--map-multiplier-no-files`；cache warming 存在（本次未展开） |

### 3.3 提炼：四种预算类别

【推断】横向看，主流产品的预算实际上分成四类，混在一起讨论容易得出错误结论：

1. **模型窗口级安全预算**：决定何时压缩/是否输出预留。Claude Code 按模型调 auto window；Codex 用模型元数据 ×95%/90%；Gemini CLI 用硬编码模型上限表 ×50%；Aider 用 max_input/16（历史）与 max_input/8（repo map）；Copilot CLI 用 80% + 20% buffer。Claude Code/Codex/Aider 的窗口数值直接来自模型元数据或官方调参；Gemini 的窗口表硬编码在源码中；Copilot 没有公开公式。
2. **摘要检查点预算**：摘要输入/输出应受窗口与输出限制约束，但公开资料中主流产品**都没有给聊天摘要统一固定字符数**；Codex/Gemini/Aider 用 token 预算或“摘要必须缩短”验收。固定短字符数只出现在会话列表摘要（Gemini 80 字符）或特定上下文文件/工具的说明中。
3. **固定前缀/常驻目录预算**：Claude Code 技能列表 1% 窗口 + 每项 1,536 字符；Codex 技能目录 2% 窗口 + 8,000 chars fallback + 每项 1,024 字符；Codex AGENTS.md 32 KiB；Copilot 工具目录延迟加载 + ~30 工具阈值；Cursor 规则 500 行只是建议。共同点是**总预算按窗口/百分比或合理上限 + 每项硬上限，且超出时降级为名称/索引**。
4. **工具边界预算**：单次工具输出通常保留固定字节/字符安全上限（Claude Bash 30k 字符、Read 256KB；Copilot 20 KiB；Codex 默认 10k bytes；Gemini 10k tokens/20k 阈值），超过后 spill 到文件 + 预览/路径。这里不适合简单改成窗口百分比：它同时是内存、IPC、日志和目标模型请求体的安全边界。

---

## 4. 对 `plugins/agent` 的建议

### 4.1 当前实现事实（HEAD `a673bed`）

> 2026-12-30 更新：#189 已按 ADR-0114 落地第一批上下文运行时重构。摘要验收/降级/重试与 `max_output_tokens` 共用 `ContextBudget` 的 token 预算，删除固定 8,000/4,000 字符上限；会话日志改为 manifest + 分段 `SessionLog` + 记录索引，恢复只加载活动窗口；压缩归档不再复制旧摘要/旧 active state。本表保留为当时 HEAD `a673bed` 的研究基线，其中对应的“当前实现”行不再代表最新事实，最新事实见 [ADR-0114](../../../../docs/adr/0114-agent-context-runtime-refactor.md) 与插件 README。

【事实】下列是只读基线，不代表评审结论：

| 主题 | 当前实现 | 代码位置 |
|---|---|---|
| 窗口策略 | 默认 128K；`output_reserve_tokens` 默认 8,192 且 ≤W/16；`headroom_tokens` 默认 32,768 且 ≤W/6；阈值 `min(0.8W, W−O−H)`；保留 `(W−O)` 的 16%；`keep_recent_messages=8`；`min_reclaim_tokens` 默认 `max(W/100, 512)` 并受阈值/4 约束；`overflow_retries=1` | [context.rs](../../core/src/context.rs#L5-L23)、[推导](../../core/src/context.rs#L133-L184) |
| 窗口来源 | Agent 设置不再接受 `context_window`，由模型/提供方配置进入 `context_policy_for_window`；内置默认 128K | [config.rs](../../src/config.rs#L857-L858)、[build.rs](../../src/plugin/build.rs#L4) |
| 保留用户原文 | `keep_user_message_tokens=0` 表示自动：默认 8,000 且不超过 W/4 | [context.rs](../../core/src/context.rs#L250-L261) |
| 摘要请求自适应 | 输入预算按 `W − prefix − 摘要输出预算 − 结构开销` 计算；每个字段按剩余预算/槽位分配；先尝试精确前缀，超窗则用有界摘录；溢出降级时去掉工具定义、折半输入预算；标记/超长/不缩小可重试 | [summary.rs](../../core/src/session/summary.rs#L118-L173)、[summary.rs](../../core/src/session/summary.rs#L373-L414)、[summary.rs](../../core/src/session/summary.rs#L523-L559) |
| 摘要输出预算 | `summary_output_token_budget = min(8,000, reserve.max(1))`，其中 `reserve = min(output_reserve_tokens, W/4)`；若 `output_reserve_tokens == 0` 则 `reserve = W/4`。8,000 来自字符常量，按 1 字符/token 最坏估算；设置了 `max_output_tokens`；测试 1K 窗口得到 62，128K 得到 8,000 | [summary.rs](../../core/src/session/summary.rs#L373-L414)、[测试](../../core/src/session/summary.rs#L719-L724) |
| 摘要验收/降级 | 仍按 **8,000 字符** 判超长并重试；`SUMMARY_LENGTH_RETRY_NOTE` 写死“8,000 字符以内”；降级确定性摘要也传 `SUMMARY_OUTPUT_CHAR_LIMIT = 8,000`；`SUMMARY_MESSAGE_CHAR_LIMIT = 4,000` 为单字段上限 | [context.rs](../../core/src/session/context.rs#L479-L501)、[fallback 调用](../../core/src/session/context.rs#L262-L269)、[summary.rs](../../core/src/session/summary.rs#L675-L678) |
| 摘要提示 | 固定 7 章节（目标与约束、已确认结论、关键事实与精确标识、文件与路径、命令与结果、未解决/下一步、已加载技能/工具状态）；固定 `SUMMARY_INSTRUCTION`，重试 note 固定 | [context.rs](../../core/src/context.rs#L31-L34) |
| Workspace rules | `AGENTS.md`/`GLAD.md` 合计 4,000 tokens 预算；单文件最多 64 KiB；截断后给完整文件路径 | [workspace_rules.rs](../../core/src/workspace_rules.rs#L5-L8)、[截断逻辑](../../core/src/workspace_rules.rs#L61-L75) |
| Skill catalog / 重挂 | 技能目录 `SKILL_CATALOG_BUDGET_CHARS = 8,000`，超预算先降级为仅名称；技能正文 `skill_max_chars=32,000`；重挂预算 `skill_reload_budget_chars=0`（默认不重挂正文，只保留名称/目录） | [skills.rs](../../core/src/skills.rs#L344-L399)、[context.rs](../../core/src/context.rs#L19-L21) |
| Active state | 最近文件/目录最多 8 个，最近用户消息/约束最多 3 条，另有 workspace、活跃技能、运行中任务、笔记路径；**没有显式总 token/字符预算**（技能正文重挂时才受字符预算） | [maintenance.rs](../../core/src/session/maintenance.rs#L4-L118) |
| 工具硬上限 | `read_file` 32 KiB；grep 每页 64 KiB、200 条、每行 300 字符；glob 输出 64 KiB、1,000/10,000/100,000 等限制；exec 默认输出上限 256 KiB；prune 阈值 8,192（头 4,096/尾 1,024）；spill 阈值 16,384（头 4,096/尾 1,024）；batch 8 KiB/32 KiB；subagent 输出 8,000 字符 | [file.rs](../../core/src/tools/file.rs#L16-L20)、[grep.rs](../../core/src/tools/grep.rs#L17-L21)、[glob_page.rs](../../core/src/tools/glob_page.rs#L2)、[exec.rs](../../core/src/tools/exec.rs#L18-L19)、[context.rs](../../core/src/context.rs#L13-L21)、[batch.rs](../../core/src/session/batch.rs#L459-L460)、[subagent.rs](../../core/src/tools/subagent.rs#L15-L16) |
| 图片 | 每张图片固定计 2,048 token，不按 base64 文本估算 | [context.rs](../../core/src/context.rs#L9-L10)、[估算](../../core/src/context.rs#L568-L571) |

### 4.2 映射建议

| 区域 | 已有先例 | 建议 | 优先级 |
|---|---|---|---|
| 摘要输出/验收/降级 | Claude Code 不公开固定字符；Codex 无固定字符验收；Gemini 以 token 比较拒绝膨胀；Aider 用 token 预算 | **保留现有 8k 全局安全天花板，但把它变成派生值**：`char_limit = min(全局硬上限, f(summary_output_token_budget))`（当前最坏 1 字符/token 即取 `B_out`），让验收、降级、`SUMMARY_LENGTH_RETRY_NOTE`、提示中的目标长度全部使用同一个 `B_out`。`finish_reason=length` 时按更小目标重试；优先用提供方 usage 的 output tokens 做二次校验。不要继续用独立于 `B_out` 的 8,000 常量。 | P0 |
| 摘要输入单字段上限 | Codex 首轮直接把完整历史交给摘要器，溢出才丢最旧 item；Gemini 在模型上限内送原历史、只按 50k token 预算截断工具响应；Aider 只按 `max_input−512` 截断 | 保留 `SUMMARY_MESSAGE_CHAR_LIMIT` 作为高水位硬上限（防内存/滥用），但**单字段主预算改为 `input_budget/slots` 派生的 token/字符预算**；不要把每个字段一律压到 4,000 字符（大窗口下会丢弃本可送入摘要的长消息）。继续保留折半重试和溢出去工具。 | P0 |
| Skill catalog | Claude Code 技能列表 1% 窗口 + 每项 1,536 字符；Codex 2% 窗口或 8,000 chars fallback + 每项 1,024 字符 + 可配置 token 上限 10k | **把 8,000 字符固定值改为 `min(配置 token 上限, 窗口 × 1–2%)`，窗口未知时才 fallback 到 8,000 chars**；保留每技能描述硬上限（建议 1,024–1,536 字符）和“名称-only”降级。用 token 估算加字符/字节硬上限，避免估算器低估 CJK/JSON。 | P1 |
| Skill reload / active state | Claude Code 压缩后重挂技能 5,000/技能、25,000 总 tokens；Codex 保留最近用户消息 20,000 tokens；Gemini 对单条消息做 token 归一化 | 给 `active_state` 加总 token 预算（例如窗口的 1–2%，设固定上限），分 section 配额（用户约束、最近路径、运行任务、技能、笔记）；保留 8 路径/3 用户消息作为廉价的二级 cap。避免 active_state 中“最近用户消息”与 `keep_user_message_tokens` 保留原文重复计入。`skill_reload_budget_chars` 改为 token 预算（或明确保留字符但按窗口推导）；是否默认开启需要评测。 | P1 |
| 最近原始交换 | DSH 当前 `keep_recent_tokens = (W−O)×16%`、最多 8 条、保留当前用户消息；Codex/Aider 的用户消息/历史预算各有先例 | **保留动态比例和当前机制**；它已比固定条数/字符更贴近主流。不要把 8 条、3 条消息当作唯一预算；继续与 token 预算共同约束，并保持工具交换成对。 | 保留 |
| 工具 inline / spill / preview | Claude Bash 30k 字符、Copilot 20 KiB、Codex 10k bytes、Gemini 10k tokens；都在超限后给路径/预览或落盘 | **保留 read/grep/glob/batch/subagent/exec 的固定字节/字符硬上限与 head/tail 预览**，它们是安全和目标模型请求体边界；已经是主流可接受的保守区间。若要改进，只把“是否触发修剪/spill 的压力判断”继续用 token 估算和窗口压力，不要把这些 I/O 硬上限全部改成比例。 | 保留 |
| 图片 | Aider 有按尺寸 tile 公式但主预算有 TODO；Anthropic 服务端可精确计数；Gemini 对工具响应内 inlineData 计数并省略 | 2,048 token/图作为**默认保守代理**可以保留；但应允许按模型/provider 覆盖（例如按尺寸/官方公式），并在摘要请求里继续用“图片未发送”标记而不把 base64 当文本。图片预算不应一律固定成唯一值；至少要能配置/校准。 | P2 |
| 摘要质量与验证 | Gemini 有第二遍 Probe 校验并拒绝膨胀；DSH 已有“不缩小即拒绝”；Copilot 承认摘要会丢失细节 | DSH 的收缩验证/最小回收已经是先进行为；可把“第二次校验/覆盖关键字段清单”作为可选评测，而不是默认增加一倍成本。摘要输出校验应以 token 为主、字符/字节为最坏情况护栏。 | P2 |
| 配置档位 | Claude Code auto/1M/按模型设置；Codex 模型元数据 + 配置覆盖；Gemini 阈值/实验管线；Aider flags；Copilot 环境变量 | 保持“模型元数据/窗口优先 + 显式配置覆盖”的方向；不要新增独立于窗口的魔法常量。可把摘要/技能/active state 的派生策略做成 profile（保守/标准/大窗口），但每个 profile 仍给出明确的硬上限和回退。 | P2 |

### 4.3 哪些已有先例，哪些保留固定安全值，哪些改用 token 估算

【建议】总结成三张清单：

**已有先例、应当保留的动态化**
- 触发阈值扣输出预留/headroom：DSH 的 `min(0.8W, W−O−H)` 比 Claude Code/Codex/Gemini 的公开百分比更保守；保留。Claude Code 的 ~367K（400K 窗口）/967K（1M 窗口）和 Copilot 的 80%+20% buffer 说明“不等到原始窗口满”是共同选择。
- 最近保留比例与当前用户回合：`(W−O)×16%` + `keep_recent_messages` + 当前用户回合，与 Codex 保留最近用户消息、Gemini 保留末尾 30%、Aider 保留尾部约一半的思路一致；保留。
- 摘要请求有界输入、溢出去工具/缩放重试、摘要必须缩小否则拒绝：已有实现与 Codex/Gemini 的先例一致；保留并把单位统一。
- 工具结果的 head/tail 与 spill/原文定位：Claude/Copilot/Codex/Gemini 都采用“超限就外置 + 给定位/预览”；DSH 当前方向正确。

**应保留固定安全值（至多做成可配置，不宜按窗口比例无限放大）**
- `read_file` 32 KiB、grep/glob 64 KiB、batch 总 32 KiB、subagent 8,000 字符、exec 默认 256 KiB（[exec.rs](../../core/src/tools/exec.rs#L18-L19)）等 I/O 与内存边界。
- spill/prune 阈值与 head/tail 预览大小；head/tail 是用户体验与安全截断，不按比例抖动，便于缓存和可预测性。
- `workspace_rules` 的 4,000 token 默认值：Codex 的 AGENTS.md 默认 32 KiB、Copilot 无公开硬上限但建议简短；4,000 tokens 已是保守值，可作为固定默认并允许用户调高；不必因窗口变大而自动放大。
- `session_notes_max_chars`、单条路径/单工具名等已有硬上限；它们保护文件写入/日志/工具协议。
- 图片 2,048 token 作为默认代理；若要精确，按 provider/尺寸覆盖，而不是取消上限。

**应改用 token 估算（而不是固定字符）**
- 摘要输出硬上限、摘要长度重试提示、摘要降级预算（都应以 `summary_output_token_budget` 为源头）。
- 摘要输入的单字段预算（以剩余 token 预算/槽位推导；字符上限只做最坏情况护栏）。
- Skill catalog 预算、技能描述单项上限、skill reload 预算（token + 每项上限 + 名称 fallback）。
- `active_state` 的总预算与各 section 配额（保留条目数 cap 作为二级保护）。
- 图片 token 若 provider 有官方计数/尺寸公式，应优先使用 provider 数据；当前固定值只作 fallback。

### 4.4 不建议照搬的地方

- 不要把 Copilot CLI 的 80%/95% 或 Codex 的 90% 直接替换 DSH 的 `min(0.8W, W−O−H)`：两者面对的产品、输出预留/工具并发和模型组合不同，DSH 已经显式扣 O/H，公开先例不能证明换成 80% 更优。
- 不要照搬 Anthropic API 的 100k/150k 绝对阈值：它们是 API 的显式 token 阈值，不是按模型窗口比例；小窗口服务会直接超出。
- 不要把 Cursor/Grok 的未公开算法当作可复刻默认值；只有 UI 分类和 SDK fallback 可确认。
- 不要把 Aider 的 `max_input/16` 历史预算当作整条 prompt 的压缩阈值；Aider 的当前 turn、文件内容、repo map 不都算在这个 `done_messages` 预算里。
- 不要把 Gemini CLI 实验性 `contextManagement` 的数字当作其默认聊天行为；默认路径是 0.5 × tokenLimit 的 ChatCompressionService。

---

## 5. 风险与不适用之处

1. **估算器误差**：Anthropic/Google/OpenAI 的 token 计数由各自模型/服务决定；CJK、JSON Schema、代码会偏离 3 字符/token 的启发式。DSH 目前对摘要输出用 1 字符/token 的最坏值，这是保守的，但把 token 预算再转成字符/按字符验收时容易产生双重上限。建议把“逻辑预算”统一为 token，字符/字节只做最坏情况护栏。
2. **窗口元数据错误**：Claude Code 对未知模型 ID 会假定窗口并警告；Codex 允许 model_context_window 覆盖；Copilot/Cursor 依赖模型目录。DSH 若拿到错误的 provider window，任何比例阈值都会错；应保留用户覆盖、显式日志和警告，不要静默按错误窗口压缩。
3. **动态预算与缓存**：频繁随着每轮上下文变化调整前缀预算会破坏 prompt cache；Claude Code 的摘要请求复用稳定前缀，Copilot 的固定 system/tools/custom instructions 也说明固定前缀的成本。技能目录/活动状态预算应在模型切换/压缩边界重算，而不是每轮抖动。
4. **摘要本身有损**：Copilot 官方承认精确措辞/完整命令输出/早期小决策可能丢失；Claude Agent SDK 也承认早期具体指令可能不保留。无论如何优化摘要预算，都必须保留原文归档/路径/笔记/可重读文件，不能把摘要当唯一真相。
5. **小窗口下预算过紧**：DSH 的 `summary_output_token_budget` 在 1K 窗口会变成 62 token（测试已给出），而现有固定 8,000 字符验收/提示并不一致；如果直接把字符上限降到 62，摘要可能不可用。应在“不超过窗口安全上限”的前提下设合理最小值，并测试 4K/8K/16K 窗口下的压缩成功率和用户可读性。
6. **复制数字不等于复制质量**：Gemini 二次验证会额外花费一次模型调用；Claude Code 的 per-model auto window 是官方调参；Codex 的 95%/90% 与工具/输出预留如何耦合没有公开推导。DSH 若引入新机制，应做 A/B/离线 eval（参考旧笔记的 live-context-eval 方法），不要仅凭这些数值宣称改进。
7. **品牌/文档漂移**：Cursor 文档已迁到 Grok Build，本文记录的是检索日状态；后续 URL/品牌可能继续变化。Anthropic/OpenAI 文档本次有区域/403 限制，引用 SDK/源码的事实应保留 commit 以便复核。

---

## 6. 未找到一手依据 / 开放问题

- Claude Code 的 `auto` 窗口公式（为什么 400K 时约 367K、1M 时约 967K）、max output 预留、公开的 “microcompact” 机制、摘要 prompt 全文与固定长度上限：**未找到公开一手依据**。Agent SDK 的 `compact_boundary`/PreCompact/CLAUDE.md 指令是已公开部分。
- Anthropic API compaction 的最小阈值、空摘要/拒答的完整恢复行为、摘要 block 的格式：平台文档本次区域受限；SDK 类型只能证明字段存在，不能证明默认值策略；旧笔记的 50k 下限待复核。
- Codex 的 async/post-turn 压缩功能在普通用户各入口的默认启用状态、摘要输出上限、原始窗口 90% 与 usable 95% 的耦合方式、通用每图 token 常数：**未找到公开文档**（其中若干路径受 feature/config 控制，源码不等于默认产品行为）。
- Gemini CLI 新 `contextManagement` 管线的默认启用组合、profile 与用户配置的优先级、图片/媒体 token 统一估算：源码有实验分支，但普通默认仍以 ChatCompressionService 为主；两份 generalist profile（legacy/新）数值不同，不能混用。
- Cursor/Grok Build 的自动摘要触发百分比、摘要模板/字符上限、工具输出上限/预览、图片 token 估算：**未找到一手依据**；只有上下文分类、`/compact`、SDK fallback 的描述。
- Copilot 的 Buffer 计算公式、摘要 prompt 全文/输出长度上限、图片 token 估算、通用指令总上限：**未找到一手依据**；“Copilot code review 前 4,000 字符”仅在搜索索引/企业版片段出现，直接抓取教程正文未复现，待复核。Copilot CLI 的 80%/95% 是当前官方文档的直接数值，但不同客户端/版本可能变化。
- Aider 的图片计入主预算是否完整（源码有 TODO）、是否存在范围外的工具输出截断：本次未找到统一机制；不要把 Aider 的 repo map/历史摘要算法外推到通用 tool-calling agent。

---

## 7. 最值得先做的 3–5 项

按投入、收益与与现有 P1-3 的衔接排序：

1. **让摘要输出预算成为唯一真相（P0）。** 现有 `summary_output_token_budget` 已经随 window/output reserve 变化，但验收、降级和 `SUMMARY_LENGTH_RETRY_NOTE` 仍写死 8,000 字符；在小窗口会出现“最大输出 62 tokens、校验却允许 8,000 字符”的不一致。改为 `char_limit = min(全局安全天花板, f(B_out))`，让提示、验收、fallback、重试全部引用同一个派生值；用 `finish_reason=length` 与提供方 output usage 做二次检查。先例：Gemini 拒绝膨胀摘要，Codex 不按固定字符验收，Claude Code 摘要请求受窗口/模型约束（[summary.rs](../../core/src/session/summary.rs#L373-L414)、[context.rs](../../core/src/session/context.rs#L479-L501)、[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts#L916-L925)）。**保留** 8k 作为全局硬天花板，不要按窗口无限放大。
2. **让摘要输入单字段上限从总输入预算推导（P0）。** 保留 `SUMMARY_MESSAGE_CHAR_LIMIT` 作为防滥用的高水位，但把主分配改为 `input_budget_tokens / slots`（并用保守字符换算）；避免大窗口下仍把每条消息压到 4,000 字符，也避免小窗口下多字段总和不一致。先例：Codex 首轮完整历史+溢出移除最旧 item；Gemini 在模型上限内送原历史、只截断工具响应；Aider 只按 `max_input−512` 裁输入（[summary.rs](../../core/src/session/summary.rs#L523-L559)、[compact.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/compact.rs#L396-L408)）。
3. **技能目录与技能重挂改为“窗口 token 比例 + 每项/总量硬上限”（P1）。** 当前 8,000 字符目录和默认 0 重挂预算与 Claude Code（1% 窗口、每项 1,536 字符、每技能 5k/总 25k）和 Codex（2% 窗口或 8,000 chars fallback、每项 1,024 字符、配置上限 10k tokens）的先例不一致；建议把目录预算改为 token 估算并设窗口比例/回退，保留名称-only 降级。是否默认开启技能正文重挂、重挂预算默认值需要小范围评测（[skills.rs](../../core/src/skills.rs#L344-L399)、[render.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/ext/skills/src/render.rs#L200-L226)、[skills#skill-content-lifecycle](https://code.claude.com/docs/en/skills#skill-content-lifecycle)）。
4. **给 active_state 加总 token 预算并去重（P1）。** 当前 8 个最近路径/3 条最近用户消息只限项数，不限长度；技能正文重挂才走字符预算。建议按窗口给 active_state 设总预算（如 1–2%，固定上限），分 section 配额，保留条目数 cap 作为二级保护；`active_state` 的“最近用户消息”与现有 `keep_user_message_tokens` 原文保留去重，避免同一信息在压缩后的上下文中出现两次。先例：Codex 最近用户消息 20,000 tokens、Gemini 消息 token 归一化、Claude Code 技能重挂总预算（[maintenance.rs](../../core/src/session/maintenance.rs#L4-L118)、[compact.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/compact.rs#L765-L830)）。
5. **保留 I/O 固定安全上限，同时补观测与少量例外（P2）。** 不要动 read 32 KiB、grep/glob 64 KiB、batch 8/32 KiB、subagent 8,000 字符、spill/prune 阈值的默认安全值；它们与 Claude Code/Copilot/Codex/Gemini 的保守上限相符。只新增：(a) 对摘要/技能/active_state 的派生预算记录输入/输出 token 与触发原因；(b) 图片 2,048 token 允许按模型覆盖；(c) 用 live/离线评测验证小窗口和 CJK/JSON 场景（[file.rs](../../core/src/tools/file.rs#L16-L20)、[batch.rs](../../core/src/session/batch.rs#L459-L460)、[subagent.rs](../../core/src/tools/subagent.rs#L15-L16)、[context.rs](../../core/src/context.rs#L9-L10)）。

> 一句话：**DSH 已经把“窗口/输出预留/最近保留/摘要请求重试”做成了动态机制；最该补的不是再造一个固定阈值，而是把仍按固定字符验收/固定条数或默认 8k 的摘要、技能目录和 active_state 接回同一个 token/窗口预算源，同时保留工具 I/O 的硬安全上限。**

---

## 8. 参考来源

### Anthropic / Claude Code

- [Explore the context window](https://code.claude.com/docs/en/context-window)
- [Model configuration](https://code.claude.com/docs/en/model-config)（默认自动压缩阈值、400K/367K、100K 下限、autoCompactWindow）
- [All settings](https://code.claude.com/docs/en/settings-reference)（autoCompactWindow、autoCompactEnabled、bashOutputMaxChars、skillListingBudgetFraction、skillListingMaxDescChars、precomputeCompactionEnabled）
- [Tools reference](https://code.claude.com/docs/en/tools-reference)（Output limits、Large files）
- [Extend Claude with skills](https://code.claude.com/docs/en/skills)（Skill content lifecycle）
- [How Claude Code uses prompt caching](https://code.claude.com/docs/en/prompt-caching)（Compacting the conversation）
- [Agent SDK: The context window / Automatic compaction](https://code.claude.com/docs/en/agent-sdk/agent-loop)
- [Context editing（平台文档，本次区域受限）](https://platform.claude.com/docs/en/build-with-claude/context-editing)
- [Compaction at a token threshold（平台文档，本次区域受限）](https://platform.claude.com/docs/en/build-with-claude/compaction-threshold)
- [Memory tool（平台文档，本次区域受限）](https://platform.claude.com/docs/en/agents-and-tools/tool-use/memory-tool)
- [AWS Bedrock: Anthropic Claude tool use / Automatic tool call clearing / Memory Tool](https://docs.aws.amazon.com/bedrock/latest/userguide/model-parameters-anthropic-claude-messages-tool-use.html)
- Anthropic Python SDK `d95e7cfb36b3e0096bb969283ec6e069e849c8b1`：[context management 类型](https://github.com/anthropics/anthropic-sdk-python/blob/d95e7cfb36b3e0096bb969283ec6e069e849c8b1/src/anthropic/types/beta/beta_context_management_config_param.py#L12-L19)、[clear_tool_uses 参数](https://github.com/anthropics/anthropic-sdk-python/blob/d95e7cfb36b3e0096bb969283ec6e069e849c8b1/src/anthropic/types/beta/beta_clear_tool_uses_20250919_edit_param.py#L18-L37)、[compact_20260112 参数](https://github.com/anthropics/anthropic-sdk-python/blob/d95e7cfb36b3e0096bb969283ec6e069e849c8b1/src/anthropic/types/beta/beta_compact_20260112_edit_param.py#L11-L25)

### OpenAI Codex

- [Configuration Reference（本次 403）](https://developers.openai.com/codex/config-reference)
- [Sample Configuration（本次 403）](https://developers.openai.com/codex/config-sample)
- [Agent Skills（本次 403；2% 窗口/8,000 chars 规则）](https://developers.openai.com/codex/skills)
- Codex `cfbdbdcc4a6308425c91e70d30fca332f1bdd530`：[ModelInfo 与阈值推导](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/protocol/src/openai_models.rs#L615-L638)、[配置字段](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/config/mod.rs#L746-L761)、[compact.rs](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/core/src/compact.rs)、[压缩提示](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/prompts/templates/compact/prompt.md)、[技能预算](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/ext/skills/src/render.rs#L200-L226)、[输出截断](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/utils/output-truncation/src/lib.rs#L48-L78)

### Google Gemini CLI

- Gemini CLI `65067659da4db7a7f354379b7aa118b3cf2b749a`：[configuration.md](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/docs/reference/configuration.md)、[chatCompressionService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/chatCompressionService.ts)、[toolDistillationService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/context/toolDistillationService.ts)、[tokenLimits.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/core/tokenLimits.ts)、[summary prompt](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/prompts/snippets.ts#L909-L976)、[sessionSummaryService.ts](https://github.com/google-gemini/gemini-cli/blob/65067659da4db7a7f354379b7aa118b3cf2b749a/packages/core/src/services/sessionSummaryService.ts#L18-L33)

### Cursor / Grok Build

- [Prompting agents: Context usage](https://docs.grok.com/build/agents-window/agent/prompting#context-usage)
- [Sessions: Compacting](https://docs.grok.com/build/features/sessions#compacting)
- [Rules](https://docs.grok.com/build/agents-window/rules)
- [Grok Build Python SDK](https://docs.grok.com/build/agents-window/sdk/python)
- [Models & pricing](https://docs.grok.com/build/agents-window/models-and-pricing)
- [Cursor is now Grok Build（官方公告，本次 403）](https://grok.com/news/cursor-is-now-grok-build)

### GitHub Copilot

- [Managing context for GitHub Copilot](https://docs.github.com/en/copilot/concepts/prompting-and-context/context-management)
- [Managing context for GitHub Copilot CLI](https://docs.github.com/en/copilot/concepts/agents/copilot-cli/context-management)
- [Custom instructions for GitHub Copilot](https://docs.github.com/en/copilot/concepts/prompting-and-context/custom-instructions)
- [Adding custom instructions for GitHub Copilot CLI](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-custom-instructions)
- [Loading tools on demand with tool search](https://docs.github.com/en/copilot/concepts/agents/copilot-cli/tool-search)
- [Using custom instructions to unlock the power of Copilot code review](https://docs.github.com/en/copilot/tutorials/use-custom-instructions)

### Aider

- [Repository map](https://aider.chat/docs/repomap.html)
- [Options reference](https://aider.chat/docs/config/options.html)
- Aider `5dc9490bb35f9729ef2c95d00a19ccd30c26339c`：[models.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/models.py)、[history.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/history.py)、[prompts.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/prompts.py)、[repomap.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/repomap.py)、[base_coder.py](https://github.com/Aider-AI/aider/blob/5dc9490bb35f9729ef2c95d00a19ccd30c26339c/aider/coders/base_coder.py)

### 本仓库源码（只读观察，基线 `a673bed`）

- [context.rs（核心上下文策略）](../../core/src/context.rs)
- [session/summary.rs（摘要预算、摘要输入/输出、fallback）](../../core/src/session/summary.rs)
- [session/context.rs（摘要请求循环、验收与重试）](../../core/src/session/context.rs)
- [workspace_rules.rs（工作区规则 4,000 tokens）](../../core/src/workspace_rules.rs)
- [skills.rs（技能目录 8,000 chars）](../../core/src/skills.rs)
- [session/maintenance.rs（active_state 8 路径/3 用户消息）](../../core/src/session/maintenance.rs)
- [tools/subagent.rs（子代理 8,000 字符）](../../core/src/tools/subagent.rs)
- [session/batch.rs（batch 8 KiB/32 KiB）](../../core/src/session/batch.rs)
- [tools/file.rs（Read/Glob 硬上限）](../../core/src/tools/file.rs)、[tools/grep.rs](../../core/src/tools/grep.rs)、[tools/glob_page.rs](../../core/src/tools/glob_page.rs)
- [src/config.rs（配置键与窗口来源限制）](../../src/config.rs)
