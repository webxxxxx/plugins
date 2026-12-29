# 编程模式常驻内置工具 schema 精简

- **Date:** 2026-12-30
- **Status:** accepted
- **Related:** [plugins#195](https://github.com/webxxxxx/plugins/issues/195)、[plugins#194](https://github.com/webxxxxx/plugins/issues/194)、[ADR-0117](0117-editable-agent-presets-and-resident-tools.md)

## Context

编程模式（`coding`）现在把 `read_file`、`write_file`、`edit_file`、`grep`、`glob`、`exec`、`batch`、`session_note`、`subagent`、`jobs` 作为顶层内置工具常驻，固定前缀因此上升。当前这些工具的 `description` 与 `parameters` 属性描述较长，且与系统提示、运行时权限提示、工具结果提示重复。

按核心 `ToolRegistry` 的 9 个内置 spec 加上 `SubagentTool`、`JobTool`，使用 `context.rs` 同一估算器，对 10 个目标工具测得总计 2,984 tokens：顶层 description 1,300、参数 JSON 1,617、工具名与结构开销 67。单个工具如 `read_file` 429、`grep` 503、`batch` 349、`exec` 313、`subagent` 423、`jobs` 331。工具参数名、类型、必填、枚举和范围约束是模型准确调用的基础，不能为了省 token 删除；可精简的是重复的自然语言说明。

## Decision

- 只精简以下 10 个编程模式常驻内置工具的**描述文本**：`read_file`、`write_file`、`edit_file`、`grep`、`glob`、`exec`、`batch`、`session_note`、`subagent`、`jobs`。
- 保留所有工具名、参数名、JSON Schema 的 `type`、`required`、`enum`、`minimum`/`maximum`、`additionalProperties` 及执行/权限/结果行为不变。
- 顶层 description 保留：用途、关键方式和必须避免的错误；删除或压缩权限规则（已有运行时权限上下文）、返回字段明细（工具结果自身会给出）、重复的 spill/格式说明和与系统提示重复的命名规则。
- 参数属性 description 压缩为短语：保留含义、默认值/单位和互斥关系；简单布尔/枚举参数只保留必要说明；移除与顶层 description 重复的细节。
- 精简后文档与 `README.md` 同步，且用工具选择/核心测试和真实宿主固定前缀测量验证。
- 不改变 `suggest_next_steps`、`Skill`、`tools_search`/`tool_describe`/`tool_call` 的描述；它们是独立候选。

## Deletions / cleanup

- 删除上述 10 个工具 schema 中重复的权限/返回字段/spill/命名规则文字；不删除任何 schema 约束或执行逻辑。
- 不改变工具输出、错误信息、审批、并行和分页行为。

## Verification

- `agent-core` 全量测试；`plugins/agent` 全量测试（含工具选择评测与预设测试）。
- 固定前缀前后 token 对比（临时空会话或工具 registry 估算）。
- 真实模型/宿主验证常用工具仍能按精简后 schema 正确调用（至少 read_file、grep、exec 或 batch）；`git diff --check`、`size-lint` 不新增违规。

## Verification results

- 10 个目标工具 schema 估算从 2,984 tokens 降到 2,161 tokens（-823，约 27.6%）：顶层 description 1,300→677（-623，约 47.9%），参数 JSON 1,617→1,417（-200），工具名与结构开销不变。顶层删除权限/返回字段/spill/命名规则重复说明；参数说明压缩为短语并保留默认值、单位、模式互斥与条件必填。系统提示已承载的 `subagent` 命名规则、`batch` 回查步骤和 `jobs` running 处理继续保留，schema 只保留定位与操作必需提示。
- 新增 `core/tests/resident_tool_schema.rs` 与 `tests/fixtures/resident_tool_schema_structure.json`：去除 `description` 后逐项比对 10 个工具的完整参数快照，锁定 `type`、`required`、`enum`、`minimum`/`maximum`、`minItems`/`maxItems`、`minLength`/`maxLength`、`additionalProperties` 与嵌套结构；同时检查精简后关键操作指引、默认值和 token 预算。
- `cargo test --offline`（`plugins/agent/core`）：lib 67 项、新的 schema 契约 3 项、context 59 项及其他全部集成目标通过，含工具选择评测。`cargo test --offline`（`plugins/agent`）：201 passed。
- 精简 prefix 使一个按旧 token 基线固定输入长度的摘要回退测试不再触发截断，故将 `summary_request_falls_back_to_bounded_when_exact_prefix_exceeds_safe_limit` 的输入从 10,000 字符提高到 20,000 字符，保留“摘要输入已截断”断言以继续覆盖同一回退分支；未改变生产行为。既有 `jobs` 描述可发现性断言继续通过。
- `node tools/size-lint.mjs`：仅原有 5 项存量违规，无新增；`agent.js` 保持 9,919 行；`git diff --check` 通过。
- 真实宿主部署 `agent 0.41.153`（PID 20,568）：临时空会话（1,000,000 窗口）实测 `coding` 固定前缀 `context_tokens=10,944`，当前 `standard=5,271`；临时会话已删除。当前宿主设置/工具目录与历史 13,286 测量时不同（当前 Standard 基线也从 6,874 降到 5,271），故不把宿主总差值全部归因于本次精简；同环境可归因的收益以工具 registry 对比 `-823` 为准。
- 本次未额外发起付费真实模型对话；schema 准确性由结构快照、精简文本关键指引断言、既有工具执行测试与工具选择评测覆盖。
