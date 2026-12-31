# ADR-0181：工作台票据排序、串行消息回显、自带 UI 发布与 AI 失败恢复修复

- 状态：Accepted（2027-01-01）
- 关联 issue：#266
- 关联 ADR：ADR-0015（工作台 UI）、ADR-0032（失败恢复入口）、ADR-0035（票据重试复用 retry_turn）、ADR-0124（交互回答回合开始刷新 transcript）、ADR-0133（手动发布项目路由）、ADR-0160（串行开发共享会话）、ADR-0180（自带 UI）
- 关联代码：`plugins/webxui/src/workbench/{mod.rs,dev.rs,release.rs,agent.rs,tests.rs}`、`plugins/webxui/src/main.rs`、`plugins/webxui/src/{publish.rs,workspace_publish.rs}`、`plugins/webxui/package/manifest.json`、`plugins/agent/src/plugin/{pump.rs,chat.rs}`、`plugins/agent/src/plugin/session_addressing_tests.rs`、`plugins/agent/package/payload/web/agent.js`。

## 背景与现场事实

1. **开发票据列表按字符串排序，数值顺序错误**
   - `plugins/webxui/src/workbench/mod.rs::tickets_list` 目前把每张票拼成 `"{effort}:{id}"` 字符串再 `sort_by`。因此同一 effort 下 `#1, #10, #2, #3, #4` 会按字典序出现，而不是 `#1, #2, ..., #10`。
   - UI `workbench-workitems.mjs::renderWorkItems` 只按后端返回顺序渲染，不重新排序；问题在服务端列表排序。

2. **串行开发后续票据的用户消息不在实时界面显示**
   - `plugins/agent/src/plugin/chat.rs::chat_inner` 对普通 `chat` 会把 prompt 作为新的 user 消息持久化。WebXUI 串行开发（ADR-0160）后续票复用同一 `session_id`，派发时走 `agent.chat {session_id,prompt}`，不经过 Agent 页面的本地乐观发送路径。
   - `plugins/agent/src/plugin/pump.rs` 只在 `refresh_transcript_on_start == true` 时，在 `AgentEvent::TurnStarted` 后推送包含新 user 消息的 `transcript`；该标记目前只在 `interaction_responses` 非空时打开（ADR-0124），普通 `chat` 即使已经持久化了新 user 消息也不会在回合开始时推送 transcript。
   - Agent 前端 `agent.js` 的 `transcript` 处理器会立即用权威消息重绘；`turn_started` 事件本身只刷新头部。于是外部 `chat` 追加的 user 消息要等到 `turn_done` 或刷新页面后才出现。现场表现为首条消息（页面初始加载时已存在）可见，后续串行票消息不可见，刷新后出现。

3. **自带 UI 项目与串行 worktree 被“0 页”发布检查拦截**
   - 现场任务 `bg-1798733551988-3`、`bg-1798733604560-4`、`bg-1798733671047-5`、`bg-1798733674518-6`、`bg-1798733687337-7` 均为 `workbench.publish` failed，错误同为“工作区发布检查未通过：项目没有可导出的页面：请先新建页面”。错误文本只来自 `publish::plan`，由旧 `workspace_publish::assemble` 调用。
   - GridCraft `proj-07f1dfd86473` 是 `kind=complex`、`self_hosted_ui=true`、`headless=false` 的标准 spk 项目；主工作区与 `.worktrees/gridcraft-req-0001-serial-session` 都有 `.workbench/project.json` 和 `package/payload/web/index.html`，按 ADR-0180 不创建 Svelte 页面是预期状态。
   - `main.rs::publish_workspace` 只有 `project_for_publish_workspace` 返回已登记 complex 项目时才进入标准 spk 分支；`release.rs::project_for_publish_workspace` 目前只接受项目主工作区（路径规范化后相等）。串行开发的 Agent 在共享 worktree 内工作并传入该 worktree 路径时必然落入旧装配，随后被页面数检查拒绝。
   - `publish_plan` 的 workspace 分支无论工作区是否已登记复杂项目都走 `workspace_publish::assemble`，没有复用 `id` 分支的复杂项目标准计划；因此对 0 页的 `self_hosted_ui` 项目做发布前检查同样必报该错误。
   - 发布相关 manifest `inputSchema` 未声明 `publish_workspace`/`publish` 已接受的 `project_id`、`pending_id`，`publish` 也未声明 `packaging`、`frontend`，`publish_plan` 未声明 `project_id`；通过宿主工具目录调用时这些字段不在显式契约内。
   - 诊断时直接经插件接口以“主工作区 + project_id + packaging=composite”和“不存在的 pending_id”探测，当前已安装进程可以进入标准分支；以 worktree 路径仍会落入旧装配。说明项目解析必须覆盖“串行 worktree / `.workbench/project.json` 指向的已登记项目”，不能只依赖项目主工作区路径相等。

