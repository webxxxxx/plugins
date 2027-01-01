# ADR-0193：WebXUI 预设顶层工具对齐全链路交付

- 状态：Accepted（2027-01-02）。票 #288。
- 关联事实：`plugins/agent/src/plugin/state.rs::webxui_preset`、`plugins/agent/src/plugin/preset_tests.rs`、`templates/webxui/common/prompts/delivery-*.md`、`plugins/agent/package/payload/prompts/managed-turn.md`；预设来源见 ADR-0184，全链路流程见 ADR-0190。

## 背景与事实

- 内置 `webxui`（「WebXUI 开发」）预设当前固定 16 个顶层宿主工具（`HOST_RESIDENT_TOOL_LIMIT = 16`）：Deck `deck_context`/`deck_issue_list`/`deck_issue_create`/`deck_issue_patch` 4 个，WebXUI `publish_workspace`、`svelte_build`、`svelte_file_read`/`svelte_file_write`/`svelte_file_delete`/`svelte_files_list`、`svelte_page_rename`、`svelte_page_screenshot`、`wb_project_get`、`wb_prototype_pages_list`、`wb_requirements_get`、`wb_tickets_list` 12 个。
- 全链路提示词 `delivery-requirement.md` 与 `delivery-development.md` 明确要求 `deck_issue_get` 读取票据正文；它当前只能经 `tools_search`/`tools_call` 获取，不在顶层。
- requirement / prototype / development / quality 四个阶段提示词明确禁止调用发布能力，tickets 阶段禁止创建发布记录或自行启动其他 flow；构建与发布统一由 flow 的 `wb_flow_build`/`wb_flow_publish` durable activity 完成。`publish_workspace` 仍留在顶层，是旧工作台预设遗留。Agent 预设编辑器的默认描述也因此仍写着“4 个 Deck + 12 个 WebXUI”。
- 2027-01-02 本机 `agent.presets_list` 显示线上 webxui 预设为内置未定制（`customized=false`），与源码一致。

## 决策

1. `webxui_preset().resident_host_tools` 把 `webxui.publish_workspace` 换成 `deck_issue_get`：Deck 5 个（`deck_context`、`deck_issue_list`、`deck_issue_get`、`deck_issue_create`、`deck_issue_patch`），WebXUI 11 个（`svelte_build`、`svelte_file_read/write/delete/files_list`、`svelte_page_rename`、`svelte_page_screenshot`、`wb_project_get`、`wb_prototype_pages_list`、`wb_requirements_get`、`wb_tickets_list`）。总数仍为 16，不提高 `HOST_RESIDENT_TOOL_LIMIT`。
2. 同步内置预设 description 为“5 个 Deck 工具与 11 个 WebXUI 热路径工具”；`preset_tests.rs` 固定名单增加 `deck_issue_get`、负断言 `publish_workspace` 不在顶层；Agent/WebXUI README 与 ADR-0190 #283 历史事实追加本修订指针。
3. 不修改 `resident_builtin_tools`、其他预设、能力实现或 delivery flow/提示词；`publish_workspace` 仍留在 WebXUI manifest 与长尾工具目录，供非托管/人工调用；长尾能力继续走 `tools_search`/`tools_call`。

## 取舍

- 等量替换而不是扩到 17 个：保持 `HOST_RESIDENT_TOOL_LIMIT=16` 与模型工具上下文预算不变；旧预设中唯一与当前阶段硬冲突的顶层工具是 `publish_workspace`，因此用需求/开发提示词明确依赖的 `deck_issue_get` 替换它。
- 保留 `wb_tickets_list`、`wb_prototype_pages_list`、`svelte_*` 等其余热路径：它们在新链路的需求/原型/质量阶段仍可提高少一轮 tools_search 的效率，删除它们超出“对齐交付”的最小改动；若将来确认零调用再由独立票缩减。
- 不改后端能力与 flow 动作：Agent 仍能通过 tools_search 看到 publish_workspace，但阶段提示词与 flow 责任边界明确禁止自行发布，顶层移除只是减少误触和上下文噪声。

## 验证方式

- Agent Rust：`cargo test --offline --bin agent -- --test-threads=1`（相关 `preset_tests` 覆盖 16 个唯一顶层工具、含 `deck_issue_get`、不含 `publish_workspace`、内置 description）。
- 真实宿主：部署 Agent SPK 后 `agent.presets_list` 线上 `webxui` 预设应为 5 个 Deck + 11 个 WebXUI、`customized=false`，`deck_issue_get` 在列、`webxui.publish_workspace` 不在列。

## 实现事实（#288）

- `plugins/agent/src/plugin/state.rs`：`webxui_preset` 顶层改为 5 Deck（加入 `deck_issue_get`）+ 11 WebXUI（移除 `publish_workspace`），注释与默认 description 同步为 5/11；`resident_builtin_tools` 不变（10 个）。
- `plugins/agent/src/plugin/preset_tests.rs`：16 个唯一顶层工具名单含 `deck_issue_get`，负断言 `webxui.publish_workspace` 不在顶层，断言内置 description 为 5/11；数量仍等于 `HOST_RESIDENT_TOOL_LIMIT=16`。
- 文档同步：Agent README、WebXUI README、skills/webxui/REFERENCE、workbench-runbook 当前预设事实，ADR-0190 #283 历史条目附 ADR-0193 修订指针。
- 测试：Agent `cargo test --offline --bin agent -- --test-threads=1` 首轮（含生产改动）**250 passed / 0 failed**；补 description 断言后 `plugin::preset_tests` **6 passed**，随后全量重跑命中既有不稳定用例 `question_events_are_not_published_without_host_bridge` 的冷启动超时（`249 passed / 1 failed`，与 #288 改动无关，已在 ADR-0190 记录为既有基线不稳定）；`git diff --check` 通过。
- 真实宿主（2027-01-02，部署 merge `fda7625` 后 Agent 0.41.153，宿主 svcd 0.2.20；安装的 Agent 二进制与 main 构建哈希一致）：`agent.presets_list` 返回内置 `webxui` 预设 `customized=false`、description 为「顶层注册 5 个 Deck 工具与 11 个 WebXUI 热路径工具」、顶层宿主工具 **16** 个（Deck **5** + WebXUI **11**），含 `deck_issue_get`、不含 `webxui.publish_workspace`。
