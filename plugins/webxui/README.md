# webxui

WebxUI 页面、编辑器与**无 Node 的 A2UI 渲染**，作为一个标准 svcd 插件部署。

- 插件页：`/plugin-ui/webxui/`（宿主反代 `package/payload/web/`）
- 协议 1、`ready: notify`、无自带 HTTP 服务
- 能力：组件导入 / 组件列表 / 画布编辑 / 文件与版本 / 导入导出 / AOT 导出 / 独立预览
- 运行期不需要 Node：Svelte 编译器、`compileSurface`、服务端运行时都跑在插件内的 QuickJS
- AI 调用能力创建/修改页面时按 [WebXUI skill](../../skills/webxui/SKILL.md) 执行；完整能力参数见 [REFERENCE.md](../../skills/webxui/REFERENCE.md)

## 配置（AI refine 与工作台）

插件配置模板是 `package/config/config.json`，安装后在宿主的 WebXUI 活动配置里（控制台「配置」页可表单编辑）：

```json
{
  "refine": {
    "format": "express",
    "max_rounds": 8,
    "max_duration_ms": 90000,
    "round_interval_ms": 1200
  },
  "workbench": {
    "serial_development": false,
    "default_workspace": ""
  }
}
```

| 字段 | 范围 | 默认 | 含义 |
| --- | --- | --- | --- |
| `refine.format` | `express` / `ops` | `express` | 模型推理格式；`ops` 保留旧版 JSON patch，用于给选中 leaf 加兄弟节点等 Express 受限场景 |
| `refine.max_rounds` | 1–50 | 8 | 自动模式单次最多执行轮次 |
| `refine.max_duration_ms` | 1000–3600000 | 90000 | 单次自动运行超时（毫秒） |
| `refine.round_interval_ms` | 0–30000 | 1200 | 相邻轮等待（毫秒） |
| `workbench.serial_development` | `true` / `false` | `false` | 只影响显式调用 `wb_flow_worktree_prepare`/`integrate` 且 `scope=tickets` 的按票流程：开启后同一 effort 的按票调用复用 serial-session worktree。全链路 delivery flow 固定 `scope=effort`，不读取此开关 |
| `workbench.default_workspace` | 绝对路径字符串 | `""`（未配置） | 新建项目未填写 workspace 时使用的默认根目录：项目落到 `<该目录>/<项目名>`（ASCII 小写、空格/符号转 `-`，中文保留），simple/complex 都适用；同名目录已存在时创建报错；显式 workspace 仍优先。留空保持原行为：simple 项目用用户目录 `.webxui/projects`，complex 项目必须填写 workspace |

配置通过 `get_refine_config` 能力供编辑器读取；打开聊天时拉取一次，下一次自动运行生效。`workbench.max_model_steps` 配置已随旧 `agent.chat` pipeline 退役；旧配置中的该键会被忽略以兼容已有配置，不再生效，delivery flow 的 `managed_turn` 阶段在 flow JSON 中直接声明步数上限。其他非法键/类型由 `--check-config` 拒绝，保存配置时宿主会先跑校验；缺失配置文件时使用内置默认值。工作台 `serial_development` 读取失败时记录 warning 并回退 `false`；`default_workspace` 读取失败或不是绝对路径时，省略工作区的新建项目返回该配置错误，显式传入 workspace 的创建不受影响。主应用与工作台的新建项目弹窗通过 `wb_project_templates.default_workspace` 在 placeholder 显示默认工作区路径；未配置或无效时回退原提示，留空提交由后端决定默认目录或返回可读错误。

## 全链路交付 flow（ADR-0190，票 #282）

创建需求到发布的完整链路使用随包 flow `webxui.workbench.delivery`（flow/2.0）：需求/规格与 G1 → 原型与 G2（`project.skips_prototype()` 项目跳过）→ 拆实施票 → 需求级共享 worktree 开发 → 集成/验证 → 质量检查与 G4 → 完整构建 → 发布并写 `releases/<version>.json`。每个阶段是一个根级 durable activity（Agent 用 `managed_turn`，WebXUI 用 flow 领域动作），不再创建旧 execution、Decision 或 watcher。阶段完成后由 `wb_flow_delivery_check` 只读检查 spec、原型页面/组件、实施票完成情况。

- G1/G2/G4 是 Agent Worker 在模型回合结束且无待答问题时打开的 `gate` RequestGroup（`managed_turn.gate`，固定 approve/rework 选项）；返工反馈在同一 Agent session 继续，批准前 activity 不完成。Flow Request 待办是唯一人工待办 UI，人工门不参与自动审批。
- 开发按票分段（#296，ADR-0201）：`dev` 不再用一次性 `delivery-development` prompt 让 Agent 在一个回合里做完全部票；`wb_flow_dev_segments` 读取当前 effort 的未完成实施票，按 `blocked_by` 稳定拓扑排序，逐票渲染 `delivery-development`（含 `ticket_id`/`ticket_title`/`task`）为 `segments`，交给同一个 `managed_turn`。Agent 在共享 worktree 内每票一个模型回合，每票仍限制 128 步；达到上限时只有 worktree 指纹出现真实变化才自动续跑（每票最多 4 次），否则交回 recovery；已关闭票不会再生成 segment。
- 交付开发票开工投影（#312，ADR-0216，取代 ADR-0215 的提示词触发）：`wb_flow_dev_segments` 为每段附带 `on_start`（`webxui.wb_flow_ticket_project`，`status=doing`），Agent `managed_turn` 在每段模型回合前确定性执行；WebXUI 把 deck 的 `claimed` 显示为“实施中”，完成后仍由 `deck_issue_patch` 关闭并写证据；已 `done` 票不会被 doing 投影重新打开。
- 集成前票据提交（#297，ADR-0202）：Agent 关闭票据写的是项目主工作区 `.scratch`；`dev` 与 `integrate` 之间的 `dev_commit` activity 使用 `wb_flow_main_commit@0` 提交主工作区票据元数据，再执行 `integrate`，避免“主工作区有未提交改动”误阻塞共享 worktree 集成。`integrate` 的干净工作区门禁不变。
- G1 后路由的 prototype 分支与 spec 直达分支在 `tickets_prompt` 汇合；该节点声明 `join: "any"`，两条分支任一满足即可继续拆票/开发，不能使用默认 `all`（#293/ADR-0198）。
- 开发 worktree 创建前由 durable activity `wb_flow_main_commit` 提交主工作区中需求/原型/拆票阶段产生的全部改动，避免 worktree 看不到未提交的 spec/票据；质量阶段 `wb_flow_delivery_check stage=quality` 要求主工作区干净后才会进入 G4 后的构建/发布。
- 工作台保存新需求时给 `wb_requirements_create` 传 `start_flow: true`，用同一次调用分配 effort 并启动新 flow；`wb_delivery_start` 是显式启动/重试入口，已有 active/parked run 时返回该 run。被未完成前置需求阻塞或已完成的需求不能重新启动。
- 失败需求（最新 run `status=failed` 且存在 `failed_node`）的继续入口不再调用 `wb_delivery_start`：`wb_requirement_run_action {action:"retry"}` 走宿主 `svcd.flow_run_retry {id, node}`，从失败节点重试同一条 run，已成功阶段不重跑；需求详情 RunView 也提供「重试失败节点」。`cancelled` 或无法定位失败节点的需求仍用「重新启动全链路流程」新建 run。
- 恢复执行态（#321，ADR-0222）：最新 run 为 failed/cancelled 但存在 `running=true` 的 Agent 托管会话（`managed_work_unit_id` 形如 `wu-<run_id>:<stage>:<generation>`）时，需求投影为 running、flow_active、无 flow_error；`flow_run.recovering=true/recovery_stage/recovery_session_id`，当前恢复步骤标 active，RunView 不给 pause/cancel/retry。恢复 stage=dev 时，当前未完成实施票投影为 doing（需求 related_tickets 与 `wb_tickets_list`，不写回 Deck）。`dev_check` 失败且 dev 已 succeeded、仍有未完成票时，`retry_node` 与 `wb_requirement_run_action {action:"retry"}` 选 `dev` 作为同 run 重试目标（依赖宿主 0.2.23 的上游阶段 retry）；否则仍用 failed_node。WebXUI 订阅 `agent.session.state_changed`，以 `workbench/event agent.session.state_changed` 提示页面回源刷新。
- 真正启动新 delivery run 前，`delivery::start` 会幂等调用 `agent.project_open {path: <项目主工作区>}` 登记 Agent 项目，新工作台项目无需先在 Agent 面板手工添加。登记失败时不启动 flow 并返回错误（保存需求时落在 `flow_start_error`）；Agent `managed_turn` 仍要求 workspace 位于已登记项目根内，项目下 `.worktrees/<key>` 会自动匹配。已有活跃 run 的幂等返回不重复登记。
- `wb_flow_worktree_prepare` / `wb_flow_worktree_integrate` 的 `scope: "effort"` 使用本需求共享的 `<effort>-serial-session` worktree，不依赖 `workbench.serial_development`；开发 Agent 在该 worktree 内逐票实现并用 deck 工具关票，集成后检查所有票完成。质量阶段在主工作区修复并提交，随后由 `wb_flow_build` 与 `wb_flow_publish` 构建/发布。
- 阶段提示词由 `templates/webxui/common/prompts/delivery-*.md` 渲染后经 `wb_prompt_render` 作为 `vars.task` 传给 Agent 的通用 `managed-turn` 提示词；Agent 仍只解析自己的 SPK prompt 引用，不开放跨插件 prompt 读取。
- 需求状态与详情步骤条由最近一条 delivery RunView 投影（需求与 G1、原型与 G2、拆票、开发与集成、质量与 G4、构建、发布），`parked` 投影为等待中；Flow 请求是唯一人工待办。旧 pipeline/complete flow、Decision、agent execution、dev-run、triage、旧待发布与原型确认代码/UI 已在 #283 删除。真实宿主端到端验收由 #284 完成。
- 主应用删除复杂项目时，先取该项目关联的 delivery/bugfix 全部 run，通过宿主 operator API 取消活跃 run 并删除全部 run（终态才可 DELETE），再调用 `wb_project_delete` 删除工作台登记、按工作区路径（项目根或 `.worktrees` 子树）删除 Agent 会话并移除 Agent 项目登记（`delete_scratch:false`，不删除 `.scratch` 或工作区文件）。run 刚删除时托管会话可能仍在停止，`wb_project_delete` 的“Agent 会话仍在运行”会被前端最多重试约 10 秒。`wb_project_delete` 本身要求项目没有残留 flow run（任何状态），否则拒绝并提示先清理 run；存在运行中 Agent 会话时仍会拒绝。简单项目不触发 Agent/flow 清理；Agent 不可用或清理失败时项目登记仍会删除，响应 `agent_cleanup.errors` 给出原因。

