# 工具原文持久化与 spill 缓存分层

- **Date:** 2026-12-29
- **Status:** accepted
- **Related:** [plugins#125](https://github.com/webxxxxx/plugins/issues/125)、[ADR-0009](0009-compaction-archive-immutable-batches.md)

## Context

`62f7e69`（#1140）引入会话级 spill 时，把大工具输出写到 `context_dir/spill/` 后只把预览持久化进会话消息（`record_tool_result` 先 `spill_tool_result` 再 `persist_message`）。在该提交之前，完整工具输出由 `persist_message` 写入会话 JSONL/blob（超过 `blob_threshold_bytes` 用 `StoredContent::Blob`），压缩修剪只追加 `ToolResultPruned` 改模型可见视图，原记录不动；因此原文是持久的，但模型缺少直接读取原文的通道。

`62f7e69` 之后：
- 完整工具原文只存在 spill 文件里，spill 清理（每会话 64 文件/64 MiB、写前删最旧）可能删掉活动消息或回查归档仍引用的路径；
- `a13f87e` 起用内存引用集合/宽限期补漏，导致 `/clear` 与重启语义不一致、被引用文件令上限失效且不可见；
- #123 因此规定“没有可读 spill 全文不得修剪”，#125 又试图引入持久化 pin、软上限与缺失缺口；但这些都在给“spill 同时是唯一原文存储和可回收缓存”这一错误前提打补丁。

回查归档（ADR-0009）只记录当时模型可见文本（预览 + spill 路径），不复制 spill 全文；这仍然正确。

## Decision

1. **两层分离：会话持久原文 + spill 缓存。**
   - 每次写 spill 时，`SpillStore` 同时把**完整（脱敏后、不受单文件缓存上限截断的）原文**写入会话上下文存储下的持久原文目录 `context_dir/spill-originals/`（同名文件），spill 文件仍写到 `context_dir/spill/` 作为模型可读缓存。
   - 持久原文目录不参与 spill 容量清理；随会话删除（`delete_session` 清理 `context_dir`）一起删除；`/clear` 不清除持久原文。
   - spill 文件从此只是可回收缓存：清理不再保护任何 pin，按硬上限（每会话 `spill_max_files` / `spill_max_total_bytes`、单文件 `spill_max_file_bytes`）删最旧文件；无宽限期、无引用集合、无软上限。
2. **模型可见读取透明回退到持久原文。**
   - `read_file`/`grep`/`glob` 指向会话 spill 目录且缓存文件不存在时，若同名持久原文存在，直接读取持久原文（不重新写回缓存、不占容量）；
   - 持久原文也不存在时返回明确错误：`spill 文件缺失或已回收（持久原文不可用），完整原文不可回查：<path>`；
   - spill 缓存被清理、`/clear`、进程重启都不影响已持久化工具原文的读取；正常写入后的读取继续走缓存文件。
3. **不再维护 pin、相对引用、缺失缺口与容量事件。**
   - `SpillStore` 删除 `referenced`/pin 集合、`cleanup_grace`、`protected` 语义；
   - `SessionRecord::Summary` 不保存归档 spill 路径，`RecoveryArchiveState` 不保存 `spill_paths`，恢复不扫描 history 重建 pin，`/clear` 不清理引用，`state`/`status` 不返回 `spill_missing_paths`；
   - 不再产生 `spill_capacity_over_soft_limit` 维护事件，spill 预览不再追加软上限提示；
   - `state`/`status` 仍返回简化的 `spill_usage`（缓存文件数/总字节、持久原文文件数/总字节与上限），用于用户观察实际占用。
4. **归档不复制全文。** 维持 ADR-0009：归档批次只记录当时模型可见文本；归档里的 spill 路径在会话存活期间始终可通过缓存或持久原文读取（除非持久原文也缺失，则返回明确错误）。
5. **容量配置保留为缓存硬上限。** `spill_max_file_bytes`/`spill_max_total_bytes`/`spill_max_files` 默认 16 MiB / 64 MiB / 64 个；单文件写缓存超出时仍截断并标记，持久原文保持完整。

## Consequences

- 会话磁盘占用 = 会话 transcript/blob + 持久原文 + spill 缓存；持久原文不再受 64 文件/64 MiB 缓存上限约束，其生命周期与会话一致（删除会话释放）。
- 缓存满时最旧文件被真正删除，容量上限重新可执行；模型之后读取该路径时若持久原文在，会透明读到持久原文。
- 本改动之前旧会话中已存在的 spill 文件没有持久原文；缓存被删后无法恢复，会得到明确缺失错误（迁移限制，记录在 README）。
- 修剪后落盘的 `prune-<tool_call_id>` spill 也会写一份持久原文；与 transcript 原文存在一定重复存储，换取统一、无 pin 的读路径与简单生命周期。
- 移除归档代 pin 与缺失缺口持久化后，`Summary` 记录保持原字段集合，不需要新字段迁移。

## Verification

- 分支 `feat/125` 实现与测试结果：
  - `plugins/agent/core`：`cargo test --offline` 全量通过。新增/更新用例：`spill.rs` 单测覆盖缓存截断时持久原文完整、缓存按数量/总字节上限清理且持久原文保留、缺失时专门错误与脱敏；`tests/tools.rs::spill_cache_eviction_falls_back_to_durable_original_and_reports_missing` 覆盖 `read_file`/`grep`/`glob` 缓存被回收后的原文回退（含 glob 目录发现与 spill 关闭时回退）、持久原文缺失错误；`tests/context.rs::spill_cache_eviction_keeps_tool_output_readable_through_durable_original` 覆盖自动 spill 缓存回收、`/clear` 与重启后仍可经持久原文回读，并验证删除会话清理持久原文；`tests/context.rs::compaction_archive_keeps_spill_visible_text_without_copying_full_output` 验证归档不复制 spill 全文。
  - `plugins/agent`：`cargo test --offline` 187 passed（含 `spill_usage` 与 `spill_max_*` 状态/配置断言）。
  - `node tools/size-lint.mjs`：既有基线违规未扩大（`core/src/store.rs` 904 等与基线前一致；新增仓库文件均未超预算）。
  - 限制：未跑真实 provider 对照（本票为本地持久化与读路径契约）；旧版本已存在的 spill 文件没有持久原文，缓存回收后按明确缺失错误处理。