4. **待办选择“交给 AI 分析/修复后重试”后 Agent 没有动作**
   - `plugins/webxui/src/workbench/dev.rs::ticket_fail` 创建的 `agent.failure` Decision 有 `retry/ai/back/cancel` 四个选项；`mod.rs::handle_failure_decision` 把 `retry` 与 `ai` 都只处理为“重排队票据并恢复 dev-run”，没有为 `ai` 生成任何新的用户提示，也没有和普通重试区分。
   - 现场 execution `exec-8914d5f240ec`（票据 10）有 `started_at_ms`、`dispatched=false`、`dispatch_attempts=17`、`last_dispatch_error="agent.retry_turn 失败：没有可重试的用户输入 (implementation_error, code -32000)"`。`dev.rs::execution_has_prior_dispatch` 只看到 `started_at_ms` 就选择 `retry_turn`。
   - Agent 会话 `session-1798731318571463203` 的 `session-meta.json` 中 `user_prompts` 共 11 条，最后一条为 `""`；`turn_durations` 也是 11 项。交互回答回合的 `original_prompt` 为空，`chat_inner` 成功启动回合后仍把空 prompt 写入 `user_prompts`（ADR-0124 为界面显示交互摘要而允许空 prompt）。
   - Agent `chat.rs::retry_turn` 只检查 `user_prompts.last()` 与附件是否非空；最后一条空 prompt 导致实际存在用户消息历史时仍返回“没有可重试的用户输入”。因此用户选择 `ai` 后 dev-run 只会反复 `retry_turn` 失败直到达到派发次数上限，Agent 没有任何新回合。
   - 即使 `retry_turn` 成功，`ai` 选项也没有按标签含义要求 Agent 分析失败原因；需要显式区分“续接失败步骤”和“带失败原因开启新的 AI 分析/修复回合”。

## 决策

1. **票据编号数值排序**
   - `tickets_list` 保留先按 `effort` 分组排序；同组内解析 ticket id 的无符号整数，按数值升序；两边都能解析时数值相等再按原字符串稳定排序；无法解析为整数的 id 与数字 id 一起按稳定字典序回退，不丢弃任何票据。
   - 不改 tracker/Deck 的票据写入顺序，也不要求前端重新排序；`wb_tickets_list` 返回顺序即为工作台展示顺序。

2. **普通 chat 回合开始也推送权威 transcript**
   - 移除 `pump_run` 中“只有交互回答回合才在 TurnStarted 刷新”的限制：所有会持久化新 user 消息的 `chat`（`retry=false`）在收到 `TurnStarted` 后都发送带 `running:true` 的 `state` 与 `transcript`，使 WebXUI 串行后续票、外部调用和其他非页面乐观发送路径都能即时显示新用户消息。
   - `retry_turn` 不追加新 user 消息，不开启该刷新；本地输入仍可乐观显示，收到权威 transcript 后按持久化消息替换，客户端 `transcript` 处理逻辑不变。
   - README/ADR-0124 补充该语义；保持“TurnStarted 在 user 消息持久化之后”的 agent-core 契约。