## 缺陷直接实施 flow（#301，ADR-0206）

- 随包 flow `webxui.workbench.bugfix`（flow/2.0）只处理一条 `kind=bug` 的票据：主工作区轻量只读 triage（新公共提示词 `delivery-triage`，stage=triage、单回合、最多 32 步、无 gate）→ triage 元数据提交 → `stage=triage` 标签检查 → 票据 worktree 准备 → 单票 segments → `managed_turn`（stage=development）→ 主工作区票据提交 → worktree 集成 → `stage=ticket` 校验该票已关闭。它不经过 requirement/G1/G2/G4/build/publish，也不调用 `requirements::ensure_startable`，所以关联需求已完成不会阻止实施。
- 轻量 triage 通过的条件是：指定 bug 未关闭、已移除 `needs-triage`、已添加 `ready-for-agent`。Agent 信息足够时只更新本票标签并写分诊结论，不改代码、不关票；信息不足时保留 `needs-triage` 并用 question 停在分诊，不进入 worktree/dev。`stage=triage` 不在项目 question 自动回答阶段中，缺口必须由操作员回答。
- `wb_bugfix_start {project_id, effort, ticket_id}` 只接受未完成的 bug；保留票据自身 `blocked_by` 检查，以及项目内活跃 delivery/bugfix run 的并发保护。同票已有活跃 run 时幂等返回，其他活跃 run 返回 `started:false` 和原因。它不复活旧 execution/Decision/watcher，也不加入 Agent 预设的 16 个热路径工具。
- `wb_flow_dev_segments` 新增可选 `ticket_id`，只生成指定票的一段；`wb_flow_delivery_check` 新增 `stage=ticket` 和 `stage=triage`；`wb_tickets_list` 把活跃 bugfix run 投影为 `bugfix_active` / `bugfix_run_id` / `bugfix_stage`。
- 开发页缺陷行在未完成时显示“实施”按钮；启动后先进入 triage，活跃 triage 显示“分诊中”，之后活跃开发显示“实施中”，两种活跃态按钮都禁用。按钮显示/启用不读取关联需求状态；普通实施票仍走需求级 delivery flow，需要完整需求流程。成功 toast 为“已启动缺陷分诊，通过后自动实施”。

## flow 领域动作 worker（ADR-0188）

WebXUI 作为 provider 通过 `svcd.call` 的保留服务 `flow` 执行领域动作 Attempt；flow 拥有 WorkUnit/Attempt/Request/租约状态，WebXUI 只拥有项目、票据和发布记录等**领域数据**。

- 启动后 WebXUI 在后台注册 provider `webxui`（`flow.worker.register`，不指定 capacity，使用宿主 `flow_worker_slots` 按 provider 配置的容量；响应里的 `capacity` 决定本地并发，`lease_ms`/`heartbeat_ms` 来自响应）。每个 Attempt 独享租约；重复 grant 不重复执行；迟到 finish 被 flow 拒绝时不产生新的本地副作用；取消经 heartbeat 的 `cancel_requested` 传递，租约丢失/session 失效/插件停止会取消 in-flight 本地动作且不伪造 finish；session 失效的同一个 Worker 循环会重新注册。Worker 不回答 `recovery` Request（只有 operator 能裁决 retry/fail/mark_success/cancel）。首期不支持 `input_blob` 形式输入：显式失败为 `input_blob_unsupported`。
- 首期领域动作（均为 `wb_flow_*` 能力，manifest 声明 `effect: write`；非迁移阶段调度，不驱动流程状态）：

| 能力 | 语义 |
| --- | --- |
| `wb_flow_worktree_prepare` | 按 `scope`（tickets/effort）创建或复用 worktree；effort 作用域共享 `<effort>-serial-session` worktree 且 `ticket_id` 可省略；`scope=tickets` 才读取 `workbench.serial_development`/`fast_mode`。不读取 deck 票据顺序做门禁、不创建 Agent session、不改票据状态 |
| `wb_flow_dev_segments` | 按 `blocked_by` 生成当前 effort 未完成实施票的稳定拓扑顺序，并逐票渲染开发提示词；返回 `segments/ticket_ids/count`，不创建会话、不改票据或工作区 |
| `wb_flow_main_commit` | 持项目资源键提交主工作区当前全部改动（git add -A + commit），返回是否产生提交与提交号；无改动时幂等，不推送 |
| `wb_flow_ticket_project` | 把列出的状态（todo/doing/blocked/done）、标签增删与评论投影到 deck；状态/标签无变化时跳过，已 done 票不接受非 done 状态降级 |
| `wb_flow_verify` | 在项目主工作区或受管 worktree 内按显式 `commands` 执行验证，限制相对 cwd、超时与取消，返回有界 stdout/stderr 与退出码 |
| `wb_flow_build` | 标准复杂项目 `prepare_build` + `template.build`（临时 stage、`verify: true`），返回平台/前端模式/包摘要，不写 store 版本 |
| `wb_flow_publish` | 同步执行现有发布闭环（`publish` 语义），写入 `releases/<version>.json`，不额外创建 `workbench.publish` 后台任务 |
| `wb_flow_worktree_integrate` | 持共享资源键与 worktree 锁提交/合并/推送并安全清理 worktree 与分支；effort 作用域可省略 ticket_id；不改票据状态 |

- Worker 只执行上述白名单 `uses`；其他 `webxui.*` 能力作为 activity 被领取时会上报失败，不会代跑旧编排。契约版本使用插件 manifest 版本，主版本匹配才能被 flow claim。
- **资源串行边界**：worktree 准备/集成、验证、构建、发布在 WebXUI 进程内收敛到同一把按键 `ResourceLocker`（按项目主工作区 + 传入 workspace 串行），worktree 动作在其内再取 `worktree::lock`；手动发布任务也取同一资源键。等待可取消，验证子进程可被取消杀死，构建在 `template.build` 前后检查取消；`template.build`/`store.publish` 的 peer 调用本身不可中断，发布开始后不伪造取消结果。当前串行不跨插件进程/重启/多个 worker 实例，也不是 flow lease。真实宿主端到端属 #284。
- 插件 manifest 目前不能声明能力幂等（只投影 `effect`，插件能力 `idempotent=false`），因此新增写动作在失败/租约丢失后由 flow 生成 recovery Request 等 operator 裁决，而不是自动重跑；`wb_flow_verify` 的真实命令应在 flow 定义内用 `policy.retry`/人工恢复策略决定是否重跑。

## Flow Request 待办与恢复 UI（ADR-0189）

工作台（`workbench.html`）的待办抽屉是 flow Request 的 operator 作用域视图：

