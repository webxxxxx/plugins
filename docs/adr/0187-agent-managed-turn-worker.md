# ADR-0187：Agent managed-turn worker（flow Worker 协议、托管会话、问题/审批上抛与 prompt 资源固定）

- 状态：Accepted（2027-01-02）。本文是 [ADR-0186](0186-flow-task-source-and-webxui-agent-decoupling.md) §4、§5、§7 的 Agent 侧实现切片（票 `webxxxxx/plugins#276`），只覆盖 Agent 插件；WebXUI 接入/待办 UI/真实端到端迁移分别在 #277、#278、#279，不随本 ADR 宣称完成。
- 关联：plugin-manager [ADR-0083](https://github.com/webxxxxx/plugin-manager/blob/main/docs/adr/0083-durable-activity-and-work-ledger.md) 与事实文档 `docs/flow-semantics.md` §4.2/§4.3、`docs/plugin-bridge.md`、`docs/run-contract.md` §8；本仓 `plugins/agent/README.md`、`src/plugin/managed/**`、`plugins/agent/package/payload/prompts/**`。

## 背景与当前事实

### flow 侧（只读参考，plugin-manager main 333e18f0 已实现）

- `svcd.call` 的保留服务 `flow` 提供 `worker.register/claim/heartbeat/finish`（完整名 `flow.worker.*`）与 `requests.list/get/answer`；它不注册进服务表、管理工具或 flow target，按插件 principal 授权，`provider` 必须等于调用插件 id（`src/daemon/bridge.rs::handle_flow_worker_bridge`、`src/daemon/flow_worker/mod.rs`）。
- `worker.register {provider, capacity?}` → `{session_id, provider, capacity, lease_ms, heartbeat_ms}`。session 只在启动代次内有效；容量由宿主 `flow_worker_slots` 按 provider 夹取（未配置默认 4）；默认 lease 60 s、heartbeat 20 s。
- `worker.claim {session_id, request_id, max?}` → `{grants: [{attempt_id, work_unit_id, lease_id, fence, lease_expires_at_ms, provider, node, uses, binding: {provider, version, effect, idempotent, stream}, input?, input_blob?, input_preview?, worker_context?}], retry_after_ms?}`。claim 非阻塞；同一 `request_id` 在已发 grant 仍有效时返回同一组；每次新 grant 递增持久 `fence`；只授予 `binding.version` 与当前注册 provider 契约版本匹配的 Attempt。
- `worker.heartbeat {session_id, leases: [{attempt_id, lease_id, fence}]}` → `{leases: [{attempt_id, lease_id, fence, lease_expires_at_ms, cancel_requested}]}`。任一 lease 不匹配整次调用失败；租约过期、会话失效后心跳与 finish 都被拒绝。
- `worker.finish {session_id, attempt_id, lease_id, fence, status, output?, error?, request_group?, worker_context?}`，`status` 为 `completed` / `needs_input` / `failed` / `cancelled`。`needs_input` 必须携带一个 `question` / `approval` RequestGroup（requests 非空、id 在整个 run 唯一、同 WorkUnit 同时只能有一个打开组）；`finish` 可携带 `worker_context`，会写进 Attempt 并更新 WorkUnit（后续 Attempt 继承）；相同 session/lease/fence/内容幂等，不同内容或过期 lease 不改变状态。
- `flow.requests.answer` 一次回答整组：新 Attempt 的 `input` 固定为 `{"answers": {request_id: value}}`，`worker_context` 继承 WorkUnit；`submission_id` 幂等；关闭组/降级组的迟到答案拒绝。
- 恢复：`binding.effect == read` 或 `idempotent == true` 才自动重试；非幂等写失败、租约丢失、活动超时不会自动重跑，而是打开 `recovery` RequestGroup（`retry / fail / mark_success / cancel`）；`needs_input` 与回答不消耗重试预算（`src/flow/work/recovery.rs`）。
- flow worker 命令的错误帧只有 `-32000` + `error.detail` 文本（没有 `error.data.failure` 类别；见 `handle_flow_worker_bridge` 的 `error_frame(..., None)`），所以 Agent 侧必须按既有 detail 文本或显式类别双路分类。

### Agent 侧（本仓现状）

- 插件 id `agent`；能力清单在 `package/manifest.json` 与 `src/plugin/mod.rs::CAPABILITIES` 两处，`src/plugin/tests.rs::manifest_capabilities_match_plugin_capabilities` 检查 drift。manifest 的 capability `effect` 进入 flow `ResolvedBinding.effect`；写能力默认非幂等。
- 后台会话：`session_new active=false` / `chat session_id=...` 经 `resolve_chat_session` 把会话放进 `InnerState::background`，从不切换 active；`pump_run` 在回合结束把后台会话移出 `background` 并 close，transcript/元数据留在插件 data，下一次 chat 再 resume。
- question：`src/interactions/question.rs` 从 assistant 消息的受控 `question` 围栏解析结构化 `pending_interactions`（`interactionId` / `sourceMessageIndex` / `title` / `description` / `multiple` / `options` / `recommendation`）；回答经 `chat.interaction_responses` 校验来源消息后持久化到用户消息 metadata。
- 工具审批：核心在 `authorize_tool_call` 调 `ApprovalHandler::decide`；`ApprovalBridge` 现按会话策略（read_only 拒绝、full_access 批准、记住工具、会话/全局 `auto_approve`）后创建 UI 待审批 oneshot 等待 `approve` 能力/UI，超时拒绝。
- 持久化：`session-meta.json`（`SessionOverride`）、`active.json`、`session-catalog.json`、`sessions/`、`context/`、`jobs/`、`attachments/` 等都在插件 data 目录。
- prompt 目前由 WebXUI 模板渲染后经 `chat.prompt` 传入；Agent SPK 的 `package/payload` 只有 `skills` 与 `web`，没有 `prompts` 目录、prompt 版本固定或 flow worker 客户端。
- 文件规模门：`node tools/size-lint.mjs` 对 `plugins/agent` 生产行 ≤700、总行 ≤1200，存量白名单 `tools/size-budget.json`。当前 main 上已有与本票无关的超限失败（`agent.js`、`agent-panel-host.js`、`src/plugin/files.rs`、`core/src/tools/mcp_provider.rs`），本 ADR 不改变这些文件，也不把存量削减算进本票。

## 决策

### 1. flow Worker 客户端（Agent 后台线程）

1. 插件启动时（`main.rs` 在 `serve` 之前）调用 `AgentPlugin::start_managed_worker()`，由标准线程运行 worker 协调循环，复用既有 tokio `Runtime` 发起 `svcd.call`；测试/独立模式不自动启动，由测试显式启动。
2. provider 固定 `agent`。`worker.register` 不传 capacity，以 flow 返回的 capacity 作为本地并发上限（受宿主 `flow_worker_slots` 夹取，默认 4）；每个 grant 起一个 Attempt 线程，最多 capacity 个并发。队列、槽位、租约、fence、重试/恢复都由 flow 决定，Agent 不维护第二套流程状态。
3. claim 非阻塞轮询：无 grant 时按 `retry_after_ms` 退避（夹取 25–1000 ms），有活跃 Attempt 时至少每隔 `min(heartbeat_ms/2, 100 ms)` 醒来发送到期心跳。心跳按 lease 单独发送，避免一个过期 lease 让同批其他 lease 一起失败；响应更新本地 `lease_expires_at_ms` 与 `cancel_requested`。
4. finish 的重试：`Transport`/`TimedOut`/`Other` 等可重试错误用**同一份 payload** 退避重试（flow 按 session/attempt/lease/fence/payload 幂等）；`unknown_session` / `stale_lease` / `lease_expired` / `run_finished` / `conflicting_finish` 不再重试，标记该 Attempt 中断/作废。错误分类优先用 `PluginError::FailedWithClass` 的类别；真实宿主 flow worker 错误不带类别，退化为对既有 detail 文本（`worker session 不存在`、`lease 不存在`、`lease 已过期`、`lease/session/fence`、`已结束`、`finish 内容不一致`）的匹配。
5. 新增三个能力：
   - `managed_turn`（effect `write`）：仅作为 flow activity 的绑定契约能力（`uses: "managed_turn@<agent 版本主版本>"`，`bindings` 指向 `agent`）。宿主解析为写/非幂等，Agent turn 失败/租约丢失时 flow 不会自动重跑，而是进 recovery。直接调用只做输入预检与 prompt 解析（会写 prompt pin 快照），不创建会话、不启动回合。
   - `prompt_resolve`（effect `read`）：`{name, plugin?}` → `{ok, prompt: {plugin, name, version, sha256}}`，在解析时写入 prompt pin 快照。
   - `managed_status`（effect `read`）：返回注册状态、provider session/capacity、活跃 Attempt 租约与受管会话摘要，供运维/测试读取。
6. 本票不新增插件配置项；worker 始终在带宿主 peer 的生产入口启动。flow 服务不可用时协调循环退避重试并记录有节制的 warning，不影响直接 Agent 聊天。

### 2. WorkUnit 输入、worker_context 与输出契约

1. Agent 活动节点输入（`worker.claim` 的 `input`）约定：
   ```json
   {
     "prompt": {"plugin": "agent", "name": "managed-turn", "version": "0.41.153", "sha256": "<64 hex>"},
     "vars": {"task": "...", "ticket": "..."},
     "workspace": "可选：项目根内已存在目录（项目根相对或绝对）",
     "project": "可选：已登记项目名（缺省按 workspace 反查）",
     "preset": "可选：Agent 预设 id，如 webxui",
     "mode": "可选：read_only / workspace_write / full_access",
     "max_model_steps": 64,
     "title": "可选：托管会话标题",
     "stage": "可选：阶段名（如 triage/development）",
     "policy": {"version": 1, "gates": {}, "questions": {"stages": ["development"], "mode": "recommended"}, "tools": {"auto_approve": false}},
     "gate": {"id": "g1", "title": "G1 确认", "description": "...", "approve": "approve", "options": [{"id": "approve", "label": "确认"}, {"id": "rework", "label": "要求修改"}]}
   }
   ```
   `policy` 直接采用 WebXUI 领域数据 `auto_approval_for` 的形状（多余字段忽略）；`version`/`gates` 不参与 Agent 判定，门禁仍由 flow/WebXUI 管理。缺省：`preset` 用当前 active 预设；`workspace` 用项目根；`mode` 不写覆盖（等同 workspace_write 语义）；`max_model_steps` 默认 64（防止托管回合长循环，输入可覆盖）。`workspace` 必须位于已登记 Agent 项目根内（已登记的 `<project>/.worktrees/**` 子目录会匹配主项目）；由调用方在启动 flow 前登记，Agent 托管层不自动登记。WebXUI `delivery::start` 在启动新 run 前调用 `agent.project_open {path}`（见 ADR-0190 #285 修复事实）。
2. `worker_context` 由 Agent worker 维护为 `{"managed": {...}}` 快照：`session_id`、`prompt`、`workspace`、`project`、`preset`、规范化后的 `policy`、`gate`（ADR-0190 的强制 stage gate 配置）、`gate_approved`、`pending`（等待中的 Request 映射，仅 id/哈希/索引，不含大参数）与 `last_attempt`。每次 finish 带上完整快照；`worker.claim` 的 `worker_context.managed` 与本地 `data/managed-worker.json` 合并，快照优先提供 session/prompt/policy/pending（flow 是恢复事实源），本地状态优先提供 approval grant/remembered tools/attempt 记录；本地与快照的 gate 配置冲突时显式失败，不静默覆盖。
3. 回答 Attempt 的 `input` 是 flow 固定的 `{"answers": {request_id: value}}`；Agent 只从 `worker_context.managed.pending` / 本地状态取请求映射，不从正文猜答案归属。
4. `input` 为 `None` 且带 `input_blob`（flow 内联上限默认 8 KiB 时大输入走 blob）时，Agent 无法读取 run blob（flow 未向 Worker 开放 blob 读接口），本票明确 `finish(failed, class="input_blob_unavailable")`，不回退、不截断猜测。WorkUnit 输入应保持小（prompt 引用 + vars）。
5. 成功输出（`output`）为结构化对象：`{session_id, text, text_truncated, turn_id, turns}`。`text` 取本 Attempt 最后一个回合的最终 assistant 文本，超过 8,000 字符截断并置 `text_truncated=true`（完整 transcript 留在 Agent 会话），避免超过 flow 单事件 64 KiB 上限。失败 `error` 为 flow `RunError {class, detail}`；Agent 错误类别见 §5/§6。`needs_input` 不带 `output`。
6. ADR-0190 扩展：可选 `gate` 是强制 stage gate。模型回合结束且没有待答 question/approval 时，Worker 若尚未看到操作员批准，就上报 kind=gate 的 needs_input RequestGroup；批准/返工回答跨 Attempt、跨重启持久化在同一托管 session。无 `gate` 的 WorkUnit 行为与首期一致。

### 3. 托管会话与“一个 Attempt = 一个 turn”

1. `data/managed-worker.json`（原子写）记录 `work_unit_id → {session_id, workspace, project, preset, prompt, policy, status, pending, attempts, approval_grants, remembered_tools, ...}`。首次 Attempt 在后台新建会话（走 `open_background_session` 的同一路径：不设 active、可选独立预设核心、`tool_profile` 持久化、不发 transcript 通知）；后续 Attempt 用 `session_id` 经 `resolve_chat_session` 在后台 resume；答案/续问回合复用同一 session 与完整 history。
2. 每个 Agent Attempt 是一个 turn；`needs_input` 结束 Attempt、flow 释放槽；回答后 flow 创建的新 Attempt 在同一 session 新起一个 turn。Agent 在回合内能自动回答的 question 不算人工 Request（见 §4）：同一 Attempt 内用 `interaction_responses` 连续起下一 turn，最多 8 轮，超过则退回人工 `needs_input`。
3. 托管会话写入 `SessionOverride.managed` 标记（`work_unit_id`）；`sessions_list` 增补 `managed` 布尔字段；`find_empty_session_in_project` 跳过受管会话，避免被 active 新建会话复用；flow worker 从不让受管会话成为 active。
4. 受管会话在 Agent 面板中只读：公开 `chat` / `retry_turn` / `approve` / `cancel` 能力对带 `managed` 标记的会话明确拒绝（提示通过 flow 提交）；`state` / `session_view` / `pending_interactions` 等读取保持不变；`session_switch` / `session_delete` / 归档仍由操作员控制（终态 transcript 保留，删除/归档是清理动作）。未标记的旧会话/直接聊天/旧 pending 交互行为不变。
5. 受管回合使用独立的异步启动路径（`managed_start_turn`），复用 `resolve_chat_session`、`sync_session_policy`、`interactions` 校验、`pump_run` 落盘/索引/事件；不经过公开 `chat` 参数校验，不触发自动标题请求（标题在会话创建时按 `title` / 默认名写入），不受 `max_concurrent_sessions` 的“用户会话”名额限制（受管并发由 flow 槽位控制）；`running_session_count` 统计用户会话额度时排除受管会话。终态后保留会话日志与映射；flow 终态后本地只关闭内存会话。
6. 回合结果由 `pump_run` 的完成回调回传：`{status, turn_id, pending_questions（既有 interaction 索引的结构化结果）, final_text, error}`。pending question 只来自已注册 question 交互 kind 的结构化 `pending_interactions`，Agent worker 不自行扫描/解析模型正文，flow 只接收结构化 RequestGroup。

### 4. 自动审批与问题策略

1. 策略来源：工作单元输入 `policy`（WebXUI 项目级 `auto_approval` 领域数据）+ `stage`，在首次 Attempt 规范化后固定进 `worker_context.managed.policy`，后续 Attempt 沿用。`tools.auto_approve` 缺省 false；`questions.mode` 缺省 `recommended`；`questions.stages` 缺省空（空即不自动回答；`triage` 不在既有五阶段列表中，分诊问题不参与自动审批的既有策略保留）。
2. 工具审批判定顺序（在 `ApprovalBridge::decide` 内）：
   - 既有会话策略先行：`read_only` 拒绝写工具、`full_access` 批准、已记住工具、会话级/全局 `auto_approve` 批准；这些旧行为不变。
   - 受管会话接着进入 `ManagedApprovalGate`：`policy.tools.auto_approve == true` → 批准；已知写文件工具（`write_file` / `edit_file` / `create_file` / `save_file` / `patch_file` / `apply_patch` / `append_file` / `str_replace`）且参数路径在会话工作区内 → 批准；命中操作员回答产生的 grant（`tool_name` + 规范化参数 JSON 的 SHA-256）→ 消耗该一次性 grant 并批准；命中 `remembered_tools` → 批准；否则记录待人工审批、取消当前 turn、返回 Deny（核心会落一条拒绝审计），Attempt 以 `needs_input` + `approval` RequestGroup 结束。
   - 人工审批不进入 `ApprovalBridge.pending` / `pending_approvals` / UI 审批卡片，流程待办只有 flow Request；回答后下一 turn 的 prompt 包含审批结果，批准写入 grant（`remember=true` 则记住工具名），模型重新发起同一调用时自动批准。（#289/ADR-0194 修订：托管 gate 等待时返回 `Defer` 而非拒绝错误；批准后 worker 按审批时的原参数直接重放原顶层工具调用，模型不再重新生成参数；无法重放的场景保留本条的精确 grant 回退路径。）
3. 问题判定：
   - 回合正常完成且索引里有未回答 question 时：若 `questions.mode == "recommended"`、`stage` 非空且在该策略 `stages` 列表内、且**本轮全部** question 都有合法推荐（selected 非空、都是当前选项 id、单选恰好 1、多选 ≥1）→ 自动构造 `interaction_responses` 并在同一 Attempt 起下一 turn；否则全部 question 进入一个 `question` RequestGroup（含 `recommendation` 作为 schema 的 `default` 注解与 description 提示，等待人工）。
   - 任一 question 缺推荐/推荐非法/阶段不允许/没有 stage → 整个问题组转人工，不部分自动回答。
   - 带人工审批的 turn 一律 `needs_input`（即使同轮也有 question）；question 与 approval 合并进同一个 `RequestGroup`（kind：含 approval 则 `approval`，否则 `question`）。
4. 受管 gate 以 `SessionId` 注册在 `ApprovalBridge`；子代理会话的审批请求按 `root_session_id` 找到同一个 gate。Attempt 结束移除 gate。

### 5. Request / RequestGroup 与回答映射

1. 一次 `needs_input` finish 最多一个 RequestGroup：`id = "group-<attempt_id>"`；组内请求 id 为 `<attempt_id>-q<n>`（question）或 `<attempt_id>-a<n>`（approval），在整个 run 内唯一；`deadline_ms` 不设置（人工 Request 默认不超时，超时策略留给 flow 定义）。
2. question Request：`kind=question`，`title` = 题目 title；`description` = 题目 description（截断）+ 选项表（id + label，label 截到 200 字符）+ 推荐说明，整体截到 4,000 字符；`schema` 为共享表单子集：
   ```json
   {"type":"object","additionalProperties":false,"title":"<题目>",
    "properties":{
      "selected":{"type":"array","items":{"type":"string","enum":["<选项 id>", "..."]},
                  "maxItems":1,"default":["<推荐 id>"]},
      "freeText":{"type":"string","title":"自由填写","maxLength":4000}
    }}
   ```
   （多选不设 `maxItems=1`；无推荐不写 `default`；“至少选一项或填文字”由共享 schema 子集无法表达的语义在 Agent 回答校验里执行。）
3. approval Request：`kind=approval`，`title` = `批准工具调用：<tool_name>`；`description` = 工具名 + 参数 JSON 预览（截到 4,000 字符）；`schema`：
   ```json
   {"type":"object","additionalProperties":false,"required":["decision"],
    "properties":{"decision":{"type":"string","enum":["approve","deny"],"title":"决定"},
                  "remember":{"type":"boolean","title":"记住本工作单元授权"},
                  "note":{"type":"string","title":"备注","maxLength":2000}}}
   ```
4. 等待期间 `pending` 映射写进本地状态与 `worker_context.managed.pending`，只保存：请求 id/kind、question 的 `interaction_id` 与 `source_message_index`、approval 的 `tool_call_id`/`tool_name`/参数规范化 SHA-256/参数预览（不保存大参数全文）。
5. 回答 Attempt：`input.answers` 必须恰好覆盖映射里的全部请求、无未知键；question 值解析为 `selected`/`freeText` → `InteractionResponse`，经既有 `validate_against_messages`/`model_prompt` 校验并持久化 metadata；approval 值解析 `decision`/`remember`/`note`，批准写 grant/remembered tools，并生成给模型的审批结果说明文本。任何缺失、未知键、空答案、类型/选项/重复提交校验失败 → `finish(failed, class="invalid_answers"|"invalid_policy"|"managed_state_missing")`，由 flow 的 recovery 流程处理；不静默忽略或部分提交。重复 `submission_id` 的回答由 flow 幂等拒绝/返回原结果，不会创建第二个 Attempt，Agent 不会重复起 turn。
6. 结构化回答示例：question 的 answer 是 `{"selected":["a"],"freeText":"..."}`；approval 的 answer 是 `{"decision":"approve","remember":false,"note":"..."}`。

### 6. Prompt 资源与版本固定

1. Prompt 资源位于插件 SPK 的只读 `package/payload/prompts/<name>.md`（Agent 插件新增 `payload/prompts/managed-turn.md` 作为标准托管回合起始模板）。引用 `{plugin, name, version, sha256}`：`name` 为文件名去掉 `.md`（可传 `.md`，规范化为 stem；只允许 ASCII 字母数字与 `_`/`-`/`.`，不含路径分隔符）；`plugin` 本切片只接受当前插件 `agent`，其它插件 id 明确失败 `prompt_plugin_forbidden`（跨插件 prompt 读取与权限不在本票，WebXUI 自己的 prompt 仍由 WebXUI 插件渲染/携带，见 ADR-0186 §7.4）。
2. `prompt_resolve` 读取当前 SPK `prompts/<name>.md`，以 `env!("CARGO_PKG_VERSION")` 为插件版本，算 SHA-256，并把内容按内容寻址写入 `data/prompts/<plugin>/<name>/<version>/<sha256>.md`（prompt pin 快照），返回 `{plugin, name, version, sha256}`。WorkUnit 建立/起跑时调用方必须把这个引用嵌入 `input.prompt`；本票不提供 prompt 编辑器/管理服务。
3. Worker 解析固定引用：先读 pin 快照并校验 SHA-256；快照不存在时才看当前 SPK 文件，且必须同时满足“当前插件版本 == ref.version”和“当前文件 SHA-256 == ref.sha256”，通过后补写快照。否则明确 `finish(failed)`：`prompt_missing`（文件/快照缺失）、`prompt_version_mismatch`（版本不符且无快照）、`prompt_hash_mismatch`（同版本内容哈希不符）；绝不回退到当前文件或改名/改版本。升级插件后旧 WorkUnit 继续从 pin 快照解析，不受新版本影响；快照丢失且当前版本/哈希不符时旧 WorkUnit 明确失败。
4. 模板渲染只支持 `{{name}}` / `{{a.b}}` 变量（从 `input.vars` 的字符串值或嵌套对象取值，非字符串按 JSON 紧凑文本渲染）；缺失变量明确失败 `prompt_variable_missing`；不支持循环/条件等其他模板语法。`prompt_resolve` 返回的 `version`/`sha256` 是固定点；升级插件后新 WorkUnit 得到新引用，旧 WorkUnit 的引用不变。
5. 每次 Attempt（含回答、恢复重试）都先按引用解析/校验 prompt（首次 turn 才渲染模板），失败即显式 `finish(failed)`，不运行模型。

### 7. 恢复、租约与“不盲目重跑”

1. `data/managed-worker.json` 的每个 Attempt 记录 `{state: running|finished|interrupted, turn_id?, outcome?, started_at_ms, ended_at_ms, ...}`。Attempt 开始前写 `running`，启动 turn 后记录 `turn_id`；收到 finish 成功（或有授权的终态结果）写 `finished`；租约丢失/会话失效/worker 重启时写 `interrupted`，不向 flow 发送伪 finish（旧 session/lease 会拒绝）。
2. 协调线程在注册成功后以及收到 `unknown_session` 时调用 `mark_running_interrupted`：把所有 `running` 的本地 Attempt 标记为 interrupted，置本进程活跃 lease `lost=true` 并取消本地 turn；新 worker session 不会自动领取旧 WorkUnit 的同一 Attempt（flow 也不会授予旧 lease）。
3. 当 flow 后来为某 WorkUnit 创建新 Attempt（只可能是回答、操作员 recovery retry 或按绑定规则自动重试）：
   - `input.answers` → 按 §5 回答；
   - 该 WorkUnit 有 `interrupted` Attempt 且上一个 turn 的 transcript 末尾已是完整 final assistant 消息（`read_recent_records` 中该 turn 最后一条有效记录是无 tool_calls 的 assistant `Message`，无该 turn 的 `Error`）→ **从 transcript 恢复**：不调用模型；有待答 question 则组 `question` RequestGroup 走 `needs_input`，否则直接 `completed` 并输出该 final 文本；
   - 否则（turn 中途中断/有未完成 tool_calls/错误）→ 不重发原始 prompt；在同一 session 新起 turn，输入为固定的“恢复续跑”指令（要求先检查会话记录、工作区与 git 状态、不要重复已产生副作用的操作，再继续任务），把是否安全继续的判断交给模型并保留完整 transcript；
   - 上一个是已 `finished` 的干净失败（非中断）时，flow 的 recovery retry 走 `retry_last_step` 重试最后失败模型步骤，不重复追加用户消息；没有 turn_id 的早期失败才按输入正常重跑。
4. 恢复/回答/续跑全部复用同一托管 session（`managed-worker.json` + flow `worker_context`），不新建第二会话；映射存在但 catalog 中没有该会话 → 明确 `managed_session_missing`；映射和快照都缺失的回答 Attempt → `managed_state_missing`。
5. 心跳 `cancel_requested` 或 flow run 取消时：Attempt 线程取消本地 turn，`finish(status="cancelled")` 收尾（只有 cancelled 能被取消后的 flow 接受）；本地收到 `lost`/过期则取消并放弃 finish，记录 interrupted。操作员用 flow run cancel 取消 WorkUnit 会关闭 pending Request 并让 Agent 取消当前 turn；Agent 自己的公开 `cancel` 对受管会话拒绝（避免绕过 flow 把 WorkUnit 误置为 cancelled）。

### 8. 范围外（本票不做）

- 不做 WebXUI 接入、flow 定义迁移、Request/恢复待办 UI（#277/#278/#279）。
- 不做 prompt 编辑器/管理服务、跨插件 prompt 读取/权限、prompt 模板的循环/条件渲染。
- 不实现 flow 引擎侧任何语义、不改旧 flow/2.0 同步节点、不读 flow run blob、不提供面向用户的 HTTP/UI 入口。
- 不改变直接 Agent 聊天、旧 `pending_interactions` / `pending_approvals` / `approve` / active session 行为（受管会话标记的例外见 §3.4）。

## 验证方式

- 单元/集成测试（`plugins/agent`，新测试文件 `src/plugin/managed/tests/**` + 既有测试）用进程内假 flow worker 服务（实现 register/claim/heartbeat/finish/请求回答的队列、槽位、租约、fence、幂等语义）和本地 OpenAI SSE mock 模型覆盖：
  - managed-turn 领取/完成；turn 中途 `needs_input` 问题/审批 → flow 结构化 RequestGroup；回答后同一 session 下一 turn；重复 finish/回答与迟到 lease 的幂等/拒绝行为；
  - 租约过期/重启不自动重跑、transcript 恢复与恢复续跑；cancellation；
  - 自动审批（项目 `tools.auto_approve`、工作区内安全写、grant/remember）与推荐答案自动回答（stage 列表、缺推荐退回人工）；
  - prompt 版本/hash 固定、升级不影响旧 WorkUnit、缺失/版本不符/哈希不符明确失败、模板变量缺失失败、`prompt_resolve` 快照；
  - 至少 4 个并发 Agent Attempt 经假 flow 队列/槽位/租约/心跳验收；真实模型对照按既有 live eval 记录方式留作后续（不阻塞本票单元验收）；
  - 旧聊天路径回归：既有 Agent 测试套件全部运行。
- 命令与计数在实现完成后回填到本 ADR 的“验证结果”和票面。

## 后果与未决项

- flow 侧要接入真实 Agent 活动，WebXUI 必须先把 prompt 资源放进 Agent SPK（或后续扩展跨插件 prompt 解析）并把固定引用写进 activity 输入；本票只锁定 Agent 侧协议与实现。
- 冻结 prompt 快照会占用插件 data 目录；清理策略（只在操作员清理或会话删除时）留给运维/后续票。
- Worker 输入大对象无法读 flow blob 的限制需要 flow 侧后续开放 blob 读或约定输入只放引用；本票显式失败。
- 受管会话的“Agent 面板只读”目前是 API 级拒绝（`chat`/`retry_turn`/`approve`/`cancel`），前端只读展示与 flow 跳转由 #278/WebXUI 接入完成。
- 假 flow 测试不替代真实宿主端到端；真实宿主两并发任务（含问题回答与恢复）与 >=4 并发 Agent Attempt 留待 #279 按 ADR-0186 验收标准回填。

## 实现事实与验证结果（2027-01-02）

- Agent 侧代码落在 `plugins/agent/src/plugin/managed/`：`worker.rs`（flow 协调循环、心跳/finish 重试、`managed_turn`/`managed_status`）、`turn.rs`（`managed_start_turn` 与公开 turn 交接）、`attempt.rs`（Attempt 输入/prompt/策略/恢复分支）、`runner.rs`（turn 循环、取消、finish 收尾）、`recovery.rs`（transcript 恢复判定）、`session.rs`（后台托管会话创建）、`requests.rs`（结构化 question/approval → RequestGroup 与回答解析）、`gate.rs`（审批 gate）、`policy.rs`（项目策略/安全写/推荐判定）、`prompt.rs`（SPK prompt 解析、pin 快照、变量渲染）、`protocol.rs`（grant/错误分类/finish 参数）、`state.rs`（`managed-worker.json` 与 worker_context 快照）。测试在 `src/plugin/managed/tests/{support,cases}.rs`（假 flow + 本地 OpenAI SSE mock 模型）。
- 公开能力新增 `managed_turn`（effect `write`）、`prompt_resolve`（read）、`managed_status`（read）；`package/manifest.json` 与 `CAPABILITIES` 同步，`manifest_capabilities_match_plugin_capabilities` 通过。SPK 新增只读 `package/payload/prompts/managed-turn.md`。
- 插件启动入口 `src/main.rs` 现在持有 `Arc<AgentPlugin>` 并以 `AgentService` 交给 `serve`；启动顺序为 `start_host_event_listener` → `ensure_deferred_host_tools` → `start_managed_worker`。后台协调线程只持 `Arc<AgentPlugin>`，不阻塞宿主协议线程。
- `data/managed-worker.json` 记录 WorkUnit → session/prompt/policy/pending/attempts/approval grant；`session-meta.json` 的 `SessionOverride.managed` 标记受管会话，`sessions_list` 暴露 `managed` 与 `managed_work_unit_id`；`running_session_count_excluding` 把受管会话排除在用户 `max_concurrent_sessions` 名额之外。
- 补充事实：Agent 每次 Attempt 先按固定引用解析 prompt（含回答/重试 Attempt），首次 turn 才用 `input.vars` 渲染；未提供 `vars` 时按空对象渲染。`managed-worker.json` 损坏按空状态告警恢复（不删除文件）；`input_blob` 仅存在时显式 `input_blob_unavailable`。finish 传输失败按 0/150/400/900 ms 四次相同 payload 重试；`turn_id` 从 `managed_start_turn` 显式返回并记录。
- 评审修复（2027-01-02）：回答 Attempt 被中断后 flow recovery retry 继承 `{answers}` 时，先查 transcript 的 interaction responses 与上一条 Attempt 的 `answer_group`/状态，已消费的回答不再重复提交（新增 `interrupted_answer_attempt_does_not_resubmit_answers`）；claim 响应丢失后保持同一 `request_id` 重试，假 flow 真正按 request_id 幂等返回已提交 grant（新增 `claim_response_loss_reuses_the_request_id_and_recovers_the_grant`）；安全写判定改为 canonicalize 最深既有祖先再比较工作区根，拒绝工作区内符号链接/挂接点越界（新增 policy 测试）；托管 worker 增加可停止线程与测试 drop 清理；移除未使用导入与死代码字段。
- 验证命令与结果（worktree `feat/276`，基于 74d4f14；嵌套 worktree 中 `cargo` 临时需要 `plugins/agent/Cargo.toml` 末尾空 `[workspace]` 才能识别独立工作区，验证后已还原；未提交 Cargo.toml/Cargo.lock 改动）：
  - `cargo test --offline --bin agent -- --test-threads=1`：**243 passed / 0 failed**（含 `managed::tests` 13 项与 policy 符号链接测试 1 项；既有回归通过）。
  - `cargo test --offline --bin agent managed::tests -- --test-threads=1`：**13 passed / 0 failed**。覆盖：prompt 固定/升级/缺失与模型不调用；question 结构化 Request → 回答同 session 下一 turn → 重复回答幂等；推荐答案自动回答与缺推荐/分诊回到人工；approval 自动审批、人工批准 grant、拒绝、工作区安全写；重启/租约过期不自动重跑与恢复续跑；回答 Attempt 中断后 recovery retry 不重复提交答案；claim 响应丢失同 request_id 恢复 grant；transcript 完整回复不重跑模型恢复；finish 传输重试同 payload 与 flow cancel；≥4 并发槽位/租约/心跳；受管会话后台化、active 会话不被切换与直接 chat/cancel 拒绝。
  - `cargo check --offline`：通过（仅既有/新增 dead_code 警告）。
  - `node tools/size-lint.mjs`：新增/修改文件均在 700/1200 预算内；仓库仍失败于 main 上既有的 5 条超限（`core/src/tools/mcp_provider.rs`、`package/payload/web/agent-panel-host.js`、`package/payload/web/agent.js` ×2、`src/plugin/files.rs`），本票未改这些文件。`managed/**` 每个生产文件 ≤ 508 行。
  - `plugins/agent/core` 未改动；全量 core 测试在本机环境有 2 项与本票无关的失败（`tests/background.rs::exec_foreground_slow_call_auto_backgrounds_and_settles` 的 `cmd /C ping` 退出 1；`tests/context.rs::active_state_reinjects_paths_skills_notes_and_survives_resume` 的 notes 路径断言），其余 core 用例通过；未在 ADR 中把这些当作本票通过项。
- 未执行/不在本票：真实 plugin-manager flow 宿主端到端、真实模型 live 对照、WebXUI 接入与 Request/恢复 UI、跨插件 prompt 读取。它们仍是 #277/#278/#279 的验收项。
