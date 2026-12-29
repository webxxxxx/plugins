# Agent 上下文运行时重构（第一批）：分段历史、预算解析与检查点

- **Date:** 2026-12-30
- **Status:** accepted
- **Related:** [plugins#187](https://github.com/webxxxxx/plugins/issues/187)

## Context

`plugins/agent` 的上下文管理已具备修剪、spill、摘要、回查归档与溢出恢复，但当前实现有三个相互叠加的结构问题：

1. `JsonlSessionStore` 只有一个 `transcript.jsonl`。每次读取变化后的会话都由 `load_session_shared` 整文件读入、逐行两次 JSON 解析，再构造完整 `records` 与 `messages`；`session_view` 分页、回合结束的 `pump`、会话列表和状态刷新都会触发全量读取。文件无上限，append 会改变文件长度并使按长度/mtime 判断的缓存失效。
2. 摘要预算分散在 `ContextPolicy`、`summary.rs`、`context.rs`、`skills.rs` 和 `maintenance.rs` 中；摘要请求有 token 上限，但正文验收、降级预算和长度重试说明仍按固定 8,000 字符执行，每个字段还有固定 4,000 字符上限。
3. 每次压缩都把旧摘要、旧 active state 和旧消息复制进新的 `compacted-history` Markdown 批次。旧摘要、旧 active state 和原始消息同时存在多份表示；模型可读归档与事实来源没有明确区分。

当前追加日志没有向后兼容要求：本次重构不迁移旧会话，不保留旧 `transcript.jsonl` 读取路径；旧格式文件不会作为新日志读取。

## Decision

### 1. 预算解析收口为 `ContextBudget`

- 新增纯计算 `ContextBudget`，输入模型窗口、实际 `max_output_tokens` 与现有显式覆盖，输出本次会话使用的解析后预算；不读磁盘、不调模型。
- 保留现有窗口/输出预留/headroom/压缩阈值/最近保留/最小回收的自动公式，简化实现为集中函数。
- 摘要正文改用 `estimate_text_tokens` / `estimate_message_tokens` 按 token 验收；摘要 prompt 的目标长度、重试说明、降级摘要和请求的 `max_output_tokens` 共用同一份解析预算。
- 移除 `SUMMARY_OUTPUT_CHAR_LIMIT` 作为业务验收上限和 `SUMMARY_MESSAGE_CHAR_LIMIT` 作为逐字段固定上限；需要防异常输出的字符护栏必须是可配置/可关闭的安全上限。
- 第一批不引入 frugal/balanced/quality 全量预算矩阵；保持自动推导 + 现有显式覆盖，避免引入未经评测的默认值。

### 2. 会话历史改为分段 `SessionLog`

- 新布局由每会话 `transcript-manifest.json` 和按大小轮转的 `transcript-000001.jsonl`、`transcript-000002.jsonl` … 组成；旧 `transcript.jsonl` 不读取、不迁移。
- 每次追加只写当前段；达到段大小上限后创建新段。manifest 记录段列表、段字节数、段记录数、当前段和累计消息/记录数。
- 新增按需读取接口：读取最新检查点、读取最近尾部、按消息/轮次范围分页、按稳定引用读取。正常打开/恢复/UI 分页不得全量加载全部历史。
- `load_session` 整会话读取不再是主路径；需要完整导出的显式操作才允许扫描全部段，并把扫描结果在内存中隔离，不进入默认会话缓存。
- 不以整会话为缓存单位：manifest、段索引和插件增量索引在 append 时增量更新；分页读取按稳定消息序号定位后只读覆盖段，不再因为整文件长度变化反复全量解析。
- 历史消息使用稳定序号（追加式日志中的消息序号/记录序号）；摘要检查点引用这些稳定序号，而不是依赖会因加载窗口变化的局部下标。

实现补充（第一版）：

- 每个段配一个追加式 `transcript-NNNNNN.index.jsonl`，只保存记录偏移/长度、类型、回合号、消息序号和角色；manifest 保存段列表、每段累计范围、总记录/消息/用户消息数、累计 Usage 与最新 Summary 的稳定引用。索引是派生文件，可在恢复时从段重建。
- manifest 与索引每次追加后原子/追加更新；正常读取先按 manifest 定位段，再按索引只读需要的记录。`load_session` 只作为显式全量导出/分叉/清理操作，不再进入默认会话缓存。
- 插件原有的会话检索索引改为持久化增量派生索引：记录已处理到第几条消息，每次只读取新增消息来更新标题、搜索文本、回合、子代理引用、提问序号与待回答交互；已存在索引时不重新扫描全部消息。首次建立或索引版本升级才允许一次完整扫描。
- 回合统计从 manifest 的累计用量和增量会话索引的回合归属/子代理引用计算；子会话用量只读取 manifest 累计值。

### 3. Checkpoint 元数据收进当前 Summary 记录

- 不新增独立的 `SummaryArchive` 持久化子系统。最新一条 `SessionRecord::Summary` 就是当前 Checkpoint；旧 Summary 记录留在追加日志中。
- 在 Summary 记录增加第一批字段：`summary_id`、`previous_summary_id`、`summarized_from`、`summarized_count`、`window_tail_count`、`budget_inputs`，以及作为活跃状态结构化补充的 `loaded_skills`/`loaded_host_tools`（恢复时与活动窗口合并；`/clear` 置空）。
- `previous_summary_id` 指向上一版摘要/active state；不再在 archive 文件里复制旧摘要全文。摘要检查点不重复保存新摘要正文之外的旧摘要正文。
- `summarized_from`/`summarized_count` 描述本次被替换的连续消息范围；`window_tail_count` 描述当时原样保留的近期消息数量。它们使用稳定消息序号。
- `budget_inputs` 只保存窗口、实际输出上限、显式覆盖和算法版本，不保存可由它们重算的派生预算。
- 当前上下文只读取最新 Checkpoint 的摘要、active state 和活跃窗口；旧 Checkpoint 不自动注入模型请求。

实现补充（第一版）：

- `previous_summary_id` 指向日志中的上一条 Summary 检查点，包含 `/clear` 写入的空检查点；首次检查点为 `None`。
- 消息序号是追加日志中的全局消息序号（只计模型消息记录，含外置 blob 的消息），不因打开/恢复时只加载活动窗口而变化。
- 恢复会话时，`history` 只保留最新检查点的 `retained_from` 之后的消息，并用会话内 `history_base` 把本地下标映射回稳定消息序号。没有检查点时全部消息都是活动窗口，仍需读取全部消息。
- 恢复所需的累计 `Usage`、消息/用户消息/记录总数、最后回合号由 manifest 提供；不再为了恢复重放全部 `Usage` 记录。

### 4. `compacted-history` 降为历史读取视图

- 保留现有 Markdown 回查目录作为兼容的模型可读视图，但不再把旧摘要和旧 active state 复制进新批次；摘要/检查点信息由 Summary 记录携带。
- 旧批次写入逻辑中仅服务于“复制旧摘要/旧状态”的分支删除；后续可把批次渲染统一到 `SessionLog` 的按引用读取。第一批不新增第二套结构化 archive 写入。
- 回查页脚继续提供可读入口；不再把 `recovery_archive_index` 当成摘要检查点的事实来源。

### 5. 大字段外置到现有 BlobStore

- 复用现有 `BlobStore`，不新增 artifact 子系统。
- `blob_threshold_bytes` 从“只对 Tool 内容的字符阈值”扩展为对消息大字段/整条消息负载的记录级阈值；大字段写入 blob，日志只保留引用、长度和必要元数据。具体存储形态由实现内部决定。
- 完整内容仍可通过现有 `read_blob`/回读工具获取；加载窗口时只按需 hydrate。

## Deletions / cleanup

- 删除单文件 `transcript.jsonl` 的读写、按整文件长度/mtime 失效的 `LoadedSessionCache`、`load_session` 全量热路径及对应测试假设。
- 删除固定 `SUMMARY_OUTPUT_CHAR_LIMIT` 验收/降级/重试说明的旧分支，删除固定 `SUMMARY_MESSAGE_CHAR_LIMIT` 逐字段预算。
- 删除 `compacted-history` 中复制旧摘要/旧 active state 的分支和对应旧测试；历史视图只保留原始消息渲染。
- 删除不再被调用的旧 `load_session` helper、旧的 checkpoint/archive 双写逻辑和旧字段。

## Verification

- `agent-core` 全量测试：分段轮转、重启后读取、按页/按引用读取不扫描全历史（用删掉更早段文件后仍能读取当前页/恢复活动窗口验证不读全部段）、摘要超限重试、token 验收、Checkpoint 持久化与恢复、Blob 外置。
- `plugins/agent` 全量测试：`state`/`session_view`/`pump`/会话恢复/搜索/统计路径不再依赖整文件加载；既有 UI 行为保持。
- `node tools/size-lint.mjs` 不新增违规；`git diff --check`。
- 更新 `plugins/agent/README.md`、研究/架构文档中的当前事实与验证结果。

## Verification results（2026-12-30）

- `plugins/agent/core`：`cargo test --offline` 全量通过，包含新增的 `tests/session_log.rs`（分段轮转、按页/恢复跳过已删除的早期段、最新检查点与回合用量聚合）。
- `plugins/agent`：`cargo test --offline` 全量通过（197 项）。
- `node tools/size-lint.mjs`：本次改动未新增违规；仓库原有 5 项存量违规（`tools/mcp_provider.rs`、两个 Web bundle、`plugin/files.rs`、过期白名单条目）未在本票处理。
- `git diff --check` 通过。