- 首页项目树头部「Flow 待办」按钮（`#flow-todo`）新窗口打开 `workbench.html?todo=1`；有当前 complex 项目时携带其 `workspace`，待办专用视图点 X/Escape 回首页并打开对应项目。`workbench.html` 仅保留首页内嵌（`embed=1&project=<id>`）和待办专用（`todo=1`）两种视图，独立打开会重定向到首页。
- 折叠的 Flow 请求卡片只显示标题、类型与处理按钮（待处理时仅在设置了期限时显示期限，历史模式显示状态）；`flow/run/node/provider/工作单元/Attempt`、模板、负责人/角色与提交标识收进展开详情内默认折叠的「技术信息」区，卡片不再显示模板徽标与“无期限”。
- 工具审批（kind=approval）的展开详情只显示标题（Agent 的标题约定为“批准工具调用：<工具名>”）、类型和批准/拒绝/remember/备注控件；只读历史显示同样的标题与答案摘要，不显示控件。`request.description` 里的工具参数 JSON 不再直接铺开，移入默认折叠的「技术信息」区（ADR-0192）。
- question（kind=question）：多问题组折叠卡片显示「待回答 N 个问题」，展开后每题只显示题目标题与自定义题干，不重复渲染 Agent 拼在 description 里的选项/推荐块；选项只渲染一次，`schema.default` 推荐项带「推荐」徽标，多题显示 `1/N` 序号（ADR-0196）。
- 历史（只读）按可推导时间线倒序：优先 `resolved_at_ms`/`created_at_ms` 等真实时间，缺失时按 run 创建时间、delivery 阶段顺序和 attempt 倒序（`build → quality → integrate → dev → require`），未知结构保留旧兜底顺序（ADR-0203）。审批卡片按 `answer.decision` 显示「已通过」/「已拒绝」（同组混合为「部分通过」），详情只补充 remember/note 等非重复信息；question、gate、recovery 显示完整题目/描述、全部选项（已选标记，question 保留推荐标记）和自由填写/返工意见/恢复输出（ADR-0198、ADR-0199、ADR-0200）。恢复固定英文标题显示为「构建阶段恢复裁决」「开发阶段恢复裁决」等中文；gate 选项标签取 description 的 `- id: 文案`，recovery 的 command 用中文动作标签；单请求组展开后不重复组标题、类型和状态，多请求组保留逐题标题与状态但不重复类型。
- 待办/历史两个 tab 的 `.active` 与 `aria-selected` 由当前 mode 同步，点击刷新走后台任务，不被全局忙碌态拦截；提交成功提示为简短「已提交，等待 workflow 继续。」（不显示内部 group id）并在约 4 秒后自动消失，切换模式或打开请求组会清空提示；迟到答案等错误提示保留（ADR-0195）。
- 上方「Flow 请求」通过同源 `hostRequest` 调用宿主 operator HTTP 面：`GET /api/v1/flow/requests`（pending 与历史都按游标翻页拉全；历史不提供“加载更多”，而是把宿主记录整体倒序后展示）、`GET /api/v1/flow/requests/{id}?run=`（打开组时刷新每个成员）、`POST /api/v1/flow/requests/answer`（整组一次提交）。选中项目时，控制器先通过 `wb_flow_request_scope` 取该项目 delivery/bugfix 的全部 run_id，并据此过滤待办与历史；独立 `todo=1` 页面无选中项目时保持全局。历史状态按 `kind` 与 answer/status 显示具体结果（已批准/已拒绝/已跳过/已回答/已返工/已重试/已标记成功/已取消/已关闭等），无答案时显示“未提交答案 · 具体状态”而不是“（无答案）”。不按 provider 过滤，也不经插件保留服务 `flow`；Worker 仍只访问自己的 provider，recovery 只能 operator 回答。
- 每个组按 `run_id + group_id` 合并；展开详情展示可编辑/只读答案摘要与默认折叠的「技术信息」（flow、run、node、provider、work_unit、attempt、模板、状态/期限、负责人/角色、submission_id 等）。打开组时按 `run + work_unit_id` 拉全该组全部成员并逐个 GET 刷新；只有组 `open` 且全体 `pending` 才允许提交。
- 回答字段按 request schema 渲染：question 的 `selected` 单选/多选与 `freeText`、approval 的 `decision`/`remember`/`note`、gate/通用对象字段、根标量或 JSON 兜底。recovery 只提供 `retry`、`fail`、`mark_success`、`cancel`；`mark_success` 必须有显式 `output`（JSON 文本，`null` 合法），其它命令不发送 `output`。
- 提交使用整组 `answers` 和 `submission_id`；失败重试复用同一 submission_id。`request_closed`（迟到/已关闭）、`stale_request`、`submission_conflict`、`request_not_pending` 等冲突在刷新待办后显示可读提示，不伪造本地成功。网络错误提示结果未知并用同一提交标识重试。
- 刷新来自抽屉打开、手动刷新、窗口 focus/可见性恢复、flow run SSE 事件与可见时的轻量轮询；轮询/事件只触发重新读取，不作为事实源。

实现分为纯逻辑/schema/控件/控制器/视图：`package/payload/web/workbench-requests-model.mjs`（分组、模板、答案/错误文案）、`workbench-request-schema.mjs`（schema 子集、初值、校验与单条答案）、`workbench-request-fields.mjs`（控件渲染）、`workbench-dom.mjs`（DOM 构造助手）、`workbench-requests-controller.mjs`（HTTP 编排、分页、幂等提交、刷新）、`workbench-requests-view.mjs`（DOM 渲染与事件）；`workbench.js` 只接线。宿主需包含 operator Request HTTP 面。

Agent 受管会话在 Agent 页面可**直接对话**（#313/ADR-0217）：纯 question 待办在 Agent question 卡片回答并写回同一 flow RequestGroup；含 approval 的混合待办组在 Agent 会话内「Flow 待办」面板整组提交；G1–G4 gate 与 recovery 仍通过 header 的「打开 Flow 待办」去 WebXUI（`POST /api/v1/plugins/webxui/ui-token` 后打开 `workbench.html?todo=1&workspace=<当前会话工作区>`，关闭待办后回首页并打开对应复杂项目）。非受管会话、直接 Agent 聊天与编辑器 refine 不受影响（ADR-0189、ADR-0191、ADR-0217）。

## 项目设置与自动审批

复杂项目工作台头部有“项目设置”入口（简单项目不显示），统一管理项目形态、极速模式与自动审批：

- **无页面应用（headless）**：不生成、也不要求 WebXUI 管理的 Svelte 页面；不声明 manifest `ui`，打包会移除 `package/payload/web`。创建复杂项目时可勾选，之后可在项目设置中修改。
- **自带 UI（self_hosted_ui）**：项目自带 WebASM/payload 等 UI 入口，跳过 Svelte 原型/G2；打包保留项目自带的 `package/payload/web` 与 manifest `ui.entry`，WebXUI 不运行 Svelte 前端构建。与无页面应用互斥。通过 WebXUI / plugin-tools 打包时，标准构建脚本会暂存并在构建后恢复构建前已存在的 `package/payload/web`。
- **极速模式（fast_mode）**：复杂项目项目设置中的开关。开启后跳过原型/G2，需求确认后直接拆票并进入开发；需求、拆票、开发、质量、构建、发布仍走完整 delivery flow。修改对之后启动的流程生效。
- **强制人工门**：G1/G2/G4 始终是 delivery flow 的 Agent stage gate Request，由操作员在 Flow 请求中 approve/rework；项目设置不再提供自动确认流程门开关，gate 不参与 question 自动回答或工具自动审批。
- **question 自动回答**：只对项目 `auto_approval.questions.stages` 勾选的阶段生效（`requirement`、`prototype`、`tickets`、`development`、`quality`），`mode` 固定 `recommended`。Agent 提问的推荐缺失、非法或不完整时整组转人工；不调用决策模型。
- **Agent 工具自动审批**：独立 `tools.auto_approve` 开关，默认关闭；只影响 WebXUI 发起的托管会话，不修改 Agent 全局设置、工具安全规则或用户手工会话。保存设置以及读取设置时，WebXUI 会 best-effort 调用 Agent `managed_policy_update`，按项目 workspace 同步到运行中的托管 WorkUnit（保留 stage，更新受管 gate）；Agent 不可用时设置仍保存，响应带 `managed_policy_sync_error`。已 pending 的审批不改写，等待操作员处理；后续 Attempt/新工具审批按新策略（ADR-0197）。
- 设置按项目保存在 WebXUI 宿主插件数据的 `workbench/projects.json` 注册记录中，不写入工作区 `.workbench/project.json`，不随 `.wxui` 导出。当前 shape：

```json
{
  "version": 2,
  "questions": { "stages": [], "mode": "recommended" },
  "tools": { "auto_approve": false }
}
```

读取宿主中已有的 version 1 记录时按 v2 迁移：丢弃已退役的 `gates`，保留 `questions`/`tools`，并把旧阶段名 `spec` 映射为 `tickets`、`complete` 映射为 `quality`（去重）。新保存只接受 version 2，仍拒绝 `gates` 和旧阶段名。

`headless`、`self_hosted_ui`、`fast_mode` 保存在项目注册记录与 `.workbench/project.json`；`headless` 与 `self_hosted_ui` 互斥，切换只影响之后启动的流程。项目设置保存时先通过 `wb_project_rename` 更新项目形态，再调用 `wb_project_auto_approval_set` 保存自动审批；两步不是跨文件事务，后一步失败时已保存的项目形态仍保留。未跳过原型的复杂项目在没有任何需求时，工作台原型页隐藏需求选择器并显示“去创建需求”入口；简单项目只保留说明与空态。

WebXUI 发起的 Agent 托管会话使用 Agent 内置 `webxui`（「WebXUI 开发」）会话 profile；顶层固定 16 个热路径宿主工具：Deck `deck_context`、`deck_issue_list`、`deck_issue_get`、`deck_issue_create`、`deck_issue_patch`；WebXUI `svelte_build`、`svelte_file_read`/`svelte_file_write`/`svelte_file_delete`/`svelte_files_list`、`svelte_page_rename`、`svelte_page_screenshot`、`wb_project_get`、`wb_prototype_pages_list`、`wb_requirements_get`、`wb_tickets_list`。其余能力走 `tools_search`/`tools_call`；`publish_workspace` 仅在 `tools_search` 目录，阶段提示词与 flow 责任边界禁止托管会话自行发布（#288/ADR-0193）。

## AI refine 后端

- 调用链：编辑器 `PluginApi.invoke("refine", { messages, temperature?, timeout_ms? })` → 本插件 `refine` 能力 → 宿主 `peer.call("openai", "chat", 参数)`。**没有 SSE，也没有 WebXUI 自有 HTTP server**；单次非流式返回，`timeout_ms` 由编辑器传入（默认 180000）。`openai` 系统组件未安装/未配置或宿主不支持 `svcd.call` 桥时返回可读错误。
- 模型与 API key 只在 svcd 的 openai 系统组件配置里；WebXUI 插件不读取、不保存、不记录 key，也不打印请求/响应正文。token 用量与计费由宿主 openai 负责；客户端只记录每轮耗时 ms。
- `refine.format` 默认 `express`：模型直接输出 A2UI Express `<a2ui>...</a2ui>` 更新块（不再 JSON 包裹；多个候选用单独一行 `---` 分隔，无需修改返回 `NO_CHANGE`，自定义组件草稿走 `<components>[...]</components>` 侧栏）；`ops` 保留旧版 JSON patch，用于给选中 leaf 加兄弟节点等 Express 受限场景。自动运行每次开始读取 `max_rounds` / `max_duration_ms` / `round_interval_ms` 并在编辑器侧硬限制；空提案、无 diff 或重复快照的轮次会记录为跳过轮并继续尝试，连续两轮未产生改动则自动停止。