3. **自带 UI 与串行 worktree 发布统一进入标准 spk 分支**
   - `project_for_publish_workspace` 扩展解析：
     1. 精确匹配已登记 complex 项目主工作区（保持现行为）；
     2. 显式 `project_id` 指向 complex 项目时，接受该项目的 linked git worktree；
     3. 未显式给 id 时，允许通过 worktree 的 `.workbench/project.json` 中项目 id（或同仓库 git common-dir）反查已登记 complex 项目。
     校验 linked worktree 必须确有 `.git` 且与项目主工作区同属一个 git common-dir，避免把主工作区内的普通子目录误认成 worktree。
   - `publish_workspace` 的 standard 分支以调用方传入的 workspace 作为**源码构建目录**（worktree 快照），但发布元数据、pending 记录、上一版本和完成后票据列表写到**已登记项目主工作区**；这样从串行 worktree 发布会在 `wb_releases_list` 的项目发布历史中留痕，不会只在 worktree 下落一份孤立记录。显式 `pending_id` 仍从项目主工作区记录解析并物化提交源码。
   - 发布结果保留兼容语义：`workspace` 仍是调用方传入的源码路径；新增 `releaseWorkspace` 指向项目主工作区（主工作区发布时两者相同），避免改变既有 `workspace` 字段消费者。
   - `publish_plan` 的 workspace 分支先解析已登记 complex 项目（含 linked worktree）；命中后使用标准项目的元数据计划（无 Svelte 页面检查），仅未登记工作区继续旧 `workspace_publish::assemble` 兼容路径。`self_hosted_ui` 与普通标准项目同样只要求 manifest/自带 UI 产物，不要求 `webxui/pages/*.svelte`。
   - `publish_workspace`/`publish`/`publish_plan` 的 manifest schema 显式声明 `project_id`、`pending_id`、`packaging`、`frontend`、`platform` 等实际接受的参数；标准分支调用 `publish_app` 时传递 `frontend`，避免声明参数被宿主工具路径丢弃或忽略。旧 composite 装配对未登记工作区仍保留页面检查，避免把真正无页面的旧工程误发。

4. **失败恢复区分 retry 与 AI 分析，并修复空 prompt metadata**
   - `handle_failure_decision` 为 `ai` 在对应票据 execution 上记录一条待派发的 `recovery_prompt`，内容包含项目/需求/票据编号与标题、上游失败原因，并要求 Agent 分析后修复项目侧可修复问题、继续完成该票；租户/平台工具报错仍遵守“不要逆向已安装插件内部、写明证据”的约束。
   - `dispatch_ticket` / `work_item_implement` / `ticket_start` 读取该字段：有 `recovery_prompt` 时强制使用 `agent.chat`（新 user 消息，不传 retry_turn）；派发成功后清除。`ai` 因此必然启动一个新回合，而不是只重排队。
   - 普通 `retry` 仍优先 `retry_turn`；若 Agent 返回“没有可重试的用户输入”，WebXUI 回退为新 `chat` 并发送当前票据渲染 prompt，记录实际派发模式，避免历史遗留会话永远卡死。`back`/`retry` 覆盖清理旧的待派发 recovery prompt。
   - Agent `retry_turn` 的“有用户输入”判断改为检查会话持久化的 user 消息（`session_log_stats.total_user_messages > 0` 或等价历史事实），不再把空显示 prompt 当成无用户输入；交互回答回合的空 prompt 只用于界面摘要显示，不再阻断重试。交互回答启动回合仍保留已有 transcript 刷新。
   - 新增 execution 字段 `recovery_prompt`、`last_dispatch_mode`（或等价审计字段）并在成功派发/完成时清理；不改变 Decision 选项与 flow 节点语义。

