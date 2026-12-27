# ADR-0042：Agent 工具调用效率提示层（批量/本地脚本/复用结果）

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/agent/src/plugin/prompt.rs`、`plugins/agent/src/plugin/tests.rs`、`plugins/webxui/package/prompts/dev-ticket.md`、`plugins/webxui/src/workbench/dev.rs`（`wb_dev_ticket_finish` 复合能力已在 ADR-0039 落地）

## 背景

图 1 的三步工具调用优化中，提示层要求引导模型把多个独立只读/查询调用放在同一条回复、把确定性多步操作合并成一条 `exec`/本地脚本、复用已有结果并只带回判断所需摘要。当前 agent 默认系统提示没有这些规则；工作台 dev-ticket 提示也未提醒批量读取/脚本化。第三步“工作台确定性复合能力”已由 ADR-0039 的 `wb_dev_ticket_finish`（提交/集成/关票/清理）提供。

## 事实

- `build_system_prompt`（agent prompt.rs）已有权限、job 后台等待、技能、宿主工具加载等约束，但没有批量 tool_calls/本地脚本/结果复用规则。
- agent-core 已支持一条 assistant 消息多个 `tool_calls`（并发安全工具最多 10 并行）；但模型目前工作台真实会话曾出现 64 次模型请求/77 次工具调用，说明缺少提示引导。
- `dev-ticket.md` 已改为工作台 worktree + `wb_dev_ticket_finish` 流程，但没有批量/脚本提示。
- 独立 `batch` 工具将另票实现（ADR-0043），本票只改提示层 + 复用已落地的 finish 复合能力，不改变工具/权限语义。

## 决策

1. 在 agent 默认系统提示增加一条工具效率规则（所有会话生效，不加配置开关）：
   - 多个互不依赖的只读/查询类调用放在同一条回复的多个 `tool_calls`；若后续提供 `batch` 工具则可用它合并；
   - 确定性的多步操作合并成一条 `exec` 命令或本地脚本；
   - 复用已有结果，不重复读取相同内容/不重复运行相同操作；
   - 只把需要模型判断的摘要带回，不重复粘贴大段输出。
2. 在 WebXUI `package/prompts/dev-ticket.md` 增加一句工作台提示：独立读取/查询尽量同一条回复发出（可用 batch 时用 batch），确定性命令用一条 exec/脚本，已有结果不重复读；不改变 matt 流程与 finish 要求。
3. 测试：agent prompt 单测断言新规则存在；WebXUI prompt 渲染测试可断言含批量/复用提示；版本 agent + webxui 同时发布（提示层分属两个插件）。
4. 不改工具权限、审批、并发语义；不在此票实现 batch 工具。

## 取舍

- 规则写入默认系统提示而不是项目 AGENTS.md：对所有会话和工作台票据默认生效，不依赖项目自带规则文件；项目规则仍叠加在运行时上下文。
- 提示层是软引导，实际模型是否批量仍取决于模型；硬能力由后续 `batch` 工具提供（ADR-0043）。

## Implementation

- 实施分支 `feat/140`（#140）；agent 0.41.143 + WebXUI 0.3.178。
- `plugins/agent/src/plugin/prompt.rs` 默认系统提示新增“工具调用效率”规则：多个互不依赖只读/查询放同一条回复的多个 tool_calls（提供 batch 时可用）、确定性多步用一条 exec/本地脚本、复用已有结果、只带回判断所需摘要。
- `plugins/webxui/package/prompts/dev-ticket.md` step 2 增加工作台批量/脚本/复用提示；不改变 matt 流程与 finish。
- 测试：agent prompt 单测断言新规则；WebXUI prompt 渲染测试断言 dev-ticket 含批量/脚本/finish 提示。
- 复合能力 wb_dev_ticket_finish 已由 #137 / ADR-0039 交付，本票不重复实现。

## Verification

- agent 全量 `cargo test`：**185 passed**（含 prompt 单测新断言）。
- WebXUI 全量 `cargo test`：**237 passed**（含 prompt 单测新断言）。
- 真实宿主（2026-12-27，agent 0.41.143 + webxui 0.3.178）：安装目录 `webxui/0.3.178/prompts/dev-ticket.md` 含批量/脚本提示（grep 命中 1）；`agent/0.41.143/payload/bin/agent.exe` 含“工具调用效率”提示文本（grep -a 命中 1）；真实模型是否据此批量调用由后续会话观察，不在本次自动化验证范围。
- 限制：提示层为软引导，不改变工具/权限/并发语义；batch 工具另票（#141）。