## AI refine 会话历史与清理

会话保存在插件数据目录（`context.data_dir()`；本机部署为 `d:/svcd/data/plugins/webxui/data/`）下的 `refine-sessions/`：

- `<id>.json`：一个会话一个文件，格式 `webxui-refine-session/1`，保存时先写 `.json.tmp` 再原子 rename。单会话上限 2 MiB、500 条消息、100 次自动运行；id 为 1–96 个 ASCII 字母/数字/`-`/`_`/`.`。只保存消息文本、附件引用、自动运行指令/追加要求/停止原因与每轮 title/summary/diff 摘要、耗时；**不保存完整 snapshot、proposal ops 或模型原始 Express/a2ui 输出**。同一会话里开始新一轮自动修改前，旧运行会先转成只读历史消息保留，不会覆盖已有轮次。
- `assets/<id>/<name>`：会话图片。保存时把 data URL 抽成文件，JSON 只留 `asset` 引用；单图上限 5 MiB、单会话图片总计 32 MiB；删除/清理会话时级联删除该目录。
- 保留期默认 30 天（按 `updatedAt`，已关闭会话还看 `closedAt`）；保存、列表与手动 cleanup 会顺手清理过期会话，没有常驻清理任务。
- 操作方式：
  - 删除单个会话：编辑器 AI 聊天头部「历史」里两步删除，或调用 `delete_refine_session { id }`（同时删除图片目录）。
  - 手动清理过期会话：调用 `cleanup_refine_sessions { retentionDays? }`（默认 30 天），返回 `{ removed, retentionDays }`。
  - 直接维护数据目录：先 `plugin stop webxui`，删除 `refine-sessions/<id>.json` 与 `refine-sessions/assets/<id>/`（或整个 `refine-sessions/`），再 `plugin start webxui`。
  - 只读排查：会话 JSON 可直接查看；图片用 `get_refine_asset { id, asset }` 还原 data URL。

## 项目模板与提示词（ADR-0165）

- 创建项目时「前端模板」与「后端模板」是两个独立下拉，默认 **Svelte + Rust**。`wb_project_templates` 返回 `frontends`、`backends`、`defaults` 与 `default_workspace`（配置的默认项目根目录，绝对路径；未配置或无效为空串）；`wb_project_create` 接受可选 `frontend`、`backend`（省略/空串取各自默认，未知 id 报错并列出可用项）。模板来自仓库根 `templates/webxui/`：`common/prompts/` 放公共阶段提示词，`frontends/<id>/` 放前端模板（`frontend.json`、`project/`、`prompts/`），`backends/<id>/` 放后端模板（`backend.json`、`project/`、`prompts/`，可声明 `vendor` SDK 文件）。`plugin-tools` 在编译期嵌入这些文件；新增前端/后端模板只需增加对应目录并重建 plugin-tools/WebXUI（构建用 template core 也同步重建），不需要改 WebXUI 代码。
- 当前内置前端为 `svelte`（Vite + Svelte 5、内置组件库、Svelte 编辑器/entry-page）；内置后端为 `rust`（Cargo，`webxui-app-runtime` crate）、`c`（`src/main.c` 薄入口，vendor `sdk/c/svcd_plugin.h` 与 `webxui_app_runtime.h`）和 `powershell`（`src/main.ps1` 薄入口，vendor `SvcdPlugin.ps1` 与 `WebXuiAppRuntime.ps1`，`platforms/unix.json`/`windows.json` 提供 pwsh/powershell interpreter）。Shell 暂不是标准 WebXUI 后端。三种后端（含 headless）都声明并提供 `ping`/`state`/`bootstrap`；后端运行时归各语言 SDK（`sdk/rust/webxui-app-runtime`、`sdk/c/webxui_app_runtime.h`、`sdk/powershell/WebXuiAppRuntime.ps1`），模板侧只保留薄入口与 vendor 声明。
- 项目在 `.webxui/template.json` 记录 `{schema:1, frontend, backend}`；复杂项目 `.workbench/project.json` 与注册表项目记录保留 `frontend`/`backend`。旧项目没有标记或字段时按 Svelte + Rust 处理。前端元数据的 `editor`/`builtin_components` 决定组件库与 Svelte 编辑器能力，后端元数据的 `language`/`bootstrap`/`vendor` 决定构建与迁移行为；当前 Svelte 编辑器/组件库/entry-page 行为只对 `editor=="svelte"` 及 `builtin_components` 的前端启用，其他前端必须自带工程文件、构建 helper 与提示词，不自动获得 Svelte 编辑器能力。
- headless 项目创建时不生成 `webxui/`、`webxui/current.json`、默认首页与内置组件库，`package/manifest.json` 不声明 `ui`；`standard_project::prepare_build`、源码导出/导入和编辑器组件安装也按前端模板与 headless 门禁，不会补回前端。headless 公共提示词不注入前端片段并拒绝 `prototype`。
- `.wxui` 归档包含 `headless` 字段：导出 headless 项目后导入会创建 complex headless 项目，不写回前端；不带该字段的旧归档仍按 simple 项目导入。源码 ZIP 在临时 staging 中按项目自身的 frontend/backend/headless 补脚手架，导出 headless 项目同样不含 `webxui/`。
- 构建：前端模板拥有 `webxui/build-frontend.sh`（`pnpm install` + `pnpm run build`，再复制到 `package/payload/web`）；各后端 `build.sh` 在页面工程中调用它，headless/无页面时跳过前端并删除 web payload，不要求 Node/pnpm。所有标准后端脚本（Rust/C/PowerShell）在 plugin-tools 的 `frontend:auto` 下都先用 QuickJS 预构建前端，再执行各自 `build.sh` 的后端步骤，不需要 Node/pnpm；QuickJS 不支持的页面（例如第三方 npm 依赖）失败且环境有 pnpm 时回退项目 `build.sh` 的 Vite helper（需要 Node/pnpm），`frontend:vite` 强制原路径。C 后端仍需要 C 编译器（`$CC`/gcc，可通过项目 `build.json` 的 `build.env.*` 提供 PATH/CC）。发布由 template core 的 `template.build` 构建，WebXUI 的 `prepare_build` 自动把发现的 node/pnpm 与 cargo 工具目录写入临时 build env，并在发布后恢复。
- 工作台阶段提示词由公共阶段模板 + 前端/后端片段组合：公共阶段在 `templates/webxui/common/prompts/delivery-{requirement,prototype,tickets,development,quality}.md`（5 个），前端片段为 `frontends/<id>/prompts/{guidelines,prototype}.md`，后端片段为 `backends/<id>/prompts/guidelines.md`。`plugin-tools::webxui_compose_prompt` 按项目的 frontend/backend/headless/self_hosted_ui 组合；headless 与自带 UI 不注入前端片段，`prototype` 仅对无页面/自带 UI 拒绝；`wb_prompt_render` 是唯一阶段提示词入口，`package/prompts/` 已移除。

## 能做什么

**项目工作台**（`index.html`）是插件首页，面向日常使用而不是演示：

- 没有额外顶栏：左侧项目树 + 右侧主窗口；项目展开显示页面，点页面在主窗口里看宿主同源交互预览；
- 项目树顶部「新建项目 / 打开 .wxui」；项目行 hover 有「新建页面 / 重命名 / 删除」；
- 导入同名项目会先问「覆盖 / 导入为副本 / 取消」；副本命名为「… 副本」，不会悄悄多出一行同名项目；
- 旧 `pages/` 的 synthetic `default` 是兼容视图，删除按钮禁用（不能删，也不会因导入被悄悄接管）；
- 项目概览只显示统计（页数/版本/revision/更新时间），不放入口；页面空白时也只给提示；
  编辑入口只在主窗口右上角（`编辑`）；
- 主窗口头部「新建页面 / 编辑 / 删除」；编辑用 `editor/index.html?file=<id>&page=<name>` 直接打开
  对应项目；双击项目或页面也进编辑器；
- 新项目不预置页面；空页面在主窗口只显示空白引导（不算渲染失败），可直接进编辑器；
- 页面可以全部删掉（项目允许 0 页），编辑器打开空项目时给一页未命名草稿；
- 选择与展开状态记在 `localStorage`，刷新回到上次的项目与页面；
- 手机竖屏（≤760px）采用单屏主从视图：先只显示项目列表，点击项目/页面/简单分组/数据表后只显示主窗口，主窗口顶栏左侧「返回项目列表」图标可切回列表；桌面端始终是左侧项目树 + 右侧主窗口的左右布局。项目/页面的行内操作常驻并放大到触控尺寸。
- 复杂项目交付工作台在 ≤720px 移动端把需求、原型页面、开发票据、发布记录四个列表改成卡片（不再横向滚动），ticket 详情评论完整展开不内部滚动，阶段页签四个等宽；桌面端仍使用原表格和页签布局。
- 复杂项目工作台的「待办」Flow 请求面板全屏打开：覆盖工作台整个内容视口（无左侧边框与阴影），保留待处理/历史筛选、数量与关闭按钮、Escape 关闭、历史滚动分页和 pending 角标；移动端保持全视口。