5. **验证方式**
   - Rust 单测：tickets_list 混合 `1,2,10` 与非数字 id 数值排序；`project_for_publish_workspace` 对主工作区、linked worktree、同名子目录/缺失目录的接受与拒绝；`publish_plan` 辅助标准计划对 0 页 `self_hosted_ui` 返回 ok；`ai` 解决后通过 dev-run 实际调用 `chat`（带 recovery prompt）且不调用 `retry_turn`；`retry_turn` 无可重试输入时回退 chat；保留既有 retry_turn 不重复 chat 的测试。
   - Agent 测试：普通 `chat` 的 TurnStarted 触发 transcript 刷新策略；交互回答仍刷新；`retry_turn` 在最后 user_prompts 为空但历史存在用户消息时可重试且不新增 user 消息。
   - JS/真实宿主：工作台 UI 单测；用 Edge/Playwright 验证项目设置与发布弹框；真实宿主对 GridCraft 只读检查 `wb_tickets_list` 数值顺序和 `publish_plan` 不再报 0 页；创建临时 `self_hosted_ui` 项目验证 worktree/主工作区发布计划与（可用时）临时本地目标发布；Agent UI 外部 `chat` 追加后续 prompt 时在回合结束前显示新用户消息；验证过程清理临时项目、会话、任务与工作区，保持用户 GridCraft 数据不变。

## 取舍与边界

- 排序只解决列表展示顺序，不改变票据创建/编号规则；非纯数字 id 保持字典序，避免强行业务编号。
- 回合开始 transcript 刷新会让每个普通 chat 多发一帧当前尾部消息（已有 128KB 首屏预算和截断），换来外部消息即时可见；不新增轮询。
- linked worktree 发布把源码快照与项目发布历史分开处理，不合并/切换分支，也不改 pending 记录的提交来源；主工作区仍是项目元数据与 release 历史的唯一事实源。
- 不修改 `publish::plan` 对旧未登记工作区的页面检查；不为自带 UI 生成占位 Svelte 页面。未登记且没有 `.workbench/project.json` 的任意工作区仍不能伪装成自带 UI 标准项目。
- AI 恢复仍通过现有 dev-run/票据机制，不绕过票据状态、验证、提交与 flow；`ai` 不等于自动修改用户代码，只是明确发送带有失败上下文的新的 Agent 回合。
- 不要求重建 template core（除非验证发现嵌入提示词/打包帮助变化）；Agent 与 WebXUI 需要分别构建安装。

## 验证结果（2027-01-01，分支与 main）

