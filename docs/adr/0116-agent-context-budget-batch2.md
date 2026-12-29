# Agent 上下文预算第二批：内置工具延迟加载、窗口预算与 profile

- **Date:** 2026-12-30
- **Status:** accepted
- **Related:** [plugins#187](https://github.com/webxxxxx/plugins/issues/187)、[plugins#189](https://github.com/webxxxxx/plugins/issues/189)、[ADR-0114](0114-agent-context-runtime-refactor.md)

## Context

当前上下文预算已经具备 `ContextBudget`、token 摘要验收、工作区规则 4k token 上限与宿主工具原生延迟加载，但实测和代码事实仍有三个缺口：

1. **内置工具完整 schema 始终常驻。** 宿主工具在 `host_tool_loading=search` 或原生延迟协议下通过 `tools_search`/`tool_reference` 加载，内置 `read_file`/`write_file`/`edit_file`/`grep`/`glob`/`exec`/`batch`/`subagent`/`jobs`/`web_search`/`web_fetch` 等仍每个请求携带完整描述和 JSON schema。实测当前 1M 窗口空会话 `context_tokens=9,213`；其中工作区规则约 1,060 token、39 个技能目录约 2,218 token，其余主要是系统提示、工具 schema 与内置说明。
2. **窗口相关预算仍有固定值。** `ContextPolicy::new` 默认 `keep_recent_messages=8`、`keep_user_message_tokens=0` 解析为固定 8,000（再受 `W/4` 限制），技能目录固定 8,000 字符，工作区规则固定 4,000 token。32k 窗口下这些值不会随窗口收缩；1M 窗口下保留消息数又可能过小。
3. **`active_state` 没有总 token 预算。** `build_active_state` 只有最近路径 8 条、用户消息 3 条、技能重挂字符预算等局部限制；技能数量/长路径、运行任务数量/命令长度和笔记路径没有总 token 约束。profile 三档与分 section 预算尚未实现。

## Decision

### 1. 内置工具也进入统一工具目录并支持原生延迟加载

- `ToolSource` 增加 `Builtin`。核心构建 `ToolCatalog` 时追加一个内置工具 provider，只包含可延迟的内置工具（`read_file`、`write_file`、`edit_file`、`grep`、`glob`、`exec`、`batch`、`subagent`、`jobs`、`web_search`、`web_fetch`、`session_note`）；常驻工具 `tools_search`/`tools_describe`/`tools_call`、`Skill`、`suggest_next_steps` 和宿主顶层工具不进入该 provider。
- `tools_search`/`tools_describe`/`tools_call` 统一支持内置、宿主和 MCP 工具；内置工具搜索结果包含完整 input_schema 与 `tool_reference`，可由 native deferred 协议加载，也可由 `tools_call` 兜底。
- 工具目录存在且 `host_tool_loading` 不是 `upfront` 时，上述内置工具走按需加载：原生协议（`native_deferred_tools()` 为真）标记 `defer_loading=true`，由 `tools_search` 的 `tool_reference` 加载；非原生协议（如 Chat Completions）从顶层 tools 列表移除内置 schema，保留 `tools_search`/`tools_describe`/`tools_call` 三个元工具与紧凑目录，模型先用 `tools_search` 取得 input_schema，再用 `tools_call` 调用。显式 `host_tool_loading=upfront` 保持内置工具常驻兼容路径。
- 内置工具按需加载模式下，模型上下文里常驻一份紧凑“内置工具目录”（名称 + 短描述），完整 schema 通过 `tools_search` 或已加载引用进入；目录随只读模式/工具可用性过滤，不随工具加载状态变化。
- `resolve_tool_call` 仍从注册表执行内置工具；不新增工具名、不改变权限分类和 `batch` 子调用语义。

### 2. 窗口相关自动预算与 `active_state` 总预算

- 引入 `ContextProfile`：`frugal`、`balanced`（默认）、`quality`。比例按需求表：
  - 触发比例 `0.75/0.80/0.85`，仍受 `W-O-H` 约束；
  - 最近保留 token `10%/16%/25% U`；
  - 摘要输出 `U/32`、`U/16`、`U/8`，仍受实际输出上限约束；
  - 保留用户原文 `clamp(U/32,1k,8k)`、`clamp(U/16,2k,16k)`、`clamp(U/8,4k,32k)`，并保留窗口 1/4 安全上限；
  - 技能目录 `0.5%/1%/2% U`（按 token），单技能描述上限 `1024/1280/1536` 字符；
  - `active_state` 总预算 `1%/2%/4% U`，上限 `2k/4k/8k` token；
  - 工作区规则 `2k/4k/8k` token，且不超过 `U/8`。
- 最近保留消息数默认按 `clamp(W/16000,4,32)` 自动，显式配置大于 0 时仍覆盖；`keep_recent_tokens` 仍为主预算上限。
- 技能目录按当前会话窗口/profile 生成 token 预算；完整目录在预算内保留截断后的描述，超预算先降级为“名称 + 短描述”，再超限只保留名称并受 token 硬预算约束。`Skill` 工具本身保持常驻，技能正文仍按需加载。
- 工作区规则每次组装上下文时按当前会话策略取 `min(profile 基数, U/8)`，避免切换小窗口模型后仍使用旧的固定上限。
- `active_state` 增加总 token 预算和 section 预算：用户约束、最近文件、运行任务、已加载技能、笔记/冷索引各自有上限，原有条数/字符限制继续作为二级上限；按现有顺序输出，超预算截断并保留可读标记。
- 配置新增 `context_profile`（字符串，缺省 `balanced`），随包 `package/config.schema.json` 暴露为设置页“上下文预算档位”字段，默认 `package/config/config.json` 包含 `balanced`；`session_set_options` 支持 `context_profile`，null 恢复继承全局配置。`context_policy` JSON 暴露 profile、解析后的保留用户原文/技能目录/工作区规则/active_state 预算。当前没有独立的聊天输入框 profile 选择器，会话级切换通过 `session_set_options`。

### 3. Profile 落地方式

三档通过 `ContextProfile` 纯计算得到，不复制三套算法。显式配置的阈值、保留 token、保留用户原文仍优先；profile 切换只更新仍等于旧推导值的字段。`ContextBudget` 继续由 `ContextPolicy` 派生；摘要 prompt 目标保持输出预算的 3/4。

## Deletions / cleanup

- 删除固定技能目录 8,000 字符作为唯一上限的业务含义；保留为独立工具调用时的安全回退。
- 删除 `keep_recent_messages` 固定默认 8 和 `keep_user_message_tokens` 固定 8,000 的隐式默认，改为窗口/profile 推导；不删除显式配置路径。
- 不删除现有 `host_tool_loading`、`ContextPolicy` 公开字段或既有工具接口；不迁移旧会话配置。

## Verification

- `agent-core` 单元/集成测试：三个 profile 在 32k/128k/1M 窗口的预算矩阵；自动保留消息数、保留用户原文、技能目录 token 降级、工作区规则 `U/8`、active_state 总/section 预算；原生 deferred 内置工具请求只含目录与元工具、`tools_search` 可加载并执行内置工具、非原生协议保持常驻。
- `plugins/agent` 测试：profile 配置解析、`session_set_options` 切换/恢复、`context_policy` JSON；内置工具延迟下工具目录/提示与既有工具调用回归。
- 真实宿主：部署后用空会话测 `context_tokens`，确认原生协议下首轮前缀下降；用 `tools_search` 搜索并调用内置 `read_file`，确认真实模型路径可用；验证 webxui/flow 对 `agent.chat`、`session_view`、`session_status` 无破坏。
- `node tools/size-lint.mjs`、`git diff --check`。

## Verification results

- `plugins/agent/core`：`cargo test --offline` 的 lib（67 项）与全部集成测试目标通过（含 `native_deferred` 4 项、`context` 59 项、`skills` 49 项、`tools` 30 项等）；`plugins/agent`：`cargo test --offline` **200 passed**。
- 设置页暴露：随包 `config.schema.json` 增加“上下文预算档位”字段（string，默认 `balanced`），默认 `config/config.json` 增加 `"context_profile": "balanced"`；打包与 `package_config_exposes_context_profile` 回归通过。
- 真实宿主（agent 0.41.153，默认 `deepseek-flash` 走 Chat Completions）：新建空会话 `context_tokens` 从 **9,213** 降到 **6,874**（-25.4%）；使用 `tools_search` 搜索 `read_file`，再通过 `tools_call` 成功读取 `AGENTS.md` 前 5 行，证明非原生协议的内置工具按需加载链路可用。
- 真实宿主 profile 切换（W=1,000,000）：quality 的 threshold/keep_recent_tokens/keep_user/active_state/skill 目录预算为 `850000/247952/32000/8000/19836`；frugal 为 `750000/99180/8000/2000/4959`；清除会话覆盖后恢复全局 `frugal`。临时探针会话已删除，原检查点会话（56 条消息、10 个检查点）保持不变。
- `node tools/size-lint.mjs`：既有 5 项存量违规未变化；`git diff --check` 通过；`plugins/agent/package/manifest.json` 更新后由插件测试与打包验证。
- 验证中确认默认 provider 不支持原生 deferred，因此实现同时覆盖原生 `tool_reference` 与非原生 `tools_search + tools_call` 两条路径，避免只在 Responses/Anthropic 下生效。