**编辑器**（`editor/index.html`）是 `spikes/editor-prototype` 的完整构建产物：

- 组件列表、画布、结构树、属性面板、撤销/重做、多页面会话、拖放；
- 窄屏（≤980px）下顶栏收成可横向滑动的一行，三栏改为底部「添加 / 画布 / 属性」页签；组件行轻点即进入插入模式，结构树与画布操作条放大到触控尺寸；
- 文件列表每行可重命名；页面属性里的名称/标题可直接编辑，改页面名会同步其它页面的 Embed 引用；
- 属性面板顶部可直接改组件 ID（Enter/失焦保存，Esc 取消）；会同步子节点/槽位/模板、callComponent/openOverlay 目标与响应式覆盖，根组件 `root` 固定不可改；
- 空的 Row/Column 在编辑态保留 72×72 最小投放面积，不用先调大尺寸；
- 组件列表/自定义组件可以直接拖到结构树：容器行「放进去」，普通行「插到它后面」；
- 调色板还有「插件能力」「流程」两组只读拖入描述符（来自宿主 `GET /api/v1/editor/descriptors`）：拖到画布或点该项的「插入」会按描述符的表单 schema 生成入口表单、按约定地址生成 `capability.invoke` / `flow.start` 等宿主动作；flow 描述符还会生成 `FlowRun` 运行面板。编辑器「预览」里能力调用走 `POST /api/v1/call`，flow 入口/提交/暂停/继续/取消走 `/api/v1/runs/...` 与 SSE 事件流，和发布后的应用 UI 共用同一实现；
- 「SPK 组件」页签位于调色板最后一项，经插件能力 `ui_packs` / `ui_pack_install` 自动发现宿主已安装且启用的 Svelte UI Pack（`webxui.ui-pack/1`）：同一 pack id 取最高版本，按 pack 分组展示组件，点击安装把组件目录复制到项目 `webxui/components/<Name>/`，构建由项目 Vite 完成。没有任何组件的占位 pack 不进入列表；旧 A2UI pack 显示 rejected 原因；
- 「导入组件」：组件列表标题右侧的图标按钮（有 tooltip），选 `.zip` 写进数据目录，刷新后进列表；
- 浏览器只缓存「上次打开的文件/页面」；页面、版本、自定义组件、导入组件都在插件数据目录；
- 自定义组件（多选后「存为组件」）持久化在 `$SVCD_DATA_DIR/snippets/<id>.json`，
  清浏览器缓存/换浏览器后仍在；调色板既能拖入，也能点亮每项右侧手柄后移动指针选插入点、单击插入（插入线会显示新组件 id 与目标父级 id）；画布选中组件的操作条手柄同样可点亮后移动，结构树里点容器放进去、点普通组件插到它前面；
- 组件列表每一项 hover 有两个入口：▶ 把该组件的完整示例（数据 + 绑定 + 事件）插到画布底部，? 打开演示与用法；演示面板里「返回编辑」退出；演示态只留
  模式切换与「返回」可操作，其余顶栏动作禁用；右侧给用法与 props/events/slots，
  画布下方给可复制的完整 snapshot 代码（List 的模板、Combobox 的 options 都有示例）；
- 「文件」：项目文件浏览器 —— 新建、切换、复制、重命名、两步删除、导入/导出 `.wxui`；
- 页面管理在项目工作台；编辑器顶栏只保留编辑/预览两态，不再有页面下拉；
- 简单项目工作台的 Svelte 页面入口直接打开浏览器编辑器（`editor/svelte.html`），**不调用 `svelte_build`、不需要 Vite/Node 或 `webxui/package.json`**；页面编辑/预览由编辑器在浏览器内编译。新建页面模板的节点都带 `data-wx-id`（标题为 `data-wx-id="title"`），旧版自动生成的空模板在首次 `svelte_file_read` 时精确迁移，用户改过的页面/组件不改写。标准 Vite scaffold 仍作为可选完整构建/导出保留；
- 源码/PageDoc 扩展模式 Svelte 页面（经典 PageCodec 解析失败，但官方 AST 可投影常见语法）不再用 iframe：编辑器在**浏览器内编译**当前页面与项目内相对模块（`.svelte`/`.ts`/`.svelte.ts`/`.js`/`.css`/`.json`）并挂到 Shadow DOM 只读预览（点击/输入正常），**预览与 AI Refine 不依赖 Node/pnpm**；不提供手动字段/节点编辑 UI；页面修改走 AI Refine（读取并校验真实 `rawSource` 后整页替换，每轮候选实时刷新预览）或源码工具，扩展页源码框只读；预览区没有顶栏或手动构建/刷新按钮，只在画布右上角显示“独立打开”图标（仅在已有 `dist` 构建产物时可用，否则禁用）。不支持第三方 npm import、`import.meta.glob`、`?raw`、动态 `import()` 或二进制资源 import；`svelte_build` 仍保留为可选完整构建/导出；
- 自动保存：文档改动 700ms 防抖后写回文件（`save_file` 带 `expectedRevision` 乐观锁）；
  顶栏动作左对齐，保存按钮按 dirty 变色（脏=主色、干净=置灰、刚保存=绿色），
  不再显示「已保存/已自动保存 rN」这类状态文字；版本冲突时暂停自动保存，
  在文件对话框里提供「重新载入」与「覆盖保存」；
- 出错统一走右下角红色 toast；输入用应用内 `<dialog>`（新建/重命名/存版本/恢复版本），
  不再弹浏览器原生 prompt；
- 「存版本」/「历史」：命名版本与恢复（恢复前自动落 `before-restore-<n>`）；
- 「导出」：菜单可导出**页面快照** JSON，或**AOT 源码工程**（可编辑的 Svelte 页面壳/岛、组件与运行时源码 + 自带构建器；`npm run build` 产出 `wx-island` / `assets/p-<page>-*.js|css` / `wx-runtime` 等与编辑器 AOT 导出同结构的站点）；
- 「AOT 导出」：下载**交互站点** zip（HTML + 岛 chunk + CSS + 运行时，`file://` 直接打开）；菜单可选 **导出 MPA**（默认整页跳转）或 **导出 SPA**（`soft-document` 软导航：每页仍是完整 HTML，HTTP 下站内链接无刷新切换，`file://` 自动退回 MPA）；「AOT 预览」在插件编辑器内嵌 iframe 里看同一份产物（仍可点「新标签打开」）；页面有响应式覆盖时，sidecar 的 `@media` CSS 与 `data-wx-r` 标记会一起进产物（编辑器把当前 profile 作为 `export_site.responsive` 传入，插件只透传）；导出/AOT 产物写到宿主临时目录（`svcd.conf` 的临时根，由宿主按 `temp_retention_secs` 定时回收），下载 zip 在响应完成后立即删除；
- 顶栏最右侧「返回」回项目工作台；所有动作按钮统一有边框。

## 预览与登录（手机/局域网）

- 项目工作台的首页预览由宿主 `/plugin-ui/<id>/<token>/` 静态文件服务托管 `preview/host.html`；页面、导入组件和资源经插件 RPC 读取，能力调用与 PluginView 直接走宿主同源 `/api/v1`。它**不依赖 7788 预览端口**，手机只需能访问宿主。
- 编辑器画布资源、AOT 预览/导出与独立 `/p/<name>` 预览仍由插件内置预览服务提供（默认监听 `0.0.0.0:7788`，可用 `WEBXUI_PREVIEW_BIND` 调整）；本机回环请求直接放行，局域网请求需要宿主启用认证且浏览器已登录宿主，并确保宿主本身可从手机访问。
- 宿主启用密码后，浏览器需要先登录宿主；AOT 预览会把 iframe 对齐到当前宿主主机名，让预览服务代理的 `/api/v1` 与 `/plugin-ui` 请求复用同一份登录会话，`capability.invoke`、`PluginView` 不再 401。

## 数据表、公共项目与 CrudBlock

- 项目 `current.json` 顶层保存 `visibility`（`private` / `public`）、`tables` 与不可变 `migrations`；页面自动保存不会覆盖这些字段。
- 开发库是 Turso 插件数据目录下的 `webxui/<项目名 slug>-<projectId>.db`；发布构建时页面里的数据库引用与 `hooks.postInstall` bootstrap 的 database 临时改到 `webxui/apps/<appId>.db`，构建结束恢复项目源码，因此开发库与发布应用库相互独立。开发端的保存/删除/复制表以项目元数据为权威：新增表写入元数据并迁移开发库，删除表写 DROP 迁移并从元数据移除、开发库同步 DROP；迁移前若发现开发库中存在元数据未登记的表/视图或旧 app 迁移，会先删除旧对象再建新表（会删除这些未登记对象的数据）。发布库不会被开发端清理；已发布应用升级时继续使用同一 `webxui/apps/<appId>.db`。
- 项目工作台总览展示「页面」「数据表」两个列表与「公共项目」开关；新建项目表单也能直接勾选公共项目。数据表主窗口设计器支持字段（text / longText / number / boolean / date / datetime / enum / file）、必填/唯一/默认值、`visible`/`editable`/`filterable`、审计与软删开关；保存前预览待执行迁移 SQL、破坏性变更与受影响的 CrudBlock 引用，确认后才应用 `turso.migrate` 并写回项目文档。
- 公共项目的表在编辑器左侧「数据表」页签里列出，可复制到当前项目（`copyData` 默认关闭；勾选后连全部行一起复制，保留主键、审计时间与软删状态）；复制失败会清理本次新建的表与迁移记录。复制生成新的 `tableId`/`fieldId`/key/名称，互不影响。
- 拖入当前项目数据表会插入一个 `CrudBlock` 智能组件，属性里带表 schema 快照与数据库标识；表设计器保存时同步更新所有引用该表的组件 schema 快照。编辑器的 CrudBlock 面板可切换 auto/custom 结构化布局（12 列栅格、断点占列/隐藏、表格列宽）、调整字段顺序，或显式「展开为普通组件」（二次确认，展开后不再跟随表结构）。
- CRUD 运行时调用 `turso.select/save/update/delete/generate_id`，支持服务端分页、筛选、排序、新增、编辑、删除确认、加载/空/错误态与字段开关；文件字段只接受 URL/相对路径引用。发布时 `CrudBlock` 的 `capability` 会改写为 `<app>.<plugin>`，并自动把对应插件能力加入依赖闭包；表 schema 快照随页面进入应用产物。