- 自动检查：WebXUI 完整 Rust 单测 `--test-threads=1` **282 passed**（新增数值排序与混合 id 回退、linked worktree 解析、0 页 `self_hosted_ui` 标准发布计划/workspace 路由、AI recovery 强制新 chat、`retry_turn` 无可重试输入回退 chat、需求 id 进入 recovery prompt 等）；Agent 完整单测 **227 passed**（新增协议级 `ordinary_chat_pushes_turn_started_transcript_before_turn_done`，通过 `serve_on` 的真实 `notifications/message` 流断言普通 chat 在 `turn_done` 前推送含新 user 消息的 running transcript；新增空显示 prompt 仍可 `retry_turn` 回归）；工作台 UI **64 passed**；`node --check` 通过；`git diff --check` 通过；`size-lint` 仍仅既有 5 条违例、无新增。
- 双轴审查（Standards + Spec）首轮发现的问题已全部处理：混合数字/文本 id 改为原串字典序回退；recovery 字段清理集中为 `clear_recovery_fields`，Agent user 消息查询抽为 `session_has_user_messages`；新增真实协议级 transcript 测试和注册自带 UI 项目发布计划路由测试；recovery prompt 增加 `requirement_id`；AI 恢复找不到可写 execution 时返回错误而不是静默降级为 retry；发布结果保留 `workspace` 并新增 `releaseWorkspace`。复核无剩余硬性/规格问题；`execution_dispatch_choice` 的 `(bool, String, &str)` 仍是已记录的非阻塞判断性代码味道（行为有测试覆盖）。
- 真实宿主（分支，Agent/PID 15568、WebXUI/PID 1468；最终分支产物 Agent SPK **12,331,008 B** sha256 `e1e97636…738a5db0`，WebXUI SPK **13,301,760 B** sha256 `2a088cbc…8c809a44`，安装二进制哈希分别与分支构建一致）：
  - GridCraft 只读检查：`wb_tickets_list` 返回 `1,2,3,4,5,6,7,8,9,10`；`publish_plan` 在主工作区（带/不带 `project_id`）与串行 worktree（带/不带 id）均 `ok=true, errors=[]`；worktree 的 `publish_workspace` 与 `publish` 别名均进入标准分支（以 `packaging=composite` 探测返回标准分支的拒绝文案，不再返回 0 页错误），未改动用户项目登记、工作区或发布历史。
  - 自带 UI 临时项目：隔离 `.scratch` 新建 0 个 Svelte 页面、自带 `package/payload/web/index.html` 的 `self_hosted_ui` complex 项目；主工作区发布成功（version 0.1.0，frontend `self-ui`），linked worktree 无 `project_id` 的 `publish_plan`/`publish_workspace` 也成功（version 0.1.1）；两次 release 元数据均写到项目主工作区，worktree 发布结果的 `workspace` 是 worktree、`releaseWorkspace` 是主工作区，`gitHead` 与 worktree HEAD 一致；最终发布 SPK **696,320 B** 经 `plugin verify` 为 signature valid/trusted、files 4、warnings 0，归档内保留 `payload/web/index.html` 与 worktree marker，`wb_releases_list` total 2。临时项目登记、工作区、catalog、抽取目录与 Agent 会话已清理。
  - Agent UI：Edge/Playwright 打开临时后台会话；第二次外部 `agent.chat` 后 **23ms** 即出现用户消息，同时 `session_running=true`、`messages_total=3`，早于回合结束；取消后回到 idle，浏览器无 page/console error 或非 favicon 请求失败；测试会话删除，活动会话恢复为 `session-1798731318571463203`，全局 `auto_approve=false`。
  - AI 失败恢复：临时 headless complex 项目（票据 1）在失败待办创建前 Agent 会话 0 条 user 消息；`wb_decisions_resolve(answer=ai)` 返回 `recovery_set=true`，随后真实 Agent 会话收到包含项目、需求 `req-0001`、票据和“发布验证失败：模拟失败原因”的 recovery 用户提示，且 `running=true`（实际新回合启动）。测试后取消回合与 flow run、删除临时会话/项目/工作区，活动会话与 `auto_approve=false` 保持不变。
- 合并后 main（`32f242f`）：WebXUI 完整单测 `--test-threads=1` **282 passed**、Agent 完整单测 **227 passed**、工作台 UI **64 passed**、`git diff --check` 通过、`size-lint` 仍仅既有 5 条。main 重建 Agent 0.41.153 SPK **12,330,496 B** sha256 `abee88a3…036d48a4`，安装二进制 `a23df62d…f38e34b4` 与 main 构建一致，PID **19472**；WebXUI 0.3.211 SPK **13,283,328 B** sha256 `7ea1caf4…5ad94768`，安装二进制 `a148c0f2…7f93e4bb` 与 main 构建一致，PID **10344**。main 安装后重跑真实宿主：GridCraft 票据顺序 `1..10`、主工作区/worktree `publish_plan` 均 `ok=true`、worktree `publish_workspace`/`publish` 均进入标准分支；临时自带 UI 项目发布 **12/12**（含签名 valid/trusted SPK 与 worktree marker、主工作区 release 写回）；Agent UI 实时消息 **10/10**（23ms，running=true）；AI 失败恢复 **8/8**（真实 recovery user 提示与运行中回合）；临时项目、会话、worktree、catalog 与运行中任务均为 0，活动会话保持 `session-1798731318571463203`，Agent 全局 `auto_approve=false`。
