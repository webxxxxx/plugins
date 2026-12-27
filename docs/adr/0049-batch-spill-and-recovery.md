# ADR-0049：batch 超限用 spill 保存全文并给出明确恢复标记与提示规则

- 状态：Proposed（2026-12-27；实施票待开）
- 关联：`plugins/agent/core/src/session/tools.rs`、`plugins/agent/core/src/tools/batch.rs`、`plugins/agent/core/src/spill.rs`、`plugins/agent/src/plugin/prompt.rs`、`plugins/webxui/package/prompts/dev-ticket.md`、`plugins/agent/README.md`、`plugins/agent/core/tests/batch_tools.rs`

## 背景

用户同意把 `batch` 当前对单个/总子结果输出的硬截断（`clip_batch_text`，只追加 `…`、丢弃剩余内容）改为：“spill 完整内容 + 明确恢复标记 + 提示规则”。

## 事实

- `SessionInner::run_batch_tool_call`（`plugins/agent/core/src/session/tools.rs`）聚合子调用结果后在末尾同步使用 `clip_batch_text(&text, BATCH_PER_RESULT_CHARS)` 和剩余总预算 `BATCH_TOTAL_CHARS` 二次裁剪；当前常量为 `BATCH_PER_RESULT_CHARS = 16*1024`、`BATCH_TOTAL_CHARS = 64*1024`；被截断项只设置 `item["truncated"] = true` 并追加 `…`，完整内容丢失，模型只能猜测。
- `SessionInner` 已有会话级 `spill: Option<Arc<SpillStore>>`，仅当 `context_policy().spill_enabled` 时在 `build_tool_context` 注入工具上下文；`SpillStore::write_text(label, content)` 会写 UTF-8 文件、脱敏并返回 `SpillFile { path, bytes, truncated }`（单文件默认 16 MiB）。
- `spill_preview` 是现有非 batch 工具的 spill 预览格式；`SPILL_READ_HINT` 指示 `read_file` offset/limit 或 `grep` 回读（长单行用 `byte_offset`/`byte_limit`）。
- `batch` 工具描述（`plugins/agent/core/src/tools/batch.rs`）写着单项约 16 KiB/总约 64 KiB 截断；系统提示（`plugins/agent/src/plugin/prompt.rs`）有工具调用效率规则；工作台开发提示（`plugins/webxui/package/prompts/dev-ticket.md`）也要求用 batch。
- `run_batch_tool_call` 是 async，可在最终汇总阶段 await `SpillStore::write_text`；每个子项保留 `index/name/ok/kind/content|error`。

## 决策

1. **预览预算收紧，全文落 spill**
   - `BATCH_PER_RESULT_KEEP_CHARS = 8 * 1024`（每子项预览上限），`BATCH_TOTAL_PREVIEW_CHARS = 32 * 1024`（所有子项内容预览总上限）；仍保留最多 10 个子调用。
   - 合成前按顺序汇总子项：
     - 若某项原文超过单项预览上限，或放不进剩余总预览预算：把该项完整原文写入会话 spill（label 如 `batch-<call-id>-<index>-<tool>`）；用 `read_file` 回读该路径（可能含长单行，提示 `byte_offset/byte_limit`）。
     - 该项返回：截断后的预览（按单项/剩余预算，预留标记长度）+ 明确标记；并附加结构字段 `truncated: true`、`original_chars`、`preview_chars`、`spill_path`；若 spill 文件自身达到字节上限则 `spill_truncated: true`；若 spill 不可用/写入失败则 `spill_error` 并在标记说明“未保存完整内容，请缩小查询或单独调用”，绝不静默丢失。
     - 未被截断的子项保持原样（不加 `truncated`），维护 `preview_chars` 计费与总预算。
   - 批次顶层结果增加 `truncated` 布尔值（任一子项截断即为 true）；`calls` 数组结构不变，失败子项仍用 `error` 字段，截断处理同时适用于 `content` 和 `error`。
   - 标记文本明确：原文 N 字符、完整内容保存路径；未保存时原因；省略部分不可猜测；按 `read_file`/`grep` 提示回读。
2. **提示与文档**
   - `batch` 工具描述更新为“单项/总预览约 8/32 KiB，超出内容写入会话 spill 并返回 truncated/spill_path，按标记回读”。
   - agent 默认系统提示效率规则追加：看到 batch 子结果 `truncated`/`spill_path` 时，必须用 `read_file` 分段（长单行 `byte_offset/byte_limit`）或 `grep` 读取 spill 文件后再判断，不猜省略部分；不能用截断预览当完整证据。
   - webxui `dev-ticket.md` 同步同一规则；`plugins/agent/README.md` 更新 batch 说明。
3. **测试**
   - core batch 测试：大输出（单项超 8 KiB + 5 项总超 32 KiB）时每个截断项都有 `truncated/original_chars/spill_path`，spill 文件存在且内容为完整 20,000 字符，`preview_chars` 单项 ≤8 KiB、总和 ≤32 KiB，顶层 `truncated=true`；第 5 项剩余预算为 0 时仍显式给出标记与 spill 路径。
   - 无会话 spill 时：`truncated=true`、标记说明未保存完整内容、无 `spill_path`/有 `spill_error`，不出现静默空结果。
   - agent 系统提示测试断言新增 spill 规则；相关全量测试（agent-core batch、agent 插件测试）。
4. 版本：agent 0.41.146 + webxui 0.3.183（提示文案）；先落 ADR/票/实现/测试，再合并发布。

## 取舍

- 预览从 16/64 KiB 收紧到 8/32 KiB，换取更大的总上下文余量；完整信息通过 spill 保留，模型按标记回读，不再猜测被截断内容。
- spill 标记/字段会带来少量额外 token 和 JSON 体积；`preview_chars` 不计标记，便于测试预算；总实际文本允许标记开销。
- spill 不可用（未配置 context storage 或写入失败）时仍会截断，但通过明确标记说明原因，不伪装成完整内容。

## Implementation

待实施后回写。

## Verification

待实施后回写。