## 发布应用工程

项目工作台里每个项目行有「发布」按钮，打开发布对话框：

- 填/存应用元数据：id（小写字母/数字/`_`/`-`）、名称、版本（`x.y.z`）、描述、图标（上传为项目资源，png/svg/ico/icns）、入口页面（默认第一个页面；导出时映射到根 `index.html`，其余页面为 `<name>.html`）、目标平台（7 个三元组；不选时按本机平台）。元数据存在项目 `current.json` 的 `app` 字段，页面保存、复制、`.wxui` 导入导出都会保留；`get_app_meta` / `save_app_meta` 是两个能力。
- 发布目标：本地发布目录（`local`）、GitHub（`github`）、Gitee（`gitee`）；远程可填目标仓库/分支与是否官方。官方目标直接提交，非官方目标走 fork + PR；本地目标由 store 用配置的私有签名密钥签名并更新本地 catalog。目标、已有版本与下一版本由商店组件 `store.publish_plan` 解析并显示在发布计划里。
- 依赖跟踪（`publish_plan`）：扫描所有页面快照里的 `capability.invoke` / `flow.start` / `runActions` 动作，以及 `PluginView` 的 `plugin` 属性；结合宿主 `GET /api/v1/editor/descriptors` 的描述符算闭包——插件能力、flow、子 flow、provider 插件与 PluginView 引用的插件；core/builtin/management 组件只列宿主依赖、不打包。平台取目标平台与所有依赖平台的交集；缺能力、缺 flow、缺唯一 provider、依赖插件不可用、平台不相交都会在发布前列入缺项。带 `target` 时还会把 store 的目标/版本计划并入结果。
- 导出（`publish_project`）：先保存元数据并重跑检查，再取依赖组件 `.spk`（工作台经宿主 `/api/v1/export/<id>/spk` 导出本机已安装且 id/version/platform 匹配的版本并作为 blob 传入；缺失或版本不匹配的平台由插件后端通过 `store.download` 按精确版本下载到宿主临时目录），缺任一项都会中止并列出；flow 定义从宿主 `/api/v1/flows/<id>/definition` 读取后固定 `bindings`。依赖组件不是必需的：只有应用 flow 或单个插件能力的应用同样可以发布。产物是符合 plugins 仓布局的工程目录：`.plugin.json`（`language: "app"`、`bundle: "thin"|"fat"`）、`build.json`（`{"build": null}`）、`package/manifest.json` 骨架（无外层 `exec`）、`package/flows/*.json`、`package/payload/web/`（AOT 静态产物与图标，选中的入口页面落在 `index.html`）、`platforms/<triple>/components/*.spk` 与 `platforms/<triple>.json` 引用锁。`publish_project` 仍保留“写绝对目录 / 返回 zip blob”的导出能力；对话框的「导出」按钮下载工程 zip，「发布」按钮走下面的新闭环。
- 发布闭环（`publish_app`）：store 解析目标与下一版本（默认 patch+1，允许手动更高版本）→ 导出应用工程（带新版本）→ 模板工具链 core `template.build` 构建未签名包（本地发布逐平台产出 stage，远程只构建一个平台做校验）→ `store.publish`：本地私有发布由 store 签名并更新 catalog/详情/日志，官方远程提交工程源码，非官方 fork + PR → 成功后保存项目元数据版本；任一步失败都会清理临时导出目录且不提前写入新版本。工作台用宿主调用作业（`jobs.start` / `jobs.wait` / `jobs.get` / `jobs.cancel`，要求宿主支持 ADR-0072 且 `max_timeout` ≥ 600000）执行这条闭环，执行预算 600 秒；页面刷新/关闭不会取消作业，宿主重启把运行中的作业标为 `interrupted` 后按失败重试处理。插件能力 `publish` 现在立即返回 `accepted + task_id`，实际发布在 BackgroundRuntime 的隔离快照上执行（独立导出目录/缓存；共享 Engine worker 池），不占用 `Plugin` 单锁；页面经 `wb_tasks_get` 轮询结果。宿主调用作业仍包在调用外层用于交付/超时，两者相加不再阻塞同插件其他能力。内部 `store.publish_plan` / `template.build` / `store.publish` 的 `svcd.call` 帧带显式 `timeout_ms`。不依赖开发机的 `plugin-tools` CLI，也不把打包/签名逻辑复制到 webxui。
- 复杂项目发布路由：`publish_plan` / `publish_workspace` / `publish` 按工作区或显式 `project_id` 解析已登记 complex 项目；项目主工作区和其带 `.git` 的 linked worktree 都可进入标准 spk 分支/标准元数据计划，不因 `self_hosted_ui` 没有 Svelte 页面而报“项目没有可导出的页面”。从 worktree 发布时源码取该 worktree，发布元数据、上一版本和完成票据写回项目主工作区；发布结果 `workspace` 保持传入源码路径，`releaseWorkspace` 指向项目主工作区。旧未登记工作区继续走 `workspace_publish::assemble` 兼容路径。发布前检查与发布能力均显式接受 `project_id`/`packaging`/`frontend`/`platform`。
- 发布构建工具链：`standard_project::prepare_build` 在 template.build 期间临时把发现的 node/pnpm 与 cargo 目录写入项目 `build.json` 的 `build.env["*"].PATH`，并在项目未显式配置时写入由 cargo 路径推断的 `CARGO_HOME` / `RUSTUP_HOME`；构建成功或失败后由 `BuildGuard` 恢复 `build.json` 原字节。这样 `svcd` 以 LocalSystem 服务运行、hook 只继承系统 PATH 时，也能找到用户级 pnpm/cargo。Rust 后端的 Rust 工具链、C 后端的 C 编译器仍是各自构建前置（C 模板默认 `gcc`，可在项目 `build.json` 的 `build.env.*` 配置 `CC`/`PATH`，或让宿主进程 PATH 包含编译器）；PowerShell 后端不编译。有页面项目的 Vite/Node 回退需要 pnpm，headless/无页面项目的 `build.sh` 会跳过前端，不要求 Node/pnpm（编辑器浏览器预览也不依赖 Node）。
- 复杂项目根目录是标准 spk 工程（ADR-0068 / ADR-0165 / ADR-0166）：`package/` 是打包根，有页面项目的 `package/payload/web/` 是构建后的最终前端代码；前端由所选前端模板提供（默认 Svelte：`webxui/` 是 Vite + Svelte 5 前端工程根，页面源 `webxui/pages/*.svelte`，项目组件 `webxui/components/*.svelte`，不使用 Tailwind）；后端由所选后端模板提供（Rust `src/main.rs`、C `src/main.c`、PowerShell `src/main.ps1`，通用 `ping`/`state`/`bootstrap` 由对应 SDK runtime 提供，C/PowerShell SDK 文件在创建时 vendor 到工程，`build.sh`/`build.json` 按模板构建）。标准包本地发布直接执行该项目根 `template.build` → `plugin bundle`，不再走临时 AOT 导出。所有标准后端（Rust/C/PowerShell）页面工程均可由 plugin-tools 用 QuickJS 预构建前端，QuickJS 不支持的页面或显式 `frontend:vite` 走前端 helper 的 pnpm/Vite（支持 Node 依赖）；headless/无页面项目跳过前端构建且不要求 Node。页面交互使用标准 Svelte（runes/事件）与宿主模块 SDK，业务持久化走后端 `state`，临时 UI 状态用 runes + sessionStorage。
- 打包逻辑不在本插件：模板创建/构建由 core 组件 `template`（`plugin-tools` 打包）负责，最终 `plugin bundle` 和签名由宿主 CLI 负责。标准 Svelte 项目按标准 spk 发布，对话框不再询问“精简包/完整包”：标准 spk 已带完整前端，依赖插件直接写在项目 `package/manifest.json` 的 `dependencies`（插件 id 数组，例如 `["turso"]`）；新脚手架的 `dependencies` 默认为空数组。
- 导出/发布时会把页面快照里的动作与 `FlowRun` 的 `flow` 引用改写成应用命名空间：打包插件的能力地址变为 `<app>.<dep>.<cap>`，`flow.start` 地址与 flow 内部 id 变为 `<app>.<flow>`，flow 定义的 `uses`/`bindings` provider 固定到应用服务 `<app>`（core/builtin 地址保持不变）。编辑器里仍填宿主当前的 `<plugin>.<cap>` / `<flow>`，预览使用宿主地址；发布产物不依赖宿主里另装同名插件。

### 从项目到应用 UI

