# Agent 上下文与编程效率优化（P0）

- **Date:** 2026-12-29
- **Status:** accepted
- **Related:** [plugins#187](https://github.com/webxxxxx/plugins/issues/187)

## Context

`plugins/agent` 已有 spill、修剪、摘要压缩、回查归档与子代理瘦身，但按“极致省上下文 + 编程效率”核对源码后，P0 存在以下事实：

- `core/src/context.rs` 默认 `headroom=65536`，128k 窗口（output reserve 8000）触发阈值仅 56000（约 44%）；`server/run.rs` 的 usage 锚点只在 `input_tokens >= request_estimate` 时生效，高估无法被真实 usage 校正。
- provider 配置解析并暴露 `max_output_tokens`，但 `ModelSelection::generation_options()` 未携带它，`ContextPolicy` 输出预留固定从 8192 推导。
- `estimate_message_tokens` 把 `image.data_url` 按文本估算（1MB 图片约 44 万 token）；摘要请求与 bounded 路径保留完整 `images`；完整历史消息会进入每轮上下文。
- `workspace` 规则两个文件各允许 64KB（合计 128KB），无总量预算；`Skill` 工具描述无条件拼入全部可见技能目录。
- `model_context` 扫描完整 `history` 收集 `tool_references`，用 `Vec::contains` 去重并把所有历史引用追加到请求尾；`/clear`、压缩不会清除。
- 宿主工具在 `tools/host.rs` 内按 64KB 截断尾部且无回读；后续 core spill 只能保存已截断文本。
- `suggest_next_steps` 的调用/结果作为普通消息持久化、工具结果回显全部 `items`，且偏好关闭时仍注册（现有测试与文案明确断言该行为，用户已决定改为按偏好真实关闭）。
- `read_file` 单次最多内联 128KB。
- `tools/tools/mod.rs` 无条件注册 `suggest_next_steps`；偏好开关在 `preferences.rs` 只存文件。

## Decision

1. **上下文压力估算准确性（P0-1）**
   - 默认 headroom 改为 `min(32768, context_window / 6)`；128k 默认阈值约 98667（77%）。
   - 模型 `max_output_tokens` 接入 `GenerationOptions`（请求 `max_tokens`/`max_output_tokens`）并作为输出预留来源；若无显式配置，默认仍取 `min(8192, window/16)`。预留与请求上限统一取 `min(model_max_output, window/4)`，不把超过窗口 1/4 的输出上限当作预留。
   - usage 锚点接受任意正 `input_tokens`（双向校正），忽略 0；在切换模型、修改策略/原生延迟工具、`/clear`、压缩与修剪后重置。
   - 估算只计入实际会加载的工具：`defer_loading` 且未在活动消息引用的工具按 0 计算；已加载引用计入。
2. **图片即时修复（P0-2）**
   - 图片 token 估算按每张固定视觉预算（2048 token），不再按 data URL 文本长度；摘要 exact/bounded 输入将图片替换为文本占位并清空 `images`。
   - 压力压缩在 `keep_recent_tokens` 预算内优先保留最近一条用户消息及其后的消息；若该回合尾部本身已超出预算（例如当前回合产生超大工具输出）且当前用户消息不含图片，仍压缩全文，用户文本由 `retained_user_messages` 快照保留，确保溢出恢复能真正缩小上下文。
   - 当前用户消息包含图片且会被压缩丢弃时，不强制压缩：压力路径跳过并提示建议新建会话；overflow 路径直接以错误提示新建会话，不再为了缩小上下文而让模型丢失原图。
   - 协议决策：出站仍用 JSON base64 data URL/URL，不做 multipart 二进制流；后续 P1 再改 transcript 引用 + 请求组装按需读附件。
3. **固定前缀预算与防抖动（P0-3）**
   - 工作区规则总预算 4000 token，超出截断并附完整文件路径提示；提取到独立模块 `core/src/workspace_rules.rs`。
   - 启用无收益压缩保护 `profitable_compaction_guard`（默认开启）：Pressure 下固定前缀（系统消息 + 已加载工具定义）已达到压缩阈值、当前没有可压缩旧消息，或预计摘要回收低于 `min_reclaim_tokens` 时，跳过压缩并记录/推送 `ContextMaintenance(kind=new_session_advised)`，前端弹出提示并在上下文维护中标记“建议新建会话”；同一回合只提示一次。这样不会为了无法降低到阈值以下、且会打断提示缓存的压缩反复重写历史。
   - Overflow 下固定前缀已超过可用窗口（`context_window - output_reserve_tokens`）时，压缩无法恢复请求；不执行强制压缩，返回带“请新建会话”的错误。
   - `profitable_compaction_guard=false` 仅保留给需要验证旧强制压缩行为的合成测试；生产插件始终使用默认开启。
4. **`tool_references` 泄漏（P0-4）**
   - 仅从当前活动窗口（`retained_from` 之后）收集引用，增量去重并上限 64；`/clear`、压缩、恢复时同步 `loaded_host_tools`。
5. **宿主工具截断（P0-5）**
   - 删除宿主工具内部的 64KB 尾部截断与 pretty JSON，改为完整紧凑文本返回，交由会话统一 spill/门控处理并保留路径；不再永久丢失尾部。
6. **`suggest_next_steps`（P0-6）**
   - 用户确认偏好开关真实关闭：`CoreConfig` 增加建议工具开关，插件构建 core 时按 `preferences.json` 移除/注册工具，`preferences_set` 后重建 core 使当前空闲会话生效；同步更新文案与测试。
   - 工具结果不再返回 `items` 回显；模型上下文过滤该工具的调用与结果（保持 assistant tool_calls 与 tool result 配对），UI 仍从 transcript 的 `tool_calls` 读取建议。
7. **`read_file` 上限（P0-7）**
   - 单次内联上限从 128KB 降到 32KB（行/字节模式一致），描述与 schema 同步。

## Consequences

- 128k 窗口可用输入显著提高，摘要次数与 prompt cache 重建减少；输出预留更贴近模型真实上限。固定前缀已超阈值的极端配置会被判定为无收益压缩，直接提示新建会话，避免反复摘要和缓存抖动。
- 图片不再一进来就触发压缩或丢失；当前用户消息含图片且会因压缩被丢弃时跳过压缩并提示新建会话；P1-1 后新消息在 transcript/内存只保存附件引用，旧会话的内嵌图片恢复时降级为重新附加占位。
- 偏好关闭时工具定义与调用均消失，节省固定 schema；历史中旧建议调用不再进入模型请求，但 UI 仍可显示。
- 宿主大结果不再永久截断，代价是单次结果会先完整进入内存再由 spill 落盘。
- 工作区规则超 4000 token 会被截断，完整内容需模型按路径读取。

## P2-1 / P2-5 后续：轮询改为事件通知

### Context

- 前端 `plugins/agent/package/payload/web/agent.js` 在运行中启动 2 秒 `setInterval`，每轮调用 `subagent_children`、`background_tasks`、`status`，并重新加载活动子会话 tab。
- 现有 SSE 通道 `notifications/message` 已经推送 `state`（回合开始/结束）、`agent_event`（模型/工具/压缩等事件）、`turn_done`、`job_settled`；SSE `onReset` 已触发全量 `refresh()`。
- 后台进程/调用作业只在 settle 时向 `JobManager::subscribe()` 广播；子会话运行时的消息追加没有实时通知，只能靠前端轮询读取。
- 2 秒轮询会持续触发会话存储读取与快照构建，空闲前后台任务也会被反复查询；`status` 的上下文用量还会在没有 `session_id` 校验时覆盖当前会话显示。

### Decision

- 移除前端运行中的 2 秒 `pollTimer`；运行状态由既有 SSE `state` / `turn_done` / `agent_event` 事件驱动，SSE 重置后仍走 `refresh()` 全量对账。
- 上下文用量改为由 `pump` 在 `Usage`、`Compaction`、`ContextMaintenance` 事件后计算并通过 SSE 推送 `context_usage`（带 `session_id`、`context_tokens`、`context_window`、`compaction_threshold`）；前端仅在 `session_id` 匹配当前会话时应用，保留 `turn_done` 的最终快照；`refreshContextUsage` 忽略 `context_window` 非正的空闲结果，避免 0 覆盖上次有效值。
- 后端任务列表变化由 `JobManager` 新增的变化广播驱动：注册/转后台/取消/删除/清理时通知，插件订阅后推送 `job_changed`（带 `session_id`）；广播 lag 时发送一次全量 `job_changed`，随后继续监听而不永久退出；`job_settled` 仍保留。
- 子会话实时显示改为事件转发：`SubagentSpawner::spawn_with_events` 在子会话 `Model(Done)`、`ToolCallCompleted`、`Compaction`、`TurnFinished`、关闭后以及收到下级 `SubagentProgress` 时向父回合事件流转发 `AgentEvent::SubagentProgress`，支持孙级及更深嵌套；`pump` 经既有 `agent_event` SSE 转发，前端收到 `subagent_progress` 时只刷新当前打开的子会话 tab。
- 前端仅在事件到达时调用既有 RPC 获取完整头部数据；这些调用不是定时轮询。运行耗时不使用常驻本地计时器，只随事件驱动的状态/消息重绘更新显示。
- 模型上下文组装只克隆 `retained_from` 之后的活动窗口，不再复制完整 `history`；`load_session_shared` 继续按文件元数据指纹复用共享解析结果，`session_view`、快照与子会话读取已复用该缓存；前端只在事件到达且当前打开子会话 tab 时调用 `loadChildSession`。

### Consequences

- 运行中不再每 2 秒轮询，状态/任务/子会话更新延迟取决于相关事件到达，正常情况下在一次模型/工具完成或任务状态变化后立即显示。
- `subagent_progress` 只覆盖子会话持久化消息追加及状态变化；SSE 断线由既有 `onReset` 全量刷新兜底。
- 事件频率由模型步骤、任务状态变化和子会话消息写入决定；不会因空闲会话持续产生 RPC。
- 空闲时不再有 1 秒 DOM 计时更新；耗时文本在状态事件或消息渲染时刷新，视觉上可能只在事件到达时跳变。

## Verification

- `cd plugins/agent/core && cargo test --offline`
- `cd plugins/agent && cargo test --offline`
- `cargo test --offline --test context_eval`（core）
- `node tools/size-lint.mjs`（不新增超预算文件/行）
- P2 事件通知验证：core 测试覆盖 `JobManager::subscribe_changes` 注册/删除/清理通知与子代理 `SubagentProgress` 转发；插件 `events` 测试覆盖 `subagent_progress` 序列化；`node --check` 校验前端语法；UI DOM 测试需可用无头浏览器，本机当前未产出 DOM。
- 回归用例：图片固定视觉预算；128k 默认阈值与 max_output_tokens 预留；usage 双向锚点及重置；deferred 工具未加载不计入、活动窗口引用上限与 `/clear`/恢复后旧引用消失；宿主大输出可完整返回并 spill；suggest 关闭后请求不含工具且历史过滤保持配对；read_file 32KB 分页；固定前缀无收益时跳过压缩并仅提示一次、当前用户图片会被丢弃时跳过压缩、overflow 固定前缀超可用窗口时不发起摘要并报错建议新建会话。
- 测试设施：不验证 usage 的 mock provider 正常应答使用 0 input tokens，避免新锚点把合成用例的真实估算拉到个位数；验证锚点的用例使用合理的正 input tokens。

## 追加：宿主工具目录按插件启用状态过滤（事件驱动）

### Context

- `svcd.capability_catalog` 会列出已安装插件声明的能力，即使对应插件处于 `enabled=false / stopped`；Agent 宿主工具目录加载只按名称、权限、工作区与原生替代过滤，导致禁用插件（如 anydoc、pdf-edit、turso、photocraft、ocr）的工具仍出现在 `tools_search` / 顶层工具中。
- 宿主事件总线原先只有 `service.config_changed`、`service.flow_run_changed`、`service.flow_run_progress`；enable/disable 只改标记不发布事件。宿主侧已新增 `service.state_changed`（plugin-manager 票 #1183、ADR-0082），payload `{service, enabled}`。
- 工具型插件常见 `enabled=true, state=stopped`（按需调用），不能按 `state` 过滤。

### Decision

- 加载宿主目录前读取 `svcd.services`，从 `services/cores/packages` 收集 `enabled=false` 的插件 id，过滤 `capability_catalog` 中 `plugin` 匹配的条目；只按 `enabled=false` 过滤，不按 `state` 过滤；状态读取失败记录警告并保留原目录（fail-open）。
- 插件 `host_events` 订阅 `service.config_changed` 与 `service.state_changed`；旧宿主拒绝未知主题时回退只订阅 `service.config_changed`，不破坏 MCP 刷新。收到 `service.state_changed` 或 `Reset` 时设置 `host_catalog_dirty`。
- `AgentPlugin::call` 在下次调用时把 dirty 转为既有 `core_rebuild_pending`，复用 `rebuild_core_for_new_sessions` 重建宿主工具目录；运行中的会话不打断，空闲会话立即迁移到新核心。依然不使用轮询。

### Verification

- 插件测试：mock `svcd.services` + `svcd.capability_catalog` 验证 `enabled=false` 工具被排除、`enabled=true, state=stopped` 的 web-search/web-fetch 保留；`cargo test --offline`（`plugins/agent`）全通过；host_events 单测覆盖 state_changed/Reset 标记 dirty。
- 宿主测试：plugin-manager #1183 的 kernel events 白名单/发布 payload 与 bridge 订阅测试通过。

## 追加：P1-1 图片附件引用化

### Context

- `sdk/llm/src/message.rs` 的 `ImageInput` 只有 `mime` 与 base64 `data_url`；`StoredMessage.images`、内存 `Message.images` 与摘要/模型请求都直接使用它，因此图片二进制随 transcript 与内存长期保留。
- Agent 的 `chat` 在启动回合前读取图片附件并编码为 data URL；`attachment_upload` 已经把文件复制到插件 data 目录 `attachments/<session_id>/`，会话元数据已有路径、类型和大小，文件本身不依赖 transcript 保存二进制。
- 模型 provider 协议仍要求出站请求携带 data URL（Chat Completions `image_url`、Responses `input_image`、Anthropic image block 均从该字段读取）；本次只改变持久化/内存表示与请求组装时机，不改变出站协议。
- 历史会话 transcript 可能只存了内嵌 base64 图片，没有可引用的附件文件；旧会话恢复时不能继续把这些数据发进模型请求，也不能给出无法读取的本地路径误导模型或用户。

### Decision

- 扩展 `ImageInput`：保留 `mime`，新增可选 `attachment: ImageAttachment { path, size, sha256 }`；`data_url` 为空时不再序列化。新增用户图片在内存与 transcript 只保存附件引用，不保存 base64；`mime` 与引用一起构成 path/mime/size/hash。
- `CoreConfig` 新增 `attachment_root`（默认无；`with_data_dir` 同步设置，插件构建时显式设为 Agent data 目录）。组装模型请求前，按引用读取 `attachment_root` 下 `attachments/` 内的文件，校验 `image/*`、文件大小上限 8MiB、引用 size 与 SHA-256；校验通过后只在请求副本中临时编码 data URL，历史消息不被改写。
- 引用缺失、文件被清理或校验失败时，不给可读路径，只在发给模型的副本中追加明确的“图片附件不可用，请重新附加该图片”占位并移除该图片；当前用户图片的压缩保护仍按原有图片消息判断。
- 旧会话恢复时把没有附件引用的内嵌 `data_url` 图片降级为占位并清空内存中的图片；原始 transcript 不重写，`file_preview` 仍可使用其中的旧 data URL 预览。旧图片不会进入模型请求。
- 插件 `chat` 对图片附件只构造引用（校验文件位于内部附件目录、≤8MiB、计算 SHA-256），不再提前 base64；`attachment_upload` 返回 SHA-256 供客户端/元数据核对，但发送时由后端按文件重算，不能信任客户端哈希。
- `file_preview` 对新引用按附件路径读取文件，对旧会话保留 transcript data URL 回退；附件文件缺失时前端继续显示“图片文件已被清理”，不伪装成可读取路径。

### Verification

- `cd plugins/agent/core && cargo test --offline`：覆盖引用消息持久化、请求时 materialize、缺失/校验失败占位、旧内嵌图片恢复占位、无 data URL 写入 transcript。
- `cd plugins/agent && cargo test --offline`：覆盖上传返回 SHA-256、聊天请求临时带 data URL、transcript 不含 base64、旧 transcript 文件缺失时的 `file_preview` 行为。
- `node --check plugins/agent/package/payload/web/agent.js`、`node tools/size-lint.mjs`（不新增超预算文件/行）。
- 验证结果：`sdk/llm` 20 passed；`agent-core` 全量通过（`core/tests/images.rs` 2 passed）；`plugins/agent` 191 passed；size-lint 仍为既有 8 条违规，其中 `src/plugin/files.rs` 从 774 降到 769、没有新增违规文件。

## 追加：P1-2 压缩后基线

### Context

- 压缩后会逐字保留旧用户消息，当前 `DEFAULT_KEEP_USER_MESSAGE_TOKENS=20_000`（实际预算还受窗口 1/4 约束）；在 128k 窗口下仅快照就可能占约 20k token，与压缩后的近期保留和摘要叠加。
- 活跃技能当前默认按 `skill_reload_budget_chars=12_000` 重挂正文。模型压缩后已能通过 `Skill` 重载，正文常驻与摘要、近期消息重复占用上下文。
- `fallback_summary` 使用 `summary_char_budget(policy)` 作为输出上限，而该预算最高可到 300,000 字符；模型生成的摘要也没有单独硬上限，可能把压缩后的基线重新撑大。

### Decision

- `DEFAULT_KEEP_USER_MESSAGE_TOKENS` 从 20,000 降到 8,000；窗口 1/4 的封顶规则与最新/首条消息优先顺序保持不变。显式配置 `keep_user_message_tokens` 仍可覆盖。
- `DEFAULT_SKILL_RELOAD_BUDGET_CHARS` 与 Agent 配置默认值从 12,000 改为 0。预算为 0 时活跃状态只列已加载技能名称与技能目录，并提示需要时用 `Skill` 重新加载；显式配置 >0 时保留原有的按预算重挂正文兼容路径。
- 摘要输出新增强制上限 `SUMMARY_OUTPUT_CHAR_LIMIT=8_000` 字符（按当前估算最坏 1 字符/token，即不超过 8k token）。模型候选超过上限时按现有重试流程重试，并追加“缩短摘要输出”的针对性说明；重试耗尽后走确定性摘要，`fallback_summary` 也使用该输出上限，不再使用最高 300k 字符的输入预算。
- 同步配置默认值/校验文案、状态接口展示、README 与配置 schema。

### Verification

- 单元/集成测试：默认用户原文预算为 8k；默认技能重挂预算为 0；显式 >0 仍能重挂正文；活跃状态默认含技能名称与目录且不含正文；超过 8k 字符的模型摘要被拒绝并走重试/确定性摘要，写入的摘要不超过硬上限。
- 回归：`cd plugins/agent/core && cargo test --offline`、`cd plugins/agent && cargo test --offline`、size-lint 与 `git diff --check`。
- 验证结果：`agent-core` 全量通过（新增 P1-2 测试 2 passed）；`plugins/agent` 191 passed；size-lint 仍为既有 8 条违规、无新增；`git diff --check` 通过。

## 追加：P2-7 遗留低优先级

### Context

- `glob` 只按条数分页，没有输出字节预算；大量长路径可能把单页结果撑到超过合理的内联大小。
- `exec` 默认仍捕获 1MiB stdout/stderr，虽然已有 spill/修剪兜底，但工具边界仍先让大输出进入内存与上下文估算。
- 模型配置可能出现非正 `context_window` / `max_output_tokens`；切换模型时若直接使用会生成不合理的上下文策略。
- `build_core` 的默认上下文策略固定使用 128k 窗口，而实际默认模型可能配置了其它窗口；会话打开后才由 `apply_model_selection` 纠正。

### Decision

- `glob` 每页同时受 `limit` 与 `MAX_GLOB_OUTPUT_BYTES=64KiB` 约束；字节耗尽时提前结束本页，仍返回准确的 `has_more` 与 `next_offset`，保证继续分页可推进（至少返回一条）。
- `exec` 默认捕获上限从 1MiB 降为 256KiB；保持既有的超出后头尾摘录、完整输出 spill 与会话修剪流程。
- `apply_model_selection` 对非正窗口回退到 `DEFAULT_CONTEXT_WINDOW=128000`，非正最大输出视为未配置；`build_core` 的初始策略按 provider 默认模型的窗口/最大输出推导，与空闲会话打开后的策略一致。

### Verification

- 辅助分页函数单测覆盖条数分页、字节提前截断、单条超过预算时仍推进；core 工具测试继续覆盖 `glob` 分页与 `exec` 输出/溢出。
- 插件 provider 测试覆盖默认策略与非正窗口防御；`cargo test --offline`、size-lint、`git diff --check`。

## 追加：P2-6 spill 流式 chunk 边界

### Context

- `exec` 以 8KB 块读取输出并写入 `SpillFileWriter`；旧实现每块独立调用 `String::from_utf8_lossy` 与 `Redactor::redact_text`。
- 多字节 UTF-8 字符跨越 chunk 会被替换成 `�`；已知 secret 或 `sk-/rk-/pk-` 形态密钥跨越 chunk 时，脱敏正则/字面替换匹配不到，完整输出和持久原文都可能泄露或损坏。

### Decision

- `SpillFileWriter` 维护 UTF-8 残留字节缓冲：每次只解码可验证前缀，末尾不完整序列留到下一块；非法字节按 lossy 方式处理并在 finish 时清空。
- 启用脱敏器时再维护一段安全文本尾缓冲（至少 8KiB，且不小于已知字面 secret 的最大长度）；只对安全前缀执行脱敏并写入，尾部等待后续 chunk，保证跨块的字面 secret 与常见密钥正则仍能匹配。无脱敏器时只保留 UTF-8 边界缓冲。
- 写入缓存/持久原文前仍执行原有脱敏；finish 时先刷新全部残留文本，再按原逻辑处理截断标记与关闭。

### Verification

- core spill 单测覆盖 UTF-8 多字节字符跨 chunk、已知 secret 跨 chunk、`sk-` 形态密钥跨 chunk，校验缓存与持久原文无替换符、无明文 secret。
- 回归 `cargo test --offline`、size-lint、`git diff --check`。

## 追加：P2-3 宿主工具目录开销

### Context

- `ToolProvider::entries()` 返回 `Vec<ToolCatalogEntry>` 的克隆；`tools_search` 与 `ToolCatalog::find` 每次遍历都会深拷贝全部目录项（含 `input_schema`）。
- `match_score` 每次搜索都会对所有候选的 name/display/plugin/description/tags/aliases 重新 `to_lowercase` 并分配临时 Vec。
- 宿主工具项目范围匹配在每次 `applies_to`/项目规则判断中，对 known projects 逐条调用 `std::fs::canonicalize`，而项目列表由插件层在注册变化时缓存。

### Decision

- `ToolProvider` 增加 `visit_entries` 与 `find_entry`：默认实现仍兼容动态来源；`HostProvider` 直接遍历 `HostToolCatalog` 的切片引用，不在搜索阶段复制 schema；`find` 只克隆命中的单个条目；`allowed_names` 也改用引用遍历。
- `ToolCatalogEntry` 构造与 display/plugin/aliases builder 时预计算小写搜索字段（`SearchFields`），`match_score` 直接使用缓存，不再按查询重建小写文本。
- `HostToolCatalog` 创建时一次性规范化工作区根与 known project 路径；`host_projects` 的范围判断直接使用这些已规范化路径。搜索结果继续使用紧凑 JSON（既有 `serde_json::to_string`）。

### Verification

- core 的 `tool_selection_eval`、`tool_catalog_stability`、`host_tool_loading`、`native_deferred` 与 MCP 目录测试全部继续通过。
- `cargo test --offline`、size-lint、`git diff --check`。

## 追加：P2-4 系统前缀提示去重

### Context

- 系统提示末尾追加“当前预设：X”，运行时上下文又包含“Agent 预设：X”。
- 系统提示的通用约束写了一遍模式/路径限制，随后又有一条“文件与命令工具遵守运行时权限说明…”的重复提醒。
- 宿主工具加载方式既出现在通用约束的 tools_search/describe/call 说明里，又出现在按 loading 模式追加的 guidance 里，运行时上下文再重复一次模式对应的加载方式。

### Decision

- 预设名只在运行时上下文的“Agent 预设”字段出现，系统提示不再追加“当前预设”。
- 删除重复的权限/模式提醒；模式约束保留在通用约束与核心运行时访问模式中各一处。
- 宿主工具的可执行加载步骤只保留在系统提示的 guidance 段；通用约束只保留工具名、生命周期/MCP 与写操作确认等策略提醒，不重复加载步骤；运行时上下文只报告“宿主工具目录：已启用/未启用”，不再重复模式相关说明。
- 工具组与宿主工具白名单仍只由 build 阶段追加到运行时上下文一次。

### Verification

- 更新系统提示测试：不再包含“当前预设”；运行时上下文只包含一次“Agent 预设”；宿主工具 guidance 按 Search/Upfront/Auto 模式分别出现。
- core/plugins 全量测试、size-lint、`git diff --check`。

## 追加：P1-5 Skill 工具目录预算

### Context

- `SkillTool::spec()` 每次都会把所有模型可见技能的完整 description 与 argument hint 拼进工具描述；技能数量多或描述长时，会作为固定 schema 常驻每个请求。
- 技能正文本身已由 `skill_max_chars` 限制并按需通过 `Skill` 加载，工具描述只需要让模型能发现名称与触发语义。

### Decision

- `Skill` 工具描述设置 8,000 字符总硬预算。
- 完整目录（名称 + description + argument hint）未超过预算时保持现有格式；超过预算时改用紧凑索引，只列模型可见技能名称（忽略隐藏技能），仍按字符边界硬截断并提示可在技能目录查看。
- 不改变 `skill_max_chars` 对单次技能正文的限制，也不改变 `/skill:` 的显式调用路径。

### Verification

- 单测覆盖完整目录未超预算、超预算时省略描述、名称过多时仍不超过 8,000 字符并保留省略提示。
- 现有技能工具集成测试继续断言小目录保留完整触发描述；core/plugins 全量测试、size-lint、`git diff --check`。

## 追加：P1-6 子代理输出兜底

### Context

- `SubagentTool` 在最终输出超过 8,000 字符时，先计算预览并仅在 `should_replace` 为真时写 spill；预览收益不足时会直接截断并标注“未保存全文”，违反“截断前先落盘”。
- `SubagentResult` 仍携带完整 `events: Vec<AgentEvent>` 回传父侧；父工具随后只用于终态错误与统计计数，构造完 payload 后即丢弃，属于不必要的全量事件保留。

### Decision

- 子代理完成后父侧不再保存完整事件流，改为在子代理事件循环中累计聚合状态：输出文本、事件数、工具调用数、压缩数、是否取消、最后一个终态错误。
- `SubagentResult` 改为携带这些聚合字段；父侧工具结果继续只返回有界 `output`、`session_id`、`workspace`、`access`、`usage` 与 `stats`，不包含事件数组。
- 子代理最终输出超过 8,000 字符时，先尝试把完整输出写入父会话 spill；写入成功后再生成预览/截断；只有在 spill 未配置或写入失败时才允许截断并明确说明未保存全文。即使预览收益不足，只要已落盘也保留 spill 路径。

### Verification

- 现有子代理取消、并行、读写工作区与 spill 测试继续通过；新增/更新测试覆盖大输出必先落盘或明确失败、父侧结果无 events 字段、聚合统计存在。
- core/plugins 全量测试、size-lint、`git diff --check`。

## 追加：P1-7 旧轮次 reasoning 裁剪

### Context

- 历史消息里的 `reasoning` / `reasoning_signature` 会随活动窗口一起进入估算与请求。`svcd-llm` 的 Chat Completions、Anthropic Messages、Responses 三种受支持协议都只在当前工具调用链需要对应 assistant 的 reasoning/signature；已完成的历史用户轮次可以不再重放。
- 直接修改 transcript 会破坏回查/回滚；在请求组装副本中裁剪更安全。裁剪旧轮次会改变该 assistant 消息之后的请求前缀，存在 prompt cache 从该点失效的代价。

### Decision

- `ModelProvider` 新增默认关闭的能力声明 `prune_stale_reasoning()`；未知/测试 provider 默认不裁剪。`AgentModelProvider` 在它路由的三种受支持协议上声明允许裁剪，核心据此启用。
- 核心在组装当前模型上下文时，仅清空“最后一个 user 消息之前”的 assistant `reasoning` 与 `reasoning_signature`；当前用户轮次内的所有 reasoning/signature 保持原样，以兼容工具调用链与签名校验。transcript 与内存历史不改写。
- 该裁剪在请求估算前发生，裁剪后的上下文进入后续估算与请求；运维/文档明确其代价：只保留稳定系统前缀的缓存，旧 assistant 处的 reasoning 被移除后，该消息之后的前缀缓存会失效。

### Verification

- 单元测试覆盖只在最后一条 user 消息之前裁剪、当前轮次 reasoning/signature 保留；provider 能力测试确认默认不裁剪、`AgentModelProvider` 声明允许。
- core/plugins 全量测试、size-lint、`git diff --check`。

## 追加：P1-8 工具面决策

### Context

- 不新增 sed/ripgrep；现有 `grep` 缺少上下文行、大小写不敏感、字面量模式和路径 glob 过滤，且 `std::fs::read_to_string` 在 async 执行器线程上同步执行。
- `read_file` 已返回行范围元数据，但正文不带可读行号；精确编辑由 `edit_file` 单 hunk + `batch` 批量调用覆盖，引入多 hunk patch 语法会增加解析与权限/审批复杂度。

### Decision

- `grep` 实现独立到 `core/src/tools/grep.rs`（保持 `file.rs` 体积预算），整段 WalkDir/读取/正则匹配放入 `tokio::task::spawn_blocking`，取消通过 `CancelToken` 在阻塞任务内检查。
- `grep` 新增参数：`context_before`/`context_after`（0–10，仅 content 模式）、`case_insensitive`、`fixed_strings`、`glob`（相对路径 glob 过滤）；上下文行用 `路径-行号-内容`，匹配行沿用 `路径:行号:内容`，`limit` 按匹配组计数。
- `read_file` 新增可选 `line_numbers`（仅行模式），正文行前缀为 `行号: 内容`；字节模式启用时明确报错。
- 不新增 sed/ripgrep，也不新增 `edit_file` 多 hunk 语法；多编辑继续用 `batch` 批量调用 `edit_file`（现有权限、审批与串行执行语义不变）。

### Verification

- 工具测试覆盖新 grep 参数、上下文输出、固定字符串、glob、大小写、read_file 行号与字节模式拒绝；现有 grep 分页/截断与 edit/batch 测试继续通过。
- core/plugins 全量测试、size-lint、`git diff --check`。

## 追加：P1-4 压缩保留最近交换

### Context

- `planned_keep_count` 在尾部超过 `keep_recent_tokens` 且最后一轮本身超预算时会返回 0；overflow 也固定以 0 进入摘要，导致最后一条用户消息与当前工具交换被摘要/只靠文本快照保留。
- 非 overflow 压缩的修剪边界只覆盖保留尾部，离开活动窗口的大工具结果在摘要请求前未先修剪/落盘。
- README 仍描述“若该回合尾部本身超预算则压缩全文，用户文本由保留快照保存”，与目标语义不符。

### Decision

- 压缩后的近期保留固定包含最后一条用户消息及其后的全部消息（至少覆盖最近一组工具交换）；预算仍优先控制长度，但尾部超预算时不再退化为 0 或摘要掉当前用户消息。overflow 使用同一保留策略。
- 所有触发（压力/手动/overflow）在摘要前先对 `retained_from` 之后的活动工具结果执行修剪：完整内容落盘到 spill（含原文），工具结果改为有界头尾预览；已有 spill/已修剪结果跳过。修剪后若压力已解除则跳过摘要。
- 没有 user 消息的非空活动窗口至少保留最后一条消息，避免 `keep_count=0`；README/配置描述改为“最后一条用户消息起的尾部固定保留，预算为优先上限”。

### Verification

- 单元测试覆盖计划保留计数在尾部超预算/overflow 时仍覆盖最后 user 与后续消息；现有上下文压缩、图片保护、摘要校验与 spill 测试按新语义更新并通过。
- core/plugins 全量测试、size-lint、`git diff --check`。

## 追加：P2-2 会话元数据防抖

### Context

- `pump_run` 在每个 `Steered` 事件和回合结束时都立即把整个 `SessionOverrides` 表写入 `session-meta.json`；长回合连续插话会反复重写所有会话条目。
- P2-1 已移除前端定时轮询；`session_state` 不返回会话/项目列表，`status` 只返回运行态与上下文/配置摘要。

### Decision

- `pump_run` 维护会话元数据脏标记与 1 秒节流：Steered/回合耗时只先更新内存，距上次保存不足 1 秒时不再写盘；回合结束（含无后续事件）强制快照保存一次，确保最终状态落盘。
- 不在事件循环内为每次插话同步写整个 JSON；最终保存仍使用原子写与现有的会话条目结构，加载/其他管理操作的行为不变。
- 轮询接口不需要新增字段；已移除的轮询路径不再返回任何冗余负载。

### Verification

- 现有 steer、会话元数据、重启恢复与回合统计测试继续通过；`cargo test --offline`、size-lint、`git diff --check`。

## 追加：P1-3 摘要输入与 overflow 恢复

### Context

- `bounded_summary_messages` 以 `trigger_threshold × 1.5`（8,000–300,000 字符）平均分配给旧消息，并对内容/推理/工具参数各自做头部截断；它既没有计入摘要固定前缀与输出预算，也会丢掉长工具输出尾部及省略区错误行。
- 摘要精确模式仅按 `window - output_reserve_tokens` 判断；失败重试只按固定字符预算翻倍缩小，摘要请求从未显式设置 `max_output_tokens`。
- 摘要提供方或流返回上下文超限时，与普通失败共用说明且仍携带完整工具定义；P0-3 前缀保护只检查系统提示与工具定义，未覆盖已有摘要、活跃状态、保留用户消息与摘要指令。

### Decision

- 新增摘要输出 token 预算：取 `min(SUMMARY_OUTPUT_CHAR_LIMIT, max(1, min(output_reserve_tokens, context_window/4)))`；`output_reserve_tokens=0` 时按 `max(1, context_window/4)` 计算。所有摘要请求都把 `max_output_tokens` 压到该预算；模型原有更小上限时取较小值。
- 摘要固定前缀统一为：基础系统前缀、已有摘要、活跃状态、回查归档页脚、保留用户消息、摘要指令，以及本次实际发送的工具定义。可用输入字符预算 = `context_window - 前缀估算 token - 摘要输出 token 预算`，再扣除旧消息的结构开销；剩余额度在旧消息的内容、推理与工具参数槽位间分配，重试再按 `budget_divisor` 缩小。字符预算按当前估算最坏 1 字符/token 保守使用，确保有界请求不超过窗口。
- 有界旧消息改用 `preview::structured_excerpt` 的头尾 + 省略区错误行/表格采样摘录；省略区摘录也计入该字段预算，超长字段仍带“摘要输入已截断”标记。精确模式只在首试、非 overflow 且精确请求连同摘要输出预算装得下时逐字复用主请求前缀。
- overflow 触发的摘要从首试起去掉工具定义；其他触发在摘要提供方错误或流错误为 `ContextWindowExceeded` 时，本次失败后的重试去掉工具定义（并保持去工具状态），追加专门的 `SUMMARY_OVERFLOW_RETRY_NOTE`（说明已去工具、重新压缩输入并限制输出），同时继续按 `budget_divisor` 缩小旧消息输入；普通失败仍保留工具定义与原重试说明。
- 启用 `profitable_compaction_guard` 时，若摘要固定前缀 token + 摘要输出预算已超过上下文窗口，不再发起注定溢出的摘要请求：复用 P0-3 的 `advise_new_session` 通道提示“建议新建会话”；pressure 记录提示后跳过，overflow/manual 同时返回带“请新建会话”的错误并停止。该判断与 P0-3 共享同一提示与同一回合去重状态。

### Verification

- 单元测试覆盖摘要输出预算随窗口/输出预留变化、可用输入预算随固定前缀变化、结构化头尾摘录保留省略区错误行且不超预算。
- 集成测试覆盖 overflow 失败后的摘要重试：第二次请求 `tools` 为空、`max_output_tokens` 受限、指令包含专门说明、旧消息输入继续缩小；普通失败仍保留 tools。
- 固定摘要前缀超限时复用 P0-3 的新建会话提示且不发起摘要请求；core/plugins 全量测试、size-lint、`git diff --check`。
- 验证结果：`agent-core` 全量通过（library 58 passed、context 57 passed 及其余测试目标）；新增/更新摘要单测与 overflow 提供方错误/流错误、固定前缀保护集成用例。`plugins/agent` 197 passed；`sdk/llm` 20 passed；size-lint 仍为既有 7 条违规且无新增（`context.rs` 696 生产行、`summary.rs` 697 生产行）；`git diff --check` 通过。

## 追加：工作区图片在 chat 入口导入内部附件目录（票 #198）

### Context

- `plugins/webxui/src/workbench/artifacts.rs` 的 `wb_artifact_attach` 把需求图片保存到项目工作区 `.scratch/<slug>/attachments/requirement/<hash>.<ext>`，需求记录/工件保存同一附件清单；`workbench.pipeline.json` 的 `req_chat_init` / `req_chat_add` 把 `/nodes/req_mode/out/attachments`（路径为工作区相对路径）直接传给 `agent.chat`。
- P1-1 之后，`plugins/agent/src/plugin/chat.rs` 只允许图片位于插件 data 目录的 `attachments/` 下，否则返回“图片附件必须通过 attachment_upload 保存到内部附件目录：<name>”。工作台的 `wb_artifact_attach` 走宿主 blob 存到工作区附件区，不经过 `agent.attachment_upload`；因此带图需求在启动 flow 的第一步 `req_chat_init` 即失败，而不是模型或需求拆解本身失败。
- `agent.chat` 的路径解析已经允许把当前会话工作区内的文件作为非图片附件；`resolve_internal_attachment` 也能读到旧工作区 `attachments/...` 回退路径，但图片校验只认插件 data 目录。内部附件引用是 `ImageInput::from_attachment` 的持久化前提，核心在组装模型请求时按 `attachment_root` 读取并校验图片。

### Decision

- 保留“模型图片引用必须落在 Agent 内部附件目录”的不变量，不放开 `chat` 直接引用工作区图片。`agent.chat` 在构造图片引用前，对通过现有工作区校验、且不在内部附件目录的图片执行导入：复制到插件 data 目录 `attachments/<session_id>/`，写入工作区图片的 SHA-256 前缀与安全文件名（同内容同文件名可复用），然后把附件 `path` 改为内部相对路径、`size` 改为实际字节数，再走原有 `ImageInput::from_attachment`。
- 导入只适用于当前会话工作区内的图片，仍执行图片 MIME 与 8 MiB 上限校验；工作区外的图片继续报“附件路径超出当前项目工作区”。非图片附件保持原工作区路径与提示方式不变。
- UI 上传链路仍走宿主 blob → `agent.attachment_upload`；WebXUI 工作台的附件存储位置、`wb_artifact_attach`、flow 图与提示词均不需要改变。`chat` 返回的会话附件元数据/transcript 中，被导入的图片引用为内部相对路径。
- 取舍：工作区图片会在插件 data 目录多保存一份（引用化所需），原工作区附件仍由工作台管理和清理；`chat` 对同一张工作区图片的重复调用按内容哈希复用内部文件，避免重复堆积。该行为不改变普通文本附件与宿主 blob 大小上限（20 MiB）。

### Verification

- 在 `plugins/agent` 增加回归测试：对当前工作区内的图片调用 `chat`（不先经过 `attachment_upload`），断言不再返回上述错误，模型请求携带图片 data URL，transcript 只保存 `attachments/<session_id>/...` 内部引用，工作区原图保留；同时覆盖图片上限与工作区外路径仍拒绝。
- 运行 `cd plugins/agent && cargo test --offline`（覆盖现有 `attachment_tests`、图片 chat 测试与新增回归）、`node tools/size-lint.mjs`（既有违规不新增）、`git diff --check`；WebXUI 侧以现有 `wb_requirement_mode` / flow 附件清单测试验证路径契约未变，并用真实宿主流程复测带图需求启动。
- 验证结果（2026-12-30）：修复前新增回归稳定复现“chat rejected workspace image: 图片附件必须通过 attachment_upload 保存到内部附件目录：shot.png”，修复后通过；`plugins/agent` 全量（含后续 #199 的 3 个用例）208 passed；`node tools/size-lint.mjs` 仍为既有 5 条超限、无新增；`git diff --check` 通过；已构建并替换安装本机 Agent 0.41.153（安装二进制与构建产物 SHA-256 一致）。未在真实 WebXUI 工作台重新点击启动带图需求（避免触发真实模型回合），真实 flow 复测待用户重试确认。

## 追加：chat 支持按调用指定 Agent 模式与模型（票 #199）

### Context

- `session_set_options` 已经支持会话级 `mode`（`read_only` / `workspace_write` / `full_access`，`null` 清除覆盖），模式写入 `session-meta.json` 的会话覆盖并由 `sync_session_policy` 同步到 `ApprovalBridge`；WebXUI / 输入框的“仅可查看 / 工作区内修改 / 完全权限”菜单就是这三个值。
- `session_set_options` 同时已支持会话级 `provider`、`model`、`reasoning_effort`（均为字符串或 `null`），模型选择写入同一会话覆盖，并由 `apply_session_model` 应用到当前会话；`provider` 必须在已配置 provider 中存在，`reasoning_effort` 必须属于所选模型声明的档位。
- `agent.chat` 的入参白名单只接受 `prompt`、`attachments`、`steer`、`interaction_responses`、`session_id`、`notify`、`callbacks`、`max_model_steps`；调用方（如 flow 节点、后台任务或脚本）若想直接指定截图中的模式，当前必须额外调用一次 `session_set_options`，且多传 `mode` 会报 `unknown argument: mode`。
- 模式是会话级持久状态，不是单次模型请求参数；运行中的空闲检查与并发限制位于 `chat` 启动回合前，启动回合后不应在回合中途改权限。

### Decision

- `agent.chat` 新增可选 `mode` 参数，取值与 `session_set_options` 一致：`read_only`、`workspace_write`、`full_access`，或 `null` 清除会话覆盖跟随默认。该参数在回合启动前写入会话覆盖并调用 `sync_session_policy`，因此本回合立即按新模式审批/限制；未传时保持原会话模式不变。
- `agent.chat` 同时新增可选 `provider`、`model`、`reasoning_effort` 参数（字符串或 `null`），解析、非空与 provider 存在性校验、`reasoning_effort` 与所选模型的匹配校验，以及 patch 合并规则全部复用 `session_set_options` 的现有语义；未传的字段保持原会话选择，`null` 按既有规则清除。应用后调用 `apply_session_model`，使本回合立即使用新模型/推理档位，并持久化到会话覆盖。
- 非法类型/取值返回与 `session_set_options` 相同的错误；会话正在运行（包括 `steer=true` 的运行中插话）时拒绝通过 `chat` 修改模式，避免在回合中途切换权限。忙碌拒绝、并发上限拒绝时不产生模式变更副作用。
- `mode`/模型参数只控制 Agent 权限模式与会话模型选择，不切换 Agent 预设（`standard` / `coding` 仍走 `preset_activate`）；`chat` 也不新增预设、`extra` 或 `context_profile` 参数。响应形状保持不变（`session_id` 等），调用方可继续用 `state.agent_mode`、`state.model_selection` 或 `session_set_options` 读取结果。

### Verification

- 在 `plugins/agent` 增加 `chat` 模式回归：带 `mode: "workspace_write"` 的调用后 `state.agent_mode` 为 `workspace_write`，后续轮次保持；`read_only` 立即拒绝写工具审批，`full_access` 立即允许工作区外访问；`mode: null` 清除覆盖回默认；非法值报错且不启动回合；运行中会话带 `mode` 的 `steer` 被拒绝且模式不变。
- 增加 `chat` 模型回归：带 `provider`/`model`/`reasoning_effort` 的调用后 `state.model_selection` 立即更新，模型请求使用指定模型，后续未传参数的轮次保持，`null` 清除回默认；空模型、未知 provider、非法推理档位报错且不启动回合；运行中会话带这些参数同样被拒绝。
- 复用 `session_set_options` 的现有模式用例；运行 `cd plugins/agent && cargo test --offline`、`node tools/size-lint.mjs`（既有违规不新增）、`git diff --check`。
- 验证结果（2026-12-30）：新增 3 个 `chat_options_tests` 用例通过；`plugins/agent` 全量 208 passed；`node tools/size-lint.mjs` 仍为既有 5 条超限、无新增；`git diff --check` 通过；已构建并替换安装本机 Agent 0.41.153（安装二进制与构建产物 SHA-256 一致）。