1. 在项目工作台新建项目和页面，进编辑器；把「插件能力」「流程」描述符拖进画布，表单、动作与 `FlowRun` 会自动生成；
2. 在「预览」里填写入口表单、起 flow、处理 human/wait signal 表单，确认进度/结果/非法提交/暂停继续取消都与宿主一致；
3. 回项目工作台点项目行「发布」，填应用 id/名称/版本/入口页面/平台，发布计划通过后选择精简包或完整包发布到本地 catalog 或远程目标；同一应用再次发布会自动 patch+1 并保留旧版本包；
4. 在 svcd 控制台「上传安装」或由宿主安装该 `.spk`：精简包会按引用锁经 store 下载缺失组件，完整包内嵌载荷可离线安装；失败时列出缺项且不留半装状态；
5. 安装后主列表只多一个应用服务条目，打开应用 UI 即可运行；展开手风琴查看依赖子插件、打开子插件界面、按应用编辑配置 tabs；编排页的应用 flow 按应用分组且只读，可复制到根级；升级/卸载按引用计数保留仍被依赖的载荷与实例。

**预览服务**由插件在 Rust 里启动（std TCP，无框架），供编辑器画布资源、AOT 预览/导出和 `/p` 独立预览使用；工作台首页预览走宿主静态服务 + 插件 RPC：

```text
/                页面索引（已保存页面 + AOT 链接）
/p/<name>        交互预览：runtime 渲染、导入组件、动作/双向绑定
/aot/<name>      AOT 静态 HTML（内联 CSS、无 JS，可直接部署）
/api/page/<name> 页面 JSON
/api/components  内置 + 导入组件 catalog
/api/component/<name>  编译后的客户端实现 + 适配器 + CSS
/api/status      编译栈状态：ready / serverReady / 上次渲染耗时
/assets/* /rt/*  编辑器运行时 chunk（和编辑器共享同一份 Svelte 运行时）
```

默认监听 `0.0.0.0:7788`，端口被占用时退到随机端口；`WEBXUI_PREVIEW_BIND` 可改成指定地址。
本机回环请求直接放行；局域网请求必须带宿主登录会话且宿主启用了认证，否则返回 401（见「边界」）。

导出走独立 worker 池：QuickJS 是单线程的，`WEBXUI_ENGINE_WORKERS`（1..8，
默认 2）决定并行 VM 数，多页文件按页分发；热态 4 页导出 1 → 4 个 worker 约
876 → 347 ms。预览与 `/aot` 静态产物对文本响应回 gzip（运行时 108 KB → 51 KB）。
开发自检：`--selftest` 导三页；`--export <页面名>` / `--export-file <文件 id>`
把一页或整份文件写成站点目录。

装载编译栈（Svelte 编译器 + 64 个组件的 SSR 编译）要 2～3 秒。插件启动后在
后台线程里分层预热：`/api/components` 只读组件目录，根本不建 QuickJS worker；
SSR 那一层按 80 ms 切片编译，交互请求随时插队。所以第一个预览页是几百毫秒，
不是几秒；预热是否装完看 `/api/status` 的 `serverReady`。带内容哈希的构建产物
（`/assets/*-<hash>.js`）回 `immutable` 缓存，`/rt/*` 与 HTML 回 `no-cache`。

## 组件

内置 64 个组件以 `.svelte` 源文件存在 `package/payload/web/components/`，**不是**
`include_str!` 进二进制。引擎启动时从磁盘读；缺目录会显式报错。

导入组件放在 `$SVCD_DATA_DIR/components/<Name>/`：

```text
component.json        { format, name, title, description, catalog, entry }
<entry>.svelte
assets/*              可选，按数据 URI 内联
```

导入包是 zip，可由 WebXUI 编辑器（浏览器内打包，不依赖 Node）或 `tools/pack-component.mjs` 生成。`import_component`
会先编译校验（server + client + 生成的适配器），通过才原子写入数据目录并重载引擎。AI refine 可以生成
`components` 草稿并由编辑器自动打包导入；`catalog.category=ai` / `catalog.origin=ai` 标记 AI 组件，编辑器据此
把它们放进独立的「AI 组件」分组，并限制 AI 只能更新 `origin=ai` 的组件。组件更新会刷新 catalog 与 runtime，
AOT 导出仍使用同一份导入组件目录。SPK UI Pack 的 catalog、组件源码和 TS helper 也接入 AOT（helper 会转为合成的 Svelte module）；声明 `platforms.web.ssr !== true` 的 pack 组件在导出计划里强制为客户端 `only` 岛，不做 SSR，避免浏览器 API 在服务端执行。Pack 安装、启用或卸载后，编辑器刷新 SPK 页签会触发 AOT/预览 worker 重建，不需要重启插件。
编辑器「AI 组件」分组项上有删除入口（`remove_component`）；如果组件仍被当前文件任一页面引用，会先提示
移除页面里的实例。组件安装/更新/删除后导出 worker 会重建，避免 AOT 继续使用旧源码缓存。

v1 约束：

- 单文件组件，`import` 只允许 `svelte` / `svelte/*`；相对导入和其它依赖不在范围内；
- 导入组件不要求把 props 转发到根元素：适配器用 `display: contents` 的包装层承载
  `data-a2ui-*`，画布靠它命中和量尺寸（否则自定义组件的选中框画不出来）；
- `catalog.slots` 支持 `child` / `children` 与命名槽（`trigger`、`footer` 等），
  不支持 `tabs` / `items` 面板数组槽；
- 资源只支持 `./assets/x.png` 形式（CSS `url()` 或字符串字面量），导入时内联为
  data URI；单包 ≤ 8 MiB，资源总计 ≤ 4 MiB；
- 组件名 PascalCase，不能与内置组件重名。

示例见 `samples/status-pill`（带 assets + children 槽）和 `samples/gauge`（无插槽）。

## 页面

项目文件在 `$SVCD_DATA_DIR/files/<id>/`：

```text
current.json          工作文档（pages + revision）
versions/<n>.json     不可变版本快照
assets/<hash>-<name>  图片/字体资源（引用地址 /f/<id>/assets/<name>）
```

旧的 `pages/<name>.json` 会先以只读的 `default` 文件出现（`synthetic: true`），第一次保存后落成真实文件，不做破坏性迁移。

单页格式（文件里的一个 `pages[]` 元素）：

```json
{
  "format": "webxui-page/1",
  "name": "home",
  "title": "首页",
  "revision": 3,
  "updatedAt": 1797041341,
  "snapshot": { "surfaceId": "...", "components": [] }
}
```

数据目录与插件版本目录分离，所以**升级/重装插件不会丢导入组件和文件**。

版本：`versions/<n>.json` 是不可变快照，`save_version` 打点，`restore_version` 恢复，
`delete_version` 删除单个历史记录（不影响当前工作文档）。带 `page` 参数时是页面级
版本：历史按页面文件隔离，恢复只回滚该页面；旧的不带 `page` 的记录仍是项目级版本。
（恢复前把当前文档存成 `before-restore-<n>`，所以恢复本身也能再回滚）。

资源：`assets/<hash>-<name>` 存图片/字体，单文件 ≤ 8 MiB、项目总量 ≤ 64 MiB，
只允许 png/jpeg/webp/svg/woff2。页面里保存稳定逻辑地址 `/f/<id>/assets/<name>`；
预览服务按这个路径出图，编辑器画布通过预览 base 解析。删除只允许未引用资源；
存版本时把当前页引用的资源复制进 `versions/<n>.resources/assets/`，恢复版本会把
缺失的资源补回 live 目录。

`.wxui` 有两种形态：没有资源时仍是 `webxui-file/1` 的 JSON；带资源时是 zip，
内含 `document.json` + `assets/`，导入走 `import_file_archive`，会重写页面里的
`/f/<旧 id>/assets/` 到新项目 id（冲突时自动加后缀）。旧的 JSON `.wxui` 仍可导入。

还没做：Project > File > Page 的项目层级。

预览地址由插件自己的服务给出：

```text
http://127.0.0.1:7788/p/<name>
```

## 能力

| 能力 | 作用 |
| --- | --- |
| `pages` | 三个内置示例页 |
| `render` | snapshot → 完整静态 HTML（内联 CSS） |
| `components` | 内置组件名 + 已导入组件的 catalog 条目 |
| `import_component` | 上传 zip，校验后写入数据目录 |
| `remove_component` | 删除导入组件 |
| `component_module` | 编译导入组件的客户端实现/适配器/CSS |
| `ui_packs` | 只读发现已安装且启用的 SPK UI Pack（读取宿主插件根，同一 pack id 保留最高版本；含 `agent` 与 `agent-test` 并存时的去重；组件数为 0 的占位 pack 不进列表） |
| `ui_pack_install` | 把已安装 Svelte UI Pack 的组件目录复制到目标项目 `webxui/components/<Name>/`（不覆盖已有组件）；构建与预览交给项目 Vite |
| `svelte_files_list` / `svelte_file_read` / `svelte_file_write` / `svelte_file_delete` / `svelte_build` / `svelte_preview_sources` | 标准 Svelte 页面/组件源码读写与乐观锁（旧 A2UI page API 已移除）。编辑器浏览器预览用 `svelte_preview_sources` 读取 `webxui/` 只读源码：传 `blob:true` 时写入宿主 blob 并返回 `$blob`（编辑器读 `/api/v1/blobs/<id>`），不支持 blob 时回退约 250 KB/页的 `files/next/built` 分页；不调用 Node、不编译。`svelte_build` 仅用于可选完整应用构建/导出与预览路由（需要 Node/pnpm）；`island:true` 仅保留兼容 |
| `list_files` / `get_file` / `save_file` / `delete_file` | 项目文件读写；`save_file` 支持 `checkpoint` 与 `expectedRevision` 乐观锁 |
| `create_file` / `duplicate_file` / `import_file` | 新建空项目（0 页、r1 起步）、复制内容、导入 `.wxui`（校验 pages 后落盘） |
| `save_version` / `list_versions` / `restore_version` / `delete_version` | 命名版本、历史列表、恢复（恢复前自动存 `before-restore` 版本）、删除历史记录 |
| `list_assets` / `get_asset` / `upload_asset` / `delete_asset` | 项目资源读写；旧文件项目存 assets 并使用 `/f/<id>/assets/<stored>`；标准 Svelte 项目存 `webxui/public/assets` 并返回相对 `assets/<stored>`，随 Vite 构建进 dist；上传走 `$blob`，单文件 8 MiB / 总量 64 MiB，未引用才能删 |
| `export_file_archive` / `import_file_archive` | 带资源的 `.wxui` zip 导出/导入；导入重写 `/f/` 项目 id |
| `export_site` | 整份文件 AOT zip；资源进 `media/` 并改写页面 URL；`navigation: "hard" | "soft-document"` 切换 MPA / SPA 软导航 |
| `export_page` | AOT 导出静态 HTML（按页面名或 snapshot） |
| `preview_url` | 预览服务地址；给 `name` 时返回 `/p/<name>` |
| `status` | 引擎状态、组件数、上次耗时 |
| `refine` | 把 AI refine 的 messages 透传给宿主 `openai.chat`（非流式）；API key/模型在系统组件 openai 配置里，WebXUI 不持有 |
| `save_refine_session` / `get_refine_session` / `list_refine_sessions` / `delete_refine_session` | AI refine 会话历史：插件数据目录 `refine-sessions/<id>.json`，原子写；列表按 project/page 过滤并清理超过保留期的会话；删除会级联删除图片目录 |
| `get_refine_config` | 读取活动配置里的 refine 参数：format / maxRounds / maxDurationMs / roundIntervalMs（工作台只从同一配置读取 `workbench.serial_development`，仅作用于显式 ticket-scope worktree 调用） |
| `get_refine_asset` | 读取会话图片：保存时 data URL 抽成 `refine-sessions/assets/<session>/` 文件，这里还原成 data URL |
| `cleanup_refine_sessions` | 删除超过保留期（默认 30 天，可传 `retentionDays`）的 refine 会话，返回删除数量 |
| `wb_project_auto_approval_get` / `wb_project_auto_approval_set` | 读取/保存复杂项目的 question 阶段与 Agent 工具调用自动审批设置（version 2）；设置存宿主侧项目注册记录，默认全关；G1/G2/G4 保持强制 gate；get/set 均 best-effort 同步 Agent `managed_policy_update`，失败写入 `managed_policy_sync_error` |

`save_file` 的乐观锁失败时返回机器可读的 `CONFLICT actual=<n> expected=<m>`：编辑器据此
区分「版本冲突」与普通错误，不靠中文文案匹配。

`render` / `export_page` 的结果上限 512 KiB（宿主单帧 1 MiB）。

## 构建

```bash
# 仓库根
plugin-tools build --platform x86_64-pc-windows-msvc
plugin-tools check dist/webxui-0.1.0-x86_64-pc-windows-msvc.spk
```

插件构建本身不需要 Node；`build.sh` 在仓库内会先 source `tools/cross-env.sh`。

提交前刷新编辑器/组件产物（开发机，需要 WebXUI 仓库与 pnpm）：

```bash
# 1) 在 WebXUI 仓库构建编辑器 + 预览并生成源码模板
pnpm build:editor
pnpm source-kit
# 2) 本仓库同步（会改 package/payload/web/editor、preview.html、components/、source-kit.json）
node scripts/sync-editor.mjs --webxui ../../../webxui
```

Node-free 发布前端生产编译器资产（开发机需要 Node/pnpm；插件运行时不需要）：

```bash
cd <webxui>
pnpm run build:frontend-builder -- --out <plugin-repo>/tools/cli/assets
```

生成 `tools/cli/assets/production-compiler.js`（QuickJS 内运行的整站 Svelte 生产编译器）与
`production-runtime.js`（预构建 Svelte 客户端运行时）；来源/哈希见
`tools/cli/assets/FRONTEND_PROVENANCE.md`。QuickJS 执行模块与资产归 plugin-tools，
WebXUI、plugin-tools CLI 与 template core 共用同一实现。发布时 `publish_app` 把
`frontend`（默认 `auto`）传给 template core：标准后端 `build.sh` 由 plugin-tools 先用 QuickJS
预构建前端（rquickjs，120 s 超时、512 MiB 内存、32 MiB 线程栈），再执行该后端 `build.sh`
的后端步骤，不需要 pnpm/Vite；QuickJS 不支持的页面（例如第三方 npm 依赖）失败且环境有 pnpm 时回退 Vite；`frontend:"quickjs"` 禁止回退，`frontend:"vite"`
强制旧路径。

## 安装与验收

```bash
plugin install dist/webxui-0.1.0-x86_64-pc-windows-msvc.spk
plugin start webxui
plugin status webxui
```

无宿主自检：

```bash
package/payload/bin/webxui --selftest
```

会列出内置/导入组件数量并渲染三个快照；任何一页 `css_missing != 0` 或抛错都以
非零退出。

开发循环：

```bash
cargo fmt --check
cargo test
```

跨仓端到端验收（真实宿主 + 浏览器 + fixture 插件/flow/store + 精简/完整包、共享依赖、配置 tabs、子插件 UI、升级/卸载与失败路径）在 webxui 仓运行 `pnpm accept:e2e`（`scripts/e2e-acceptance.mjs`）。

## 布局

```text
assets/                  ← 框架资源（编译器/bundle/server runtime/helpers/base.css）
package/
├── manifest.json
└── payload/web/
    ├── index.html       项目工作台（顶栏 + 项目树 + 预览）
    ├── preview/         预览页（内置服务在 /p/<name> 提供）
    ├── editor/          编辑器静态产物（含 rt/* 共享运行时入口）
    ├── components/      63 个内置组件源码（引擎运行时读取）
    ├── projects/        工作台的样式与逻辑（app.css / app.js）
    ├── ui/              三个预渲染 + hydrate 示例页（保留做回归，不再从首页入口）
    ├── build/ vendor/   示例页 ESM 与 Svelte 客户端运行时
    └── plugin-ui.mjs
samples/                 示例组件包（source + zip）
scripts/sync-editor.mjs  开发机同步脚本
src/main.rs              协议壳、能力、--selftest
src/engine.rs            QuickJS 渲染线程、组件编译、运行时模块
src/components.rs        组件目录、zip 导入、包校验
src/pages.rs             页面存储
src/preview.rs           内置预览/静态服务（std TCP）
```

## 边界

- 预览服务默认监听 `0.0.0.0:7788`，但**局域网请求有登录门禁**：页面、AOT、导出包、站内资源与 `/api/v1` 代理都会先向宿主确认登录会话与认证开关，未登录返回 401；本机回环直接放行。`/assets`、`/rt` 等共享运行资源与带 token 的 `/plugin-ui` 路径不做会话校验；宿主未启用认证时远程访问一律拒绝。`WEBXUI_PREVIEW_BIND` 可改回指定地址。
- 预览服务是插件进程内的一个线程，不走宿主反代，也不影响协议通道；`plugin stop`
  随进程一起结束。
- 编辑器与组件导入、工作台首页预览走宿主 `/plugin-ui/` 与能力 RPC；AOT 与独立
  `/p` 预览、页面 JSON 仍走预览服务。
- 导入组件不支持相对导入、npm 依赖、面板数组槽；需要这些时先在 WebXUI 侧打包成
  单文件组件。
- 文件/版本/资源已经有数据层、自动保存、冲突保护、资源面板与 `.wxui` 导入导出；
  Project > File > Page 的项目层级仍在后续迭代。
- 本地完整验证在 `x86_64-pc-windows-msvc`；其余 6 个平台沿用仓库交叉/发布矩阵。`armv7-unknown-linux-musleabihf` 已通过 WSL 交叉工具链完成 release 构建验证（ADR-0163），macOS 两个平台仍由仓库 `macos-15` runner 验证。

## 许可

Apache-2.0。内嵌的 Svelte 编译器与运行时来自 `svelte@5.60.2`（MIT）；设计 tokens、
组件源码与编辑器来自 WebXUI（Apache-2.0）。

## 标准应用后端 runtime

标准 Svelte 工程的后端由所选后端模板决定：Rust 的 `src/main.rs` 是薄入口，通用 `ping` / `state` / `bootstrap` 能力由 `sdk/rust/webxui-app-runtime` crate 提供（依赖通用 `svcd-plugin`）；C 的 `src/main.c` 与 PowerShell 的 `src/main.ps1` 同样是薄入口，runtime 分别由 `sdk/c/webxui_app_runtime.h` 与 `sdk/powershell/WebXuiAppRuntime.ps1` 提供，并在创建项目时由后端模板 vendor 到工程。三者 state 语义一致（JSON Pointer 的 `load` / `save` / `delete` / `get` / `set` / `patch`，状态落插件 data 的 `state/state.json`）；bootstrap 通过保留在 SDK 进程内的 token 排队 `svcd.call` 调 `turso.migrate`。旧 Rust 模板在发布准备或源码导出时幂等迁移；自定义后端可在入口中包装 runtime 并同步 `package/manifest.json` 的 capabilities。
