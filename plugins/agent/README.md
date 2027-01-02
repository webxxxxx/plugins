# agent


`agent` 是编程 agent 的 SPK 插件壳：把 `plugins/agent/core` 的 `agent-core` 库接到 svcd 宿主上，并提供参考 DSH 的原生网页工作台。它补齐了“插件壳 + 前端 + 会话闭环”，而不是另起一套运行时。

## 能做什么

![工作台界面示意（mock 数据）](docs/preview.png)

- 打开插件 UI（`/plugin-ui/agent/`）就是 DSH 风格工作台：左侧会话列表/工作区信息，中间消息流，底部输入框。
- 亮/暗主题：品牌行主题按钮切换并保存到 `localStorage`，未手动选择时跟随系统偏好；首屏绘制前应用主题避免闪白，暗色样式覆盖聊天、工具卡片、侧栏、设置与移动端控件。
- 输入任务后会调用 agent-core 的流式模型 provider；文本增量、工具调用、压缩、usage、错误与完成事件通过插件的 SSE 事件流实时推到页面。
- 项目管理：配置 `workspace` 只是**默认项目位置**，新建项目可选择任意父位置（不选则使用默认位置），在 `<位置>/<名称>` 创建目录并初始化 `.scratch`；项目以插件 data 下的 `projects.json` 注册表为准（名称唯一，目录必须包含 `.scratch`，首次启用注册表时纳入默认位置下已有的直接子项目；已登记项目的 `.scratch` 被外部删除时，下次选择、创建会话或操作项目会自动补回），支持通过内置目录选择器打开任意项目文件夹并登记（缺少 `.scratch` 时自动创建，不移动或复制文件，已有会话按 workspace 路径自动归组）；打开或新建项目后立即选中并重绘主区域，空项目显示“创建会话”入口，点击已选中的空项目标题也会重绘该入口；侧栏按项目分组展示会话，分组可展开/折叠（本地持久化，单击文件夹图标或已选项目标题即可切换），点击项目即选中并持久化，活动会话只有在属于选中项目时才显示为选中会话；选中项目没有选中会话（例如空项目）时主区域显示“创建会话”入口并隐藏输入区，点击后在该项目下新建或复用空会话；选中的项目包含当前选中会话或新建会话时自动展开该分组并展示新会话；根目录或未登记路径的会话归入“未分组”；活动项目持久化；设置页和侧栏项目标题操作支持重命名、迁移工作空间（移动项目目录到新的父位置，同步项目注册表、会话 `meta.workspace`、活动状态并通知面板迁移 Deck 偏好）与删除；删除项目时移除登记与会话，若删除的是当前活动会话所在项目，优先切换到剩余既有会话（按侧栏顺序，跳过已归档），没有剩余会话时再由状态刷新创建替代会话；空项目（除 `.scratch` 与 `.deck-cache` 外无其它内容）删除整个项目目录，项目目录包含其它文件或目录时删除 `.scratch` 与 `.deck-cache` 并保留项目文件；侧栏「未分组」也提供迁移工作空间操作，将其遗留工作空间目录迁移到新的父位置，缺少 `.scratch` 时自动创建并全部登记为项目、自动归组；目录选择只读枚举子目录（`list_directories`），不读取文件内容。
- 设置页：侧栏底部改为设置图标与上下文 token 计量（原工作区/模型状态块已移除）；设置弹框包含 Agent 预设管理（内置 Standard 与编程模式 + 自定义预设：附加系统提示词/技能目录/审批策略/工具组/宿主工具白名单/顶层宿主工具/顶层内置工具（四个工具字段使用可搜索分组多选徽标，提供继承/显式空/自选三态；候选来自实时宿主目录，新增插件自动可见），对新建与切换后的会话生效；所有预设（含内置）均可编辑并持久化覆盖，内置预设可“恢复初始预设”） 、MCP 管理（服务器命令/参数/环境变量与项目分配）和项目管理（打开/新建/重命名/迁移工作空间/删除，复用 Deck 风格的内置目录选择器）；模型与 provider 配置统一由 `openai` 系统组件管理，Agent 设置页不再提供全局模型配置；所有会话/项目对话框使用自定义弹框，不再使用浏览器原生 prompt/confirm。
- 会话模型选择：输入框工具栏提供模型与推理等级选择器，模型列表、`context_window`、最大输出、输入类型、协议能力、推理等级与请求参数全部直接来自 `openai` core 配置的 provider 内 `models` 数组（按数组顺序列出，标记 `default: true` 的模型是默认模型），不请求各 provider 的 `/models`；可选的推理等级只来自每个模型的 `reasoning_efforts` 数组（档位名、API 参数值与档位参数都可增删改），未配置或空数组时不显示推理等级、不发送推理参数。本会话保存/展示的是 provider/model/推理档位，持久化到会话元数据，重启、切换会话与子代理继承；发起请求前按模型映射把档位换成 API 参数值（`off` 或空值不发送），并合并模型的 `params` 与选中档位的 `reasoning_efforts[].params` 到请求体（键名任意、值保持 JSON 类型，会话级 `extra` 可覆盖；协议关键字段由共享 SDK 拒绝覆盖），未选择档位时不发送推理参数，不在模型档位内的 `reasoning_effort` 在 `session_set_options` 被拒绝；切换模型时按模型 `context_window` 更新上下文策略（未配置时为内置回退值 128000）；`provider_catalog` 直接转换配置，不向页面暴露 API Key。
- Provider 协议与原生延迟工具：按会话选择的 provider `api_format` 路由到 `svcd-llm` 的 Chat Completions、Anthropic Messages 或 Responses provider；Anthropic Messages 适配 thinking block + signature、图片、usage/cache、tool_use/tool_result 与 defer_loading，Responses 适配 input items、function_call/function_call_output、reasoning item、客户端 tool_search/tool_search_call/tool_search_output、SSE 与 usage/cache。`deepseek-flash` 或模型元数据 `api_capabilities.anthropic_messages` / `api_capabilities.responses` 声明支持时，宿主工具按原生协议加载（Anthropic 用 `defer_loading` + `tool_reference`/`tool_addition`，Responses 用客户端 `tool_search` + `tool_search_output` 重放）；`tools_search` 结果的 `tool_references` 持久化到消息 JSONL，压缩/恢复后保持可调用，下一步可直接调用已加载工具；`deepseek-v4-pro`、显式禁用能力的模型或 Chat 格式自动回落 `host_tool_loading` 的 meta/upfront 路径；工具结果引用上限 8 个，超出提示走 `tools_call`。
- 子会话与后台活动：顶栏提供“子会话”与“后台任务”入口；子会话弹窗只展示子代理会话树/运行中子代理；后台任务弹窗只展示主会话运行状态与后台任务（统一展示进程 job 与自动转后台的调用作业，无 `command` 的调用作业用工具/类型标签，如“子代理 · subagent”“执行命令 · exec”，保留已结束/已中断状态与 `job_settled` 静默刷新），不再混入子会话数据；顶栏后台任务数字固定为后台作业（jobs，含已结束直到清空）的总数，不把主会话当前回合状态行计入，运行中状态用圆点表达；移动端“更多”菜单复用同一口径；解析父会话 subagent 工具结果展示子会话树/运行中子代理，子会话从顶层列表隐藏；subagent 支持可选 `name` 简短任务名，标题优先显示 name（无 name 时从 prompt 生成短标题；评审类子代理按系统提示与工具说明必须把被评审票号/任务号写进 name，如 `Standards 审查 #1 4315321`；旧评审标题缺票号时从 prompt 或同一评审对象的另一轴标题补齐），子会话列表按父会话 spawn 顺序稳定排序（pending 与 children 合并排序，不再随刷新换位），副标题显示 access 与任务摘要；点击子会话在聊天框顶部独立只读 tab 中查看（可关闭；子会话持久化消息由 SSE `agent_event(subagent_progress)` 触发刷新，消息未变化不重绘，消息变化重绘会保留已展开的思考过程/工具详情与滚动位置）；会话行显示运行中/子会话运行中状态点与子会话数。子会话弹窗支持删除已结束子会话（含下级子会话日志）与清空已结束项，运行中/待开始子会话保留；删除会清理该子会话的日志、附件、上下文、索引与后台任务快照，不删除 workspace/worktree 文件；删除根会话时会级联删除其全部子会话。
- 实时更新走事件通知：前端不再运行 2 秒 `pollTimer`；上下文用量由 SSE `context_usage` 推送（带 `session_id` 校验），后台任务注册/转后台/取消/删除由 SSE `job_changed` 推送，任务结束仍用 `job_settled`，子会话持久化消息由 `agent_event(subagent_progress)` 触发按需刷新；SSE 重置时全量 `refresh()` 对账。运行耗时不使用常驻计时器，只在事件驱动的状态/消息重绘时刷新（不发 RPC）。宿主工具目录按 `svcd.services` 的 `enabled=false` 过滤禁用插件（tool-only `enabled=true, state=stopped` 保留），并订阅宿主 `service.state_changed` 事件在启停后标脏、下次调用重建核心；旧宿主无该主题时回退只订阅 `service.config_changed`。
- 多会话管理：会话列表、新建、切换、重命名、归档/取消归档与删除；活动会话与标题、最近一次用户输入时间元数据保存在插件 data，重启插件后可恢复并 resume；活动会话运行中时拒绝切换/新建/归档/删除，避免并发工作区 lease 冲突；删除活动会话会在同项目自动新建活动会话；侧栏会话行显示最近一次用户输入时间，不显示 session id。回合开始（含 WebXUI 等在后台会话启动的回合）会经 `notifications/message` 推送 `state running:true` + `turn_started_at_ms`，会话列表据此即时显示后台会话的运行中指示与计时；回合结束由 `turn_done`/`sessions_list` 刷新收敛未读标记。会话目录索引快照保存在插件 data 的 `session-catalog.json`（不写入用户项目目录），正常启动读取快照，只有快照损坏或上次会话元数据变更未完成时才扫描会话 `meta.json` 重建；项目归属、会话计数与子会话关系由内存目录直接查询，切换会话不再遍历全量会话或重复规范化项目路径。目录维护单调递增的 `revision`，`sessions_list` / `projects_list` 响应携带该版本；会话创建/删除、重命名、归档/置顶、项目变更和活动会话切换后广播 `session_catalog_changed` 事件，前端据事件防抖刷新列表（项目类变化同时刷新项目列表），不重新读取当前会话详情。
- 空会话复用：新建会话（侧栏/面板/斜杠命令等所有入口统一走 session_new）在目标项目已存在空会话（无消息、未归档、未运行）时直接复用并切换，不再创建重复空会话；运行中的当前会话不可删除，非运行中的当前活动会话允许删除，删除后优先切换到同项目下一个既有会话（按侧栏顺序，跳过已归档），同项目没有其它会话时才创建替代会话。新建或复用后继承原活动会话的 mode 与 auto_approve 覆盖（原先未设置则不写入），避免从完全权限会话新建会话后突然失去外部工作区文件访问权限。
- 子代理回传瘦身：`subagent` 工具只回传有界最终输出（超过 8000 字符时写入父会话 spill 文件并在输出预览中返回路径与头尾预览，spill 不可用时截断并明确标注）、`session_id`、`workspace`、`access`、`usage`、`status` 与统计（事件数、工具调用数、压缩次数、是否被取消）；最终输出按 DSH 规则取最后一条非空 assistant 消息，没有非空消息时回退流式文本；系统提示与 `suggest_next_steps` 说明要求子代理把完整结果放在最终回答里，避免先写完整汇报再调用工具后只留一句收尾。不再回传 Debug 事件数组，完整事件留在子会话日志，失败仍以工具失败回传并持久化错误。
- 子代理会话隔离：子代理创建时把 root_session_id 持久化到会话 meta；左侧会话列表排除所有子会话（meta 关联、父 transcript subagent 结果、以及旧数据中首条用户消息与父会话 subagent prompt 精确匹配的孤儿子会话），孤儿子会话仍会在主会话的子会话弹窗中显示并可打开只读 tab。
工具检索（`grep`/`glob`）跳过 target、node_modules、.git、.worktrees、__pycache__、.venv/venv 目录，grep 跳过 >2MB 文件并周期性让出执行权/检查取消；从子会话 tab 切回运行中的主会话时先从后端刷新 transcript 再重绘，避免思考过程/工具步骤因本地缓存过期而消失。顶部聊天标签栏隐藏横向滚动条但保留正常横向滚动，鼠标垂直滚轮在标签栏上会转为横向滚动；标签之间有分隔和激活背景/描边，打开或切换标签时自动滚动使当前标签与关闭按钮完整可见，避免关闭 X 被右侧功能图标遮挡。
子会话运行状态：运行中的子会话由父会话进行中的 subagent 工具调用匹配为 pending，显示加载指示与「运行中」并可打开只读 tab；已结束且最后有 assistant 最终回复的为 done，否则标记 interrupted（弹窗显示「已中断」，仍可删除），避免进程重启遗留的半截子会话伪装成已完成。存储层按原样返回持久化消息，中断工具调用的合成结果只在会话恢复时补入模型历史，不再把正在执行的工具调用误判为已结束/中断。同一标题/任务因中断重试产生的重复子会话只保留一条（优先 done，其次最新 id），运行中的 pending 匹配项不会重复显示为已中断子会话。查看子会话或文件 tab 时，主会话实时思考过程、工具调用、正文、错误与审批卡片不会串入当前视图；切回运行中的主会话时自动刷新完整过程。
- 移动端布局（≤760px）：侧栏折叠入口融入顶栏而不是悬浮——聊天区显示时按钮在主窗口顶栏左侧，点击后全屏只显示工作区并把同一按钮移入品牌行左侧，再次点击恢复聊天区；按钮使用与 DSH 侧栏展开按钮一致的 `panel-left-outline` 圆角面板+竖分隔线图标（不再是 `×` 或箭头），且不占用左右/顶部避让内边距。聊天区底部输入框默认收起，只显示“开始输入”按钮，点击后展开输入区并聚焦输入框，展开后用户滚动聊天区会自动收起输入框并保留草稿；顶栏只保留“子会话”与“更多”竖向三点菜单（后台任务/压缩上下文/刷新），标题单行省略；设置页 tabs 移到顶部横向滚动、内容纵向滚动且弹框占满可用视口；“回到底部”为消息区右下角圆形箭头图标；子会话/后台任务弹窗移动端居中显示；切换/新建会话自动收起侧栏，使用 100dvh 与安全区适配。
- 对话右侧历史导航条：固定间距刻度、当前轮次高亮、悬停/聚焦预览（用户输入 1 行 + 回复 3 行）、点击滚动跳转；跳转按真实 DOM 位置对齐并连续校正虚拟列表测量后的偏移，精准停在用户输入消息开头（滚动容器顶部 16px 内边距处）；默认显示最近 20 轮，点击最开头刻度时异步加载更早 10 轮并前置，可连续分页；窄屏隐藏。
- 显式技能命令（`/ask-matt`、`/skill:name`）会把原始命令保留为用户消息；技能正文以隐藏上下文（DSH 风格 `<skill_content>`）注入模型，并在界面显示为可折叠的“已注入技能”上下文行，不会冒充用户输入。
- 当前会话页正文渲染标题、段落、粗斜体、行内代码、围栏代码块、列表、引用、链接与图片，所有文本转义、URL 白名单，支持流式刷新；公式、Mermaid 与 question 由扩展桥接入。
- 文件预览：会话页通过文件预览对话框查看图片/文本、下载并定位文件；附件入口来自消息轮次映射，待发送图片在输入区本地缩略图预览。
- 扩展运行时与设置页：Agent 内置 `payload/web/agent-extensions.json` 声明内置扩展，宿主的插件目录索引提供外部 SPK 扩展声明；Rust `ExtensionCatalog` 缓存声明，`ExtensionRegistry` 结合类型注册表与 `data/extensions.json` 的启用状态计算 active/disabled/plugin-disabled/missing/incompatible，并只从 active 扩展收集结构化 `model.syntax` 注入模型系统提示（固定格式参考区段，未知 model 字段判为不兼容，外部扩展不能注入任意系统提示）。设置页新增“扩展”列表：显示来源、版本、类型、权限、状态与不可用原因，提供启用开关与“打开来源插件”入口；来源插件配置仍在自己的页面里，模型/MCP/预设/项目仍是 Agent 核心设置。新增扩展类型只需新增类型模块并注册，内置与外部扩展走同一协议（`protocol: 1`，`id` 为 `<pluginId>/<extensionId>`）。
- 会话标题：`session_new` 支持可选 `title`（Deck 任务列表/详情新建会话直接传任务标题，不走 AI）；普通新建会话在首条用户消息后异步调用独立标题请求生成简短标题，经 `session_title` 事件更新并持久化，失败保留默认截断标题；已有标题或用户手动重命名后不会被覆盖，标题请求不进入主会话上下文。
- 扩展资源懒加载：内容/交互扩展入口只在扩展状态为 active 时由运行时动态导入；Mermaid 的 `mermaid.min.js`、公式的 KaTeX JS/CSS/字体以及查看器模块都只在对应扩展启用且实际命中渲染内容后才请求，扩展停用时不加载相关入口与 vendor 资源。
- 内容/交互扩展运行时：前端扩展桥按 active 状态动态加载 content / interactive 入口，支持 text / fence / math 增强挂载（外部 turn 增强另见 #113），内置 Mermaid、公式、question 与产出文件扩展（产出文件由原生 UI 按扩展 active 状态显示）；外部插件扩展先经宿主 `ui-token` 解析到来源插件 web 根；停用/替换时卸载清理并回退代码块/原文，主题变化重渲染。
- 通用面板扩展宿主：`panel` 扩展按 `placement`（`topbar` / `sidebar` / `drawer` / `composer`，缺省 `topbar`）在 会话页对应入口出现在头部、侧栏或扩展入口条；首次打开时通过宿主 `POST /api/v1/plugins/<id>/ui-token` 获取来源插件 UI token 并在右侧抽屉 iframe 加载，面板桥负责协议 v1 的消息校验、令牌/入口校验与消息构造；iframe 只收到 `init` / `theme` / `context`，面板命令 `insertPrompt` / `newSession` / `openFile` / `revealPath` / `notify` / `close` 映射到前端动作；`insertPrompt` / `newSession` 可携带 `attachments`（File 数组，最多 8 个、单个 ≤20MB），宿主会先把它们作为附件上传到当前会话/新会话的 composer，再填入提示词；关闭抽屉或 token 临期自动清理；抽屉具备焦点陷阱/Esc 关闭与恢复焦点。旧版输入框上方 pin/摘要胶囊交互未迁移，跟踪 [#113](https://github.com/webxxxxx/plugins/issues/113)。
- question 题目展示：题号按用户轮连续编号（后端随 state / session_view / turn_done 返回 question_ordinals），选项带字母编号；扩展桥在助手消息原位置渲染单选/多选控件和每题可选自由填写框，待选与文字草稿写入 interaction store，已答状态按用户消息 metadata 的 `interaction_responses` 重放并锁定；可选选项、仅填写文字或两者并存提交，下一轮只携带受控的 `selected`/`freeText`。题目可选 `recommendation`（`{"selected":[option_id,...]}`，须引用当前题目选项 id，单选恰好一个、多选至少一个），合法推荐随会话索引与 `pending_interactions` 透传并在对应选项上显示“推荐”标记，不自动选中；畸形推荐只被忽略，保留题目。题目 id 仍为小写字母数字/下划线/连字符；选项 id 首字符可为 ASCII 字母或数字，其余允许字母数字、`_`、`-`、`.`、`+`，最长 64，前端与核心一致。选项 `label` 上限为 2000 字符（按 Unicode 码点计数，前端按任意位置折行显示），单题 JSON 总量上限仍为 16 KiB。
- 通用交互协议（`interactions`）：Rust 侧 `InteractionKind` 可注册（当前内置 `question`），`chat` 的 `interaction_responses` 含 `kind`、`interactionId`、`sourceMessageIndex`、`selected` option id 与可选 `freeText`（与 `selected` 至少一项非空，可并存）；后端校验来源 assistant 消息、题目、选项、重复/越界、已提交过期与自由文本长度/控制字符，并持久化到用户消息 metadata。前端交互运行时管理扩展 kind 与渲染，按会话恢复待选/草稿、按消息 metadata 重建已答状态，并在发送时收集 responses、成功后锁定选择。
- 运行中插话（Steering）：长耗时回合运行期间发送的消息先进入待发送队列；每条队列消息带“插话”图标（闪电），点击后该条消息移出队列、立即乐观显示在聊天区并通过 `chat(steer=true)` 加入当前回合 steering 队列，在下一个模型步骤前作为 user 消息持久化并交给模型（无需等待回合完成）；模型无工具调用准备收尾时也会先处理待处理插话。带附件的队列消息禁用插话并提示暂不支持；无运行中回合时点击插话按普通发送处理。
- 操作图标：工具栏、会话行、项目、审批、代码复制、文件操作、标签关闭等操作均使用内联 SVG 图标并带 title/aria-label 提示。
- 聊天引用与消息信息：选中聊天文本弹出“引用文本”浮动按钮，点击把选区以 Markdown 引用格式插入输入框；用户消息气泡下方只显示发送时间与复制图标（不再提供单条消息编辑/重发/回退按钮）；只读子会话/文件页不显示引用操作。
- 思考过程分组：与 DSH 保持一致，加载技能上下文、工具调用（exec/read/write/Skill 等）、工具结果与模型推理收进可折叠“思考过程”，默认折叠；运行中工具完成后按 `tool_call_id` 回填 `输出`（`session_state` 取已落盘结果，失败重试一次，回合结束历史重绘兜底）；每个可见 assistant 回复（含带工具调用的阶段回复）结束当前过程分组并输出独立正文，回复之后的新工具步骤开启新分组，同一回合内阶段回复分隔多个过程组，回复前的思考/工具先加入当前组；最终助手回答前同样结束当前组，运行中流式事件与历史重建保持同一顺序（持久化消息里的 `reasoning_content` 也作为“思考”步骤进入过程组；运行中刷新/切回主会话重绘时若最后一个节点是过程分组，会接管为 live 分组继续追加，避免同一轮回复之间被拆出额外的“思考过程”）；运行中显示最新步骤的工具目标/命令摘要（exec 优先显示模型提供的 `description`，缺省时去掉 powershell/bash 包装并截短，文件工具显示路径、搜索显示模式与范围），已完成组显示按次数排序的前三类活动摘要（不显示步数），展开正文限高 min(400px, 50vh) 内部滚动；最终助手回答仍作为聊天正文，过程项不再单独展示在聊天记录中。
- 分段历史按需读取：每会话使用 `transcript-manifest.json` + 按 4 MiB 轮转的 `transcript-NNNNNN.jsonl` 与追加式 `transcript-NNNNNN.index.jsonl`；`state`/`session_view`/`pump`/`history_turns` 与非活动会话恢复只按稳定消息序号、检查点和记录引用读取所需页与活动窗口，不再整文件加载。插件会话检索索引按会话持久化，记录已处理到的稳定消息序号并只读取新增消息增量更新标题、搜索文本、回合、子代理引用、提问序号与待回答交互；首次建立或索引版本升级才做一次全量扫描。前端在距顶部约 320px（或视口 35%）时提前预取更早消息。
- 产出文件列表扩展：内置 `produced-files` 内容扩展通过 `accepts: ['turn']` 注册每轮结尾渲染，展开 `tools_call`/`batch` 后按本轮 `write_file` / `edit_file` 及 WebXUI `svelte_file_write` 的工具入参统计改过或新增的文件，并通过 `file_exists` 过滤回合内已删除的临时文件（检查失败时保守保留）；不解析正文，不调用模型，也不进入上下文。默认显示 5 个，可展开/收起并支持点击打开与在资源管理器中定位；关闭该扩展后列表隐藏。
- 公式扩展：支持行内 `\(...\)` / `$...$` 与块级 `\[...\]` / `$$...$$` 的 LaTeX 公式，内置 KaTeX（JS/CSS/字体）离线渲染；Markdown 渲染器先生成公式占位节点，历史消息与流式输出都会由内容扩展替换为排版结果。
- Mermaid 图表：流式输出中闭合的 mermaid 围栏即时渲染为 SVG（未闭合或语法错误保留代码块）；渲染结果右上角提供全屏按钮，全屏层可用关闭按钮、点击遮罩或 Esc 关闭。
- 严格网关兼容：对要求 `system` 消息只能在开头的网关（Sage 返回 `System message must be at the beginning`），首次按错误提示把历史中穿插的 system 消息合并为一条移到请求最前并重试，同时记住该提供方的兼容模式，后续请求直接归一化；原始 transcript 不改。
- 严格网关兼容：历史 `tool_calls.arguments` 若不是合法 JSON（旧模型生成过非法参数，本地已记为工具参数解析失败），请求序列化时替换为 `{}` 再发送，原始 transcript 不改，避免新模型网关解析整段历史时报 `Expecting ',' delimiter`；上下文超限识别同时覆盖 `context limit` / `estimated input tokens exceed` 报错，可触发自动压缩恢复。
- 回合统计与正文排版：正文段落/列表/标题间距及标题配色统一调整；每个用户回合结束后在其左下角显示耗时与 token 消耗（与思考内容同为 12.5px 灰字），`duration_ms` 按用户回合累计持久化，`/retry` 继续累加同一回合的耗时与 token，回合内 spawn 的子会话（含嵌套子会话）token 一并计入；输入框下方显示当前主会话累计 token 消耗；消耗与累计 token 按输入（含缓存命中）+ 输出计算，对话结尾和输入框下方都直接展示“未命中入 / 出 / 已命中”（达到 1M 时显示 M，否则以 K 为单位；不再使用悬停提示）。`state`/`turn_done` 返回 `turn_stats`（每回合 `turn`、`duration_ms`、`usage`、`subagent_usage`、`subagent_count`）。
- 模型流超时：SSE 流只有在真正收到有效模型事件（文本/推理/工具调用/usage/结束）时才重置空闲计时；服务端只发 keepalive/注释时，超过 provider timeout 会报错并结束回合，前端不会一直停留在「运行中」。服务重启后同样自愈：运行状态由 SSE `state`/`turn_done` 事件驱动，SSE 重置时自动全量 `refresh()`；`status` 在活动会话尚未加载时返回已持久化的活动会话 id 与 `running=false`，避免界面卡在运行中；插件页面 URL 里的宿主 UI token 过期或随 svcd 重启失效时，RPC 收到 401 会自动申请新 token 并重载当前页面（保留查询串与 hash），避免旧页面停留在已失效的运行中状态。移动端输入框上方的 deck 面板摘要胶囊只显示图标，隐藏标签与计数。运行中耗时：对齐 DSH，在运行中回合末尾（过程分组/正文下方）显示蓝色呼吸的「用时 X 分 Y 秒 …」，前置时钟图标并与思考过程左侧折叠箭头对齐，文字 12px，按当前回合开始时间每秒更新，停止/取消或切到只读标签后隐藏；`state`/`status` 返回 `turn_started_at_ms`（回合开始设置、结束/失败/取消清空），刷新或重连后计时不重置。
- 下一步建议：内置 `suggest_next_steps` 只读工具接收 2~4 条 `{intro, prompt, reason, gain, cost, priority}`，按 DSH 规则校验/截断/按推荐分排序并返回不含建议明细的回执；Agent 从会话消息里的 `suggest_next_steps` 工具调用渲染输入框上方的建议气泡（悬停显示推荐分/理由/优点/缺点，点击把完整 prompt 填入输入框，关闭后当前调用不再显示，新调用/新会话恢复显示），不需要新增 SSE 或面板通道。`suggest_next_steps` 是界面建议元数据工具，不是工作过程步骤，其调用与结果不显示在“思考过程”中（DSH 没有该工具），避免在阶段回复和最终回答之间出现多余的过程组；模型上下文也会过滤该工具的调用与结果（保持 tool_call/tool_result 配对）。设置 → 通用里的“下一步建议胶囊”开关保存到插件 `data/preferences.json`，关闭时从 core 工具注册表移除该工具并重建 core，当前空闲会话立即生效，模型请求不再包含该工具定义；重新开启后恢复注册。建议胶囊固定显示在 Deck 入口胶囊上方；Deck 右侧抽屉始终在最上层（z-index 230），不被胶囊遮挡。
- 下一步建议只取最新一轮用户消息之后的 `suggest_next_steps` 调用；新一轮用户消息发出时立即清除旧建议，新回合没有新调用则不显示，避免旧建议跨轮残留。
- 上下文 token 计量：采用保守的字符启发式估算（约 3 ASCII 字符/token，非 ASCII 1 字符/token，加消息/角色/工具结构开销；图片按每张 2048 token 固定视觉预算）与提供方 prompt tokens 锚点（接受任意正 `input_tokens` 双向校正，并在切换模型、修改策略/原生延迟工具、`/clear`、压缩与修剪后重置）；估算只计入实际加载的工具，未加载的 `defer_loading` 工具按 0 计；侧栏底部设置与版本之间显示“上下文 占比% · 已用/窗口”（单位与 DSH 一致使用大写 K/M，如 `40K/128K`、`8.1M`），点击打开上下文用量弹窗（占比条、自动压缩阈值、累计用量、缓存命中与一行最近维护/累计节省），不触发手动压缩；接近阈值变琥珀色、达到阈值变红。默认压缩阈值为 `min(0.8×窗口, 窗口 − 输出预留 − 安全余量)`，安全余量默认 `min(32768, 窗口/6)`，近期保留预算为可用窗口的 16%。模型配置了 `max_output_tokens` 时，请求输出上限与输出预留统一取 `min(max_output_tokens, 窗口/4)`；未配置时输出预留默认 `min(8192, 窗口/16)`。自动压缩判定同样使用锚定后的上下文压力，用量缺失或异常时退回启发式估算。压缩触发时，仅当存在可读 spill 时才修剪工具结果：非溢出时只修剪压缩后仍会保留的尾部，不改写上一轮主请求已缓存、将离开保留窗口的消息；溢出恢复可全量修剪。修剪为头 4096 + 中间标记 + 尾 1024（JSONL 原文保持不变，模型历史通过 `tool_result_pruned` 记录恢复）；修剪后低于阈值则跳过摘要，摘要预计回收不足 `min_reclaim_tokens` 时也不改写稳定前缀（溢出恢复除外）。摘要请求不发送图片 base64（以文本占位）并过滤建议工具调用；压缩固定保留最后一条用户消息及其后的工作过程（至少覆盖最近一组工具交换）；`keep_recent_tokens` 预算优先控制长度但不再因尾部超预算而摘要掉当前用户消息。无收益压缩保护默认开启：固定前缀（系统提示与已加载工具定义）已达阈值、没有可压缩旧消息，或预计摘要回收低于 `min_reclaim_tokens` 时，压力路径跳过压缩并记录/提示 `new_session_advised`（同一回合只提示一次），前端以提示消息和上下文维护入口告知“建议新建会话”，不再为无法降到阈值以下且会打断提示缓存的压缩反复改写历史；当前用户消息含图片且会被压缩丢弃时同样不强制压缩，压力路径提示新建会话，overflow 路径直接以错误提示新建会话。提供方返回上下文超限错误时由 provider 归一化为稳定错误类型，固定前缀未超过可用窗口且不涉及当前用户图片时自动执行强制修剪/压缩并重试（次数由 `overflow_retries` 配置）；`/compact` 也会先修剪。`Usage` 解析并累计 DeepSeek `prompt_cache_hit_tokens`/`prompt_cache_miss_tokens` 与 OpenAI `prompt_tokens_details.cached_tokens`，在事件、状态与界面中展示命中率。`read_file` 支持 `offset`/`limit` 分段且单次最多 32KB，`grep` 单行 300 字符、总输出 64KB。
- prompt cache 计量与稳定前缀：系统提示、运行时上下文与工具定义按稳定顺序发送，压缩摘要插在稳定系统头之后；DeepSeek 自动前缀缓存命中时返回 `prompt_cache_hit_tokens` / `prompt_cache_miss_tokens`，OpenAI 兼容字段 `prompt_tokens_details.cached_tokens` 同样解析，界面侧栏用量弹窗与页脚显示会话累计命中率。复现步骤：向 `/chat/completions` 连续发送两次完全相同的 `messages`（含较长 system 前缀），开启 `stream_options.include_usage`，读取响应 `usage.prompt_cache_hit_tokens` / `prompt_cache_miss_tokens`；无需显式 `cache_control`。已用 DeepSeek `deepseek-chat` 实测相同 506-token 前缀：首次命中 0，第二次起命中 256 tokens（流式与非流式一致）。
- 输入前缀瘦身：系统提示不再内联全量技能目录，模型只通过 `Skill` 工具描述看到可调用技能目录（隐藏仅用户手动调用技能，保留完整描述以利自动选择）；精简内置文件/命令/子代理/Web 工具与宿主工具说明；系统提示与运行时上下文去除重复审批/工具规则与重复常驻工具提示，并压缩会话笔记提示；固定请求前缀从约 20.8k 字符降到约 13.0k 字符。编程模式常驻的 10 个内置工具（`read_file`、`write_file`、`edit_file`、`grep`、`glob`、`exec`、`batch`、`session_note`、`subagent`、`jobs`）schema 描述进一步压缩：按核心估算从 2,984 tokens 降到 2,161 tokens（-823，约 27.6%）；工具名、参数名、`type`、`required`、枚举、范围、嵌套约束与执行行为保持不变，并由 `core/tests/resident_tool_schema.rs` 快照回归保护。
- 摘要质量与活跃状态：压缩摘要按固定章节模板输出（目标与用户约束、已确认结论、关键事实与精确标识、文件与路径、命令与结果、未解决问题、已加载技能/工具状态），并要求逐字保留关键路径/命令/错误/标识符/用户原话；摘要写入前校验必须真正缩小上下文并达到 `min_reclaim_tokens`（溢出恢复仅要求缩小），不满足时按 `summary_max_retries` 重试或降级确定性摘要；首次摘要请求逐字回放主请求的稳定系统前缀、已有摘要、活跃状态与待摘要旧消息原文，并把摘要指令作为最后一条 user 消息追加在末尾（工具定义与 `tool_choice` 与主请求一致，不再设置 `tool_choice=none`），使摘要调用本身也复用待摘要历史热前缀。摘要请求统一设置 `max_output_tokens` 为摘要输出预算（最多 8,000，且不超过输出预留与窗口/4）；只有精确请求连同输出预算装得下“窗口”时复用主请求前缀，否则回退为稳定系统前缀、已有摘要、活跃状态、保留用户消息与摘要指令，旧消息按 `window - 摘要固定前缀 - 摘要输出预算` 的剩余预算（再扣消息结构开销）在正文/推理/工具参数间分配，采用头尾 + 省略区错误行/表格采样摘录，超长字段保留“摘要输入已截断”标记，失败重试按 `budget_divisor` 缩小。overflow 触发的摘要及提供方/流返回上下文超限后的重试去掉工具定义（后续重试保持去工具），追加“已去工具、重新压缩输入并限制输出”的专门说明；普通失败仍保留 tools。启用无收益压缩保护时，摘要固定前缀加输出预算已超过窗口则复用 P0-3 的新建会话提示，不再发起摘要（pressure 跳过，overflow/manual 直接报错）。每次压缩还会从当前活跃窗口提取最近文件/目录、活跃技能（按 `skill_reload_budget_chars` 预算重挂）、运行中后台任务、会话笔记路径与最近用户约束为 `active_state` 写入 Summary 记录，恢复后随模型上下文重挂。`Skill`/`/skill:` 正文受 `skill_max_chars` 限制；同一会话重复调用 `Skill` 返回已加载提示；新增 `session_note` 工具（read/append/replace，按 `session_notes_max_chars` 限制）并隐藏注入笔记路径，笔记位于 `data/context/sessions/<session_id>/notes.md`，可用 `read_file` 只读访问。
- 压缩后基线（P1-2）：压缩后逐字保留旧用户消息默认按 balanced 公式 `clamp(U/16, 2,000, 16,000)` 推导（仍不超过窗口 1/4）；活跃技能重挂预算默认 0，只保留已加载技能名称与技能目录并提示按需用 `Skill` 重载，显式配置大于 0 时仍按预算重挂正文；摘要输出与正文验收统一使用 `ContextBudget`：输出预算为 `min(实际输出上限（未配置时回退输出预留，预留为 0 时回退窗口四分之一）, 可用窗口/16, 窗口)`，prompt 目标为输出预算的 3/4，摘要正文按 token 估算验收，耗尽重试后降级为同样受 token 预算约束的确定性摘要；旧固定 8,000/4,000 字符上限已删除。
- 压缩回查与用户原文保留：压缩时把离开模型上下文的原始旧消息（统一脱敏；图片只写占位；metadata 不归档）写入会话 `context_dir/compacted-history/`：每次压缩生成不可变批次与新的版本化累积索引，单文件严格低于 `grep` 的 2 MiB 上限（超大消息再切片）；不再复制旧摘要正文或旧 active state，摘要/活跃状态由 `Summary` 检查点记录维护，旧检查点通过 `previous_summary_id` 引用。提交顺序为“批次 → 索引 → `Summary`”，批次与索引都用临时文件 + rename。`Summary` 保存当前索引文件名、归档缺口列表与检查点元数据，缺口跨后续压缩与重启保留；归档写失败时保留旧索引指针、记录缺口并在页脚显示，不自动补写。摘要 system 尾部附运行时回查页脚（索引路径、覆盖范围、读法、优先级与缺口；不写进摘要正文），摘要请求只使用上一次的页脚和保留快照。缓存契约：非溢出、首次且精确请求装得下时，摘要请求与上一轮主请求到 `old_messages` 末尾前逐字一致；压缩后的首个正常请求在摘要 system 处断开，只保证更早的静态系统前缀和工具定义复用。保留用户消息使用文本快照、不按内容合并，以真实 user 消息放在摘要/活跃状态之后并附历史说明（优先级固定为“最新实际用户消息 > 当前摘要 > 保留的历史用户消息 > 归档”）；保留预算计入 `tokens_after`，受缩小、`min_reclaim_tokens` 与自动上限 `min(clamp(U/16, 2,000, 16,000), 窗口/4)` 约束。`/clear` 开启新归档代：清空索引与缺口，旧文件保留在磁盘但不再被新索引引用。
- 上下文维护审计、评测与回滚：修剪/spill/溢出恢复/摘要重试/摘要降级/活跃状态重挂会记录 `SessionRecord::ContextMaintenance` 并通过 `context_maintenance` 事件推送（含 turn、kind、detail、前后 token/字符、spill_path、at_ms）；`state`/`status` 返回 `context_policy`（阈值、保留预算、各维护配置、spill 缓存上限与 spill/prune/compaction 开关）、`spill_usage`（缓存文件数/总字节、持久原文文件数/总字节与上限）与 `context_maintenance`，`state` 另返回 `context_savings`（维护事件数、累计节省 token/字符），缓存命中率随 `usage` 展示（按 `cache_hit_tokens / (cache_hit_tokens + cache_miss_tokens)` 计算，固定保留 2 位小数，部分命中不四舍五入为 100.00%，如 46.3M / 46.5M 显示 99.57%），侧栏提示展示最近维护与累计节省；前端不在聊天流中单独插入“上下文维护：…”提示（与 DSH 一致，完整结果仍随工具结果展示），维护事件只更新侧栏最近维护与累计节省。回归评测入口：`cargo test --offline --test context_eval`（`plugins/agent/core/tests/context_eval.rs`），对比基线/仅修剪/spill+修剪/完整压缩的峰值与最终 token、压缩次数、关键标识保留、spill 文件数与静态前缀稳定性并固定阈值；回滚开关见 `context_spill_enabled`、`context_prune_enabled`、`context_compaction_enabled`。真实模型对照入口见 `plugins/agent/docs/research/live-context-eval.md`（默认忽略，需显式配置 provider）。
- 工具输出 spill 与分页回读：会话级 spill 缓存位于插件 `data/context/sessions/<session_id>/spill/`，单文件上限 16MiB、每会话最多 64 个文件/64MiB（`spill_max_file_bytes`/`spill_max_total_bytes`/`spill_max_files` 可覆盖），写入前按最旧优先清理缓存；每次写 spill 同时把完整脱敏原文写入同级的 `spill-originals/`，该目录不参与缓存清理、仅随会话删除清理，`/clear` 与重启不删除；模型读取 spill 路径时缓存存在读缓存，缓存已被回收则透明回退读取同名持久原文，两者都不存在时返回“spill 文件缺失或已回收（持久原文不可用），完整原文不可回查”的专门错误；旧版本会话中仅存在 spill 缓存、没有持久原文的文件在缓存回收后无法回查；`exec`、宿主工具、MCP 与后台任务等超过 `spill_threshold_chars` 的结果会保存全文并替换为头尾预览、绝对路径与 `read_file`/`grep` 读取提示（`read_file`/`Skill` 不自动 spill，写失败保留原文）。预览与修剪带 never-worse 双门控（替换需 ≤72% 原始字节、至少省 500 字节且估算 token 严格下降，否则原样保留）；同一会话内已成功 spill 的非错误工具结果在 `context_dedupe_ttl_secs` 窗口内再次出现字节级相同输出时替换为引用原调用与 spill 路径的 stub（读取原 spill 缓存或持久原文逐字节校验后命中，条目仅内存保存），并记录 `tool_result_deduped` 维护事件；错误输出（`is_error`、非零退出码或 error/fatal/traceback/timeout/panic/exception 等）使用翻倍阈值；省略区保留日志错误行及 ±1 上下文行（带 `L行号`）与表格采样行（带 `L行号`，长行截断），便于按行回读。压缩修剪前先把原文落盘并在标记中带路径；`exec` 超内联上限时保留头尾并流式写入完整输出，失败日志尾部不再丢失。`read_file` 改为流式逐行读取并带 `total_lines/returned_lines/range/has_more/next_offset` 元数据与单行长度上限，另支持 `byte_offset/byte_limit` 精确回读超长单行或大文件片段；`grep` 支持 `content/files_with_matches/count` 模式与 `offset/limit` 分页；`glob` 支持 `offset/limit` 与分页元数据；只读根（技能、spill、会话笔记、回查归档）内的绝对路径可被这些只读工具访问。
- P2-7 遗留项：`glob` 每页另有 64KiB 字节预算，超出时提前结束本页并返回 `has_more/next_offset`；`exec` 默认内联捕获上限降为 256KiB（完整输出仍走 spill/修剪兜底）；切换模型时忽略非正上下文窗口与最大输出，`build_core` 初始上下文策略按 provider 默认模型窗口推导。
- P2-6 spill 流式边界：`SpillFileWriter` 保留跨 chunk 的 UTF-8 残留字节与脱敏安全尾缓冲，只在字符边界刷新可安全落盘的文本；跨块的已知 secret 与 `sk-/rk-/pk-` 密钥仍能脱敏。
- P2-3 工具目录开销：工具目录遍历改为引用访问，搜索只克隆命中的条目；条目构造时预计算小写搜索字段；宿主工作区根与项目路径在目录创建时一次规范化，搜索/范围判断不再逐条 canonicalize 或全字段小写化。
- P2-4 提示去重：系统提示不再重复追加预设名、模式/权限提醒和宿主工具加载步骤；预设只在运行时上下文出现，宿主工具加载 guidance 按 Search/Upfront/Auto 模式各保留一处，工具组/白名单仍只追加一次。
- P1-5 技能目录预算：会话内 `Skill` 工具描述按当前策略的技能目录 token 预算（balanced 为可用窗口的 1%）和单技能描述 1,280 字符上限生成；完整描述超预算时先降级为名称 + 短描述，再超限仅列模型可见技能名称并受 token 硬预算约束；独立工具调用保留 8,000 字符安全回退；技能正文仍按 `skill_max_chars` 按需加载。
- P1-6 子代理输出：父侧结果不再保留完整事件流，只聚合事件数/工具调用数/压缩数/取消与终态错误；最终输出超过 8,000 字符时先将完整输出写入父会话 spill，再决定预览或截断；仅 spill 未配置或写入失败时标注全文未保存。
- P1-7 旧轮次 reasoning：仅当 provider 声明支持时，模型上下文组装会清空最后一个 user 消息之前的 assistant `reasoning`/`reasoning_signature`，当前用户轮次（含工具调用链）原样保留；transcript 不改写，旧 reasoning 被移除处的后续前缀缓存会失效。
- P1-8 工具面：`grep` 移到独立模块并在 `spawn_blocking` 中搜索，支持 `context_before/after`、`case_insensitive`、`fixed_strings`、`glob` 过滤；`read_file` 支持可选 `line_numbers`；不新增 sed/ripgrep，多 hunk 编辑继续用 `batch` 批量调用 `edit_file`。
- P1-4 压缩保留：最后一条用户消息及其后的工作过程固定保留（至少覆盖最近一组工具交换），预算不再把 `keep_count` 退化为 0；所有触发在摘要前先对活动窗口的大工具结果落盘/修剪，修剪后压力解除可跳过摘要。
- P2-2 会话元数据：`pump` 对 `session-meta.json` 的保存改为 1 秒节流并在回合结束强制落盘，连续插话不再逐事件重写整表；轮询已移除，`session_state`/`status` 只返回必要字段。
- P1-3 摘要输入与 overflow 恢复：摘要请求带输出上限，有界旧消息按 `window - 固定摘要前缀 - 摘要输出预算` 自适应分配并使用头尾 + 错误行结构化摘录；摘要请求因上下文超限失败后，重试去掉 tools 并追加针对性说明；摘要固定前缀超限时复用 P0-3 的“建议新建会话”保护。
- 工具调用自动转后台与 jobs 工具：配置 `tool_wait_ms`（默认 10000ms）控制同步等待窗口；所有 Agent 工具调用先按原权限/审批/工作区校验，再同步等待窗口——窗口内完成按原样返回结果，超过窗口自动转后台并返回 `running + job_id`（工作继续且只执行一次，不要求模型重试）；覆盖 `exec` 前台调用与 `subagent`，`jobs start` 后台入口不变，`jobs`/`HostMcpTool` 自身不二次包装。`jobs` 工具新增 `wait` action（`wait_ms` 0–30000，默认 10000），`list/output/kill` 同时支持进程 job 与后台调用作业；调用作业在 `core/src/jobs` 中支持非进程来源、按会话隔离、持久化、容量/输出上限与取消，跨回合存活。系统提示与 `jobs` 工具描述会说明看到 `running` 后用 `jobs wait`/`output`，不要重复发起。外部 MCP 工具经宿主作业 API（`svcd.job_start` + `svcd.job_wait`，owner 为 `agent` 插件）执行，执行预算取宿主 `mcp.servers` 中该 server 的 `timeout_ms`（缺失回落宿主 `default_timeout`），Agent 侧 `Peer` 安全超时 = 预算 + 余量；等待窗口内完成直接返回/失败保留失败类别，未完成登记为调用作业并由后台监视器同步宿主状态与取消。
- 审批与压缩恢复：`state` 返回 `pending_approvals` 与 `compactions`；刷新/重连后待审批卡片自动恢复并按 tool_call_id 去重，审批超时/处理后清理；JSONL 中的压缩摘要恢复为可折叠“上下文已压缩”卡片。
- 宿主事件：agent 经 `svcd.events_publish` 发布 `agent.approval.requested/resolved`、`agent.question.requested/resolved`、`agent.session.state_changed` 与 `agent.turn.interrupted`；回合开始为 `state=running`，回合结束为 `state=idle` 并带 `status=completed|failed|cancelled|paused`（托管审批等待为 paused），payload 带 `session_id`/`turn_id`。question 过渡事件在普通回合结束（transcript/index 刷新且 Agent 置为空闲后）和 transcript 发出路径统一按 pending question 集合变化计算并去重：新增发 requested、消失发 resolved，不再依赖会话切换。进程内回合状态以插件 data 的 `turn-leases.json` 持久化：启动时把遗留 running 租约标为 interrupted、在 `session_status` 暴露 `interrupted`/中断 turn，并发布一次 `agent.turn.interrupted`（payload 含 session_id/turn_id/started_at_ms/interrupted_at_ms）；正常结束清除租约；新回合/会话清理覆盖它。事件只是失效提示，发布失败只记 warning，不影响回合、flow 通知或回调；没有宿主桥的测试/独立模式不发布。WebXUI 订阅后唤醒后台 watch/dev_run 并回查权威状态；审批/提问等待语义仍由既有 approval/question 事件表达（见 `docs/adr/0029`、`docs/adr/0030`、`docs/adr/0031`）。
- 审批中断恢复：会话恢复时若发现 assistant tool_calls 缺少对应 tool 结果，agent-core 会为缺失调用补齐中断说明的合成 tool 结果（不修改 JSONL、多次恢复幂等），避免后续模型请求因消息序列非法而报错；模型/回合错误在重渲染后保持可见，直到发送下一条任务或切换/新建会话。
- 输入框斜杠自动补全：输入 `/` 或前缀时在输入框上方显示系统命令（`/clear`、`/compact`）与技能候选，显示图标/类型/描述/参数提示；ArrowUp/ArrowDown 选择、Enter/Tab 接受、Esc 关闭，鼠标可点击/悬停；只替换当前 token 并追加空格，不自动发送；只读标签页禁用，加载失败静默降级。
- 输入框工具栏：回形针上传附件（多选）、粘贴截图；附件先经宿主 `uploadBlob` 上传原始文件，再把 `$blob` 交给 `attachment_upload` 落到 Agent 插件 data 目录的 `attachments/<session_id>/`，不受插件 JSON-RPC 单帧 1MB 限制，单个附件上限 20MB。图片附件在输入框和用户消息中显示圆角缩略图（右上角移除按钮），点击打开全屏放大层；普通文件显示文件 chips；发送时原文与附件清单持久化，模型可见附件路径/类型/大小；旧会话的图片文件缺失时 `file_preview` 回退 transcript 中该条用户消息的 `images[].data_url`，仍可放大；新引用附件缺失或 transcript 也没有图片时前端提示“图片文件已被清理”，不再回退成“打开文件失败”。上传失败与其他操作失败一样显示为可关闭、会自动消失的短暂提示，错误文本按边框自动换行；对话中的回合错误仍保留在消息流里。删除会话或项目时清理其附件文件与空目录、上下文会话目录；仍被分叉会话等剩余会话引用的附件保留，最后一个引用会话删除时一并清理。
- 图片附件引用化：新用户图片在内存和 transcript 只保存 `mime` 与 `attachment { path, size, sha256 }` 引用，`attachment_upload` 返回 SHA-256；`chat` 不再提前编码 base64，核心在组装模型请求时按引用读取 `attachments/` 内文件、校验大小与哈希并临时生成 data URL，缺失或校验失败时只追加“请重新附加该图片”的占位，不提供不可读路径。旧会话恢复时把内嵌 `data_url` 图片降级为占位并停止发送，但保留原始 transcript 供 `file_preview` 回退预览。`chat` 若收到当前会话工作区内、尚未在内部附件目录的图片（如 WebXUI 需求附件），会先按内容哈希复制到插件 data 目录 `attachments/<session_id>/` 并改写成内部引用，再走同一校验与引用化流程；工作区外图片仍拒绝。
- 回合开始即时回显：所有 `retry=false` 的 `chat` 在首个 `TurnStarted`（user 消息已落盘）时推送带 `running:true` 的权威 `transcript`（含 messages、user_prompts/user_attachments/user_message_times/last_user_at）；交互回答还额外附带用户提示/附件元数据。这样 WebXUI 串行开发后续票通过外部 `chat` 追加的 user 消息、交互回答和本地输入都能在 AI 输出结束前显示，不必等 `turn_done` 或刷新；本地输入仍可乐观显示并按权威帧替换。`retry_turn` 不追加 user 消息，不开启该刷新。交互回答的空显示 prompt 不再阻断 `retry_turn`：可重试性以会话持久化 user 消息历史为准。
- Agent 预设与模式：按 DSH 作用拆分，Agent 预设定义 Agent 组合（附加系统提示词、技能目录、默认审批策略/超时、可选工具组、宿主工具白名单、顶层宿主工具与顶层内置工具），模型与 provider 由 `openai` core 统一配置、按会话选择；内置 `standard` 继承插件配置，内置 `coding`（「编程模式」）固定启用全部工具组并把 `svcd.services` 与 Deck 的 `deck_context` / `deck_issue_*` / `deck_map_*` / `deck_work_route` / `deck_probe` 直接注册为顶层宿主工具，同时把 `read_file` / `write_file` / `edit_file` / `grep` / `glob` / `exec` / `batch` / `session_note` / `subagent` / `jobs` 设为顶层内置工具；新增内置 `webxui`（「WebXUI 开发」）复用编程工具集，但把 `svcd.services` 换成恰好 16 个 WebXUI 热路径顶层宿主工具（5 个 Deck 工具 + 11 个 `webxui.*`；#288 以 `deck_issue_get` 替换 `publish_workspace`），其余 WebXUI 能力继续走 `tools_search`/`tools_call`。所有预设（含内置）可编辑并持久化覆盖，内置预设可恢复初始值。输入框工具栏提供 Agent 预设选择器（显示当前预设名，菜单切换预设并应用到当前空闲会话，运行中拒绝，失败时不改动预设状态，且不改变模型选择）和 Agent 模式选择（仅可查看 `read_only`、工作区内修改 `workspace_write`、完全权限 `full_access`）；模型选择按会话持久化，子代理继承父会话 provider/model/reasoning_effort；本会话自动审批（跟随默认/开启/关闭）位于预设菜单内；设置按会话持久化，插件重启与切换预设后重新同步到审批桥，审批桥按会话策略执行。子代理会话继承父会话的 mode、auto_approve 与已记住工具，审批卡片与待审批列表归属父会话；`read` 子代理共享父 workspace、`write` 子代理使用独立 workspace，两者写/执行权限均由父会话策略决定（父会话 read_only 时拒绝，full_access/自动审批时放行）。`read_only` 始终拒绝写/执行工具；`workspace_write` 与 `full_access` 的差异在审批策略（前者按自动审批/人工审批，后者始终批准），`workspace_write` 不是文件系统沙箱，`exec` 命令不受工作区路径限制；文件读写工具本身只接受工作区相对路径。
- 按会话工具 profile：`session_new` 仅对 `active=false` 的后台会话接受可选 `preset`；Agent 用该预设构建独立 Core 并打开/恢复会话，把 profile 写入 `SessionOverride.tool_profile`，不切换全局 active preset。之后显式 `chat`/`status`/`session_switch` 恢复该会话时按持久化 profile 选择 Core；旧会话没有 profile 时继续用 active preset。WebXUI 创建的会话统一传 `preset: "webxui"`，Agent UI 手动新建的会话仍使用全局 active preset。
- 资源管理器定位：状态返回 `reveal_supported`；GUI 版在文件名/预览弹窗中显示定位图标，点击调用 `reveal_path`（Windows `explorer /select`、macOS `open -R`、Linux `xdg-open`）。
- agent-core 内置工具（`read_file`、`write_file`、`edit_file`、`grep`、`glob`、`exec`、`batch`、`subagent`、`session_note`、`suggest_next_steps` 与可配置 Skills 的 `Skill` 工具）可用；`batch` 一次模型调用展开多个顶层可见工具子调用（1..=10，禁止嵌套），子调用逐个走现有权限/审批/并发规则，只读且并发安全可并行、写/非并发安全串行；结果合并为一个 JSON（`calls` 数组，单项失败不影响其他，取消仍中止整批），单项/总预览约 8KiB/32KiB，超出部分完整内容写入会话 spill 文件并返回 `truncated`/`spill_path`/`original_chars`（未保存时 `spill_error`），按标记用 `read_file`/`grep` 回读；只读会话拒绝写子调用，审批拒绝作为子项错误返回（审批本身照常审计），full_access/自动批准时读写/exec 可同批。`read_file` 支持 `offset`/`limit` 分段读取并限制单次 128KB，`grep` 限制匹配行长度与总输出；写文件与命令执行默认进入审批，页面显示批准/拒绝卡片。`exec` 默认超时 120 秒并支持每调用 `timeout_ms`（1–600000，非法值执行前拒绝）；子进程注入 `NO_COLOR=1`、`TERM=dumb`、`PAGER=cat`、`GIT_PAGER=cat`、`LC_MESSAGES=C` 并保留 LC_CTYPE 语义；长脚本或含 heredoc/引号/中文的命令应先写入脚本文件再以 argv 启动，避免工具参数多层转义。`exec` 的 `description` 在 schema 中仍是建议字段，但后端不做强制校验以避免模型因缺少字段重试产生额外 token；界面优先显示模型提供的 `description`，历史/旧记录或模型省略时前端按命令内容推断用途标题（读取/修改文件、清理临时文件、查看 git 状态等），不直接显示原始命令。
- Web 工具：`web_tools=true` 时注册 `web_search` / `web_fetch`，分别调用本机 svcd 的 `web-search.search` / `web-fetch.fetch`（需先安装对应 SPK 插件）；两者按只读工具自动放行，不进入审批，只读会话与 read 子代理也可调用；不可用时工具返回明确错误，不阻塞基本对话。
- MCP 工具权限：外部 MCP 工具默认全部按写权限处理，不信任远端 `annotations.readOnlyHint`；只有显式启用 `mcp_trust_read_only_hints` 时才允许按远端只读声明自动放行。文件预览/下载/定位的 `workspace` 覆盖只允许当前会话工作区或已登记项目根（full_access 除外）；提供显式 `workspace` 时不再要求会话自身的旧工作树目录仍存在，会话工作树清理后已登记项目根下的 tracker 文件仍可打开；未提供覆盖时会话工作区不存在仍报错；宿主工具 `workspace`/`sessionId` 强制取当前会话上下文；read 子代理工作区必须在允许根内且保持只读，`false`、缺失或非布尔值都按写工具进入审批；工具加载与 MCP 诊断共用同一判定。外部 MCP 工具调用经宿主调用作业执行（`svcd.job_start`/`svcd.job_wait`/`svcd.job_cancel`，owner=`agent`），执行预算取 `mcp.servers` 中该 server 的 `timeout_ms`，缺省回落宿主 `default_timeout`；Agent 订阅宿主事件 `service.config_changed`，收到 mcp 配置变化后防抖刷新 `mcp.servers` 并就地更新 provider 元数据与超时（不重建 core），因此修改系统组件 MCP 配置后下一次调用即生效；绑定/只读/工作区校验与输出截断保持，失败保留宿主失败类别（如 `timeout`/`busy`），等待窗口结束后未完成的作业可被 `jobs` 工具等待、查询或取消。
- 宿主工具目录：`host_tools=true`（默认）时通过插件桥 `svcd.call` 直接读取宿主能力目录；默认 `host_tool_loading=search` 只注册顶层宿主工具与 `tools_search` / `tools_describe` / `tools_call` 三个固定元工具。`tools_search` 不要求 query，支持 source/server/plugin 过滤、offset/limit 分页与候选提示，在总输出预算内返回命中工具的 `input_schema`（超预算时标记 `input_schema_omitted` 并提示改用 `tools_describe`）；`tools_call` 经插件桥直接调用宿主能力，顶层工具仍在目录内可搜索/描述/调用。排除 `agent.*`、`*.start`、svcd 生命周期操作与 `mcp.*`；`file.*` 与已启用 Web 原生工具对应的宿主工具仍由原生工具替代。`host_tools=false` 只关闭宿主来源，不移除 `tools_*` 元工具。工具对所有项目工作区可用（受项目级 `host_tool_projects` 约束）；只读会话按只读过滤。
- MCP 按需发现与顶层：Agent 的 `McpProvider` 按项目分配与 allow/deny 建可搜索索引；工具清单经 `mcp.tools` 拉取、调用经 `mcp.call`（宿主调用作业）执行。MCP 项目分配记录新增「作为顶层工具」（`top_level`，默认 `false`，记录级，作用于该记录选中的项目/所有项目）；勾选后经 allow/deny 过滤的全部工具在会话首轮请求时置顶，元数据未就绪时不等待、后台刷新完成后仅可搜索、下一会话才进入顶层；未勾选仍可经 `tools_search` / `tools_describe` / `tools_call` 使用。预取只针对当前项目已分配的 server，在项目/会话打开、索引缺失或过期时异步触发，经宿主调用作业并带内部用途标记（不进入模型后台任务/普通列表，operator 仍可查询），不预热全部 server；同一 server 的预取与交互调用仍由 mcp core 串行排队；预取缓存 TTL 取宿主 `mcp.servers` 返回的 `cache_ttl_s`（默认 300 秒）；失败/未就绪在 `tools_search.sources` 的 `state`/`error` 可见。`mcp_list` / `mcp_diagnostics` 直接读 McpProvider 快照与状态（不现场串行等 `mcp.tools`）：已分配 server 显示缓存/loading/error，后台预取刷新；未分配 server 不现场拉清单。server 列表来自 `mcp.servers`，Agent 订阅宿主事件 `service.config_changed` 后约 200ms 防抖刷新并就地更新设置页可见的元数据/超时，无需重建或重载。外部 MCP 工具不受宿主 `tool_groups` 或预设 `host_tools` 白名单过滤，只受项目分配、server `enabled`、`allow_tools`/`deny_tools`、`top_level` 与读写权限约束；顶层集合在会话首轮固定，不中途追加。
- 工具组与过滤：`tool_groups`（空=全部）控制内置 `core`/`web` 与宿主工具组（`host_read`、`svcd`、`flow`、插件/服务 id）；不影响外部 MCP 工具。`host_tool_projects` 可按项目名分配宿主工具组/插件（服务）（`{projects, all_projects, groups, plugins}` 数组，未匹配项目不加载宿主工具；项目名匹配忽略 ASCII 大小写）；每个 Agent 预设可选 `tool_groups`（覆盖全局组；空数组表示全部组）、`host_tools` 白名单（canonical/可读名；缺省不限制、空数组禁用全部宿主工具）、`resident_host_tools`（覆盖插件顶层列表；缺省继承）与 `resident_builtin_tools`（顶层内置工具名，None 继承全局延迟策略；编程模式默认包含 10 个常用开发内置工具）；只读会话（`read_only`）只暴露只读工具，宿主目录搜索/描述/调用也只允许只读条目，写工具按目标权限进入审批。
- 顶层宿主工具：配置 `resident_host_tools`（默认仅 `svcd.services`；Deck 等高频宿主工具需显式配置）把高频宿主工具以可读名直接注册到模型工具列表，仍受项目/预设/模式与审批约束；预设可用 `resident_host_tools` 覆盖（内置「编程模式」已包含 Deck 工具，内置 `webxui` 为 5 Deck + 11 WebXUI 热路径），上限 16 个，超出部分继续走 `tools_search` 目录。宿主工具 schema 若声明 `workspace` / `sessionId`，调用前强制覆盖为当前会话上下文，忽略模型传入值。
- 预设工具字段选择器：设置页不再用逗号文本框维护 `tool_groups`/`host_tools`/`resident_host_tools`/`resident_builtin_tools`，而是三态模式（继承/不限制、显式空语义、自定义）+ 可搜索分组多选徽标。候选由只读 `preset_tool_options` 每次从实时宿主目录生成，宿主工具按来源插件的 id/显示名分组，插件/服务的工具组自动出现在工具组候选中；前端不硬编码 Deck/svcd 清单，新增工具插件无需改 Agent UI 就会出现。旧预设中的值原样显示，目录中不存在的值保留为不可用徽标；自定义为空和 16 个顶层上限在保存前校验，按组“全选本组”仍只保存具体工具名。
- 宿主工具加载策略：`host_tool_loading` 支持 `search`、`upfront`、`auto`（等价 `auto:10%`）与 `auto:N%`，只作用于宿主来源；`auto` 的比较预算会扣除已强制顶层的工具（内置工具、元工具、顶层宿主工具等）。`search` 下搜索不再动态激活工具，`available_specs` 始终不包含中途激活项，搜索结果携带 schema 且受 16KB 总预算约束；系统提示与运行时上下文按加载模式引导直接调用或搜索/描述/调用，`agent-core` 的 `HostToolLoading` 在会话首次解析后固定。外部 MCP 工具在「设置 → MCP 管理」里按项目分配后进入统一目录（`mcp__<server>__<tool>`）；是否置顶由该记录的「作为顶层工具」决定，未置顶或元数据未就绪时仍可搜索/描述/调用。宿主加载策略只作用于宿主来源，外部 MCP 顶层工具被视为已强制顶层的普通工具，与内置工具、元工具、顶层宿主工具一起计入 `auto` 的强制预算。
- 工具选择评测与指标：agent-core 新增 `tool_call_completed` 事件（仅工具名、成功、结果类别与耗时，不含参数），Agent 汇总 `status.tool_metrics`（total/success/failed/unknown/disabled/denied/invalid_arguments/scope_denied/cancelled/total_duration_ms 与最近 20 条脱敏轨迹）并写日志；场景评测命令：`cd plugins/agent/core && cargo test --test tool_selection_eval`（列出 webxui 页面、flow 查询与运行提交、读取日志、读写插件配置、查询 turso、web 工具替代关系、禁用生命周期）。
- thinking 模式推理内容：assistant 消息的 `reasoning_content`（包括空字符串）会翻译进 `Message.reasoning`、JSONL 持久化和模型请求，下一轮及 `/compact` 摘要请求原样回传；旧 transcript 缺失该字段时在收到 DeepSeek thinking 模式特定 400 后自动补空字符串重试一次。`/retry` 原地重试上一回合失败/中断的模型步骤：不新增 user 消息、不重复用户气泡，前端清掉错误并刷新当前回合；同一过程组内的思考/工具会继续追加，不再凭空拆成两条“思考过程”。`retry_turn` 能力支持可选 `session_id`（含后台会话）与 `max_model_steps`，供 WebXUI 在失败票据重试时续接原会话而不重复追加 `/implement` 用户消息；`max_model_steps` 仅对新回合/重试回合分别计数，workbench 重试仍传 64。
- 隐藏系统上下文：Core 在模型请求前注入系统提示、运行时上下文（工作区路径、访问模式、预设/审批/Web 工具与工具组/顶层宿主工具信息）和工作区规则（`AGENTS.md` / `GLAD.md`）；内置提示包含工具/审批/模式约束，可用技能目录统一由 `Skill` 工具描述提供（只列模型可调用技能，仅允许用户手动调用的技能不进入模型上下文）；这些消息不写入会话 JSONL，也不显示为聊天记录，压缩/恢复后保持稳定且不重复。
- 会话使用分段 JSONL 日志（manifest + 按大小轮转的段 + 段内追加索引）、blob 与摘要在插件 data 目录持久化；不读取或迁移旧单文件 `transcript.jsonl`。归档保留日志（对应 DSH 的 archive 语义，不物理删除会话）。会话索引按会话拆成 `session-index/<session_id>.json` 单文件，启动不扫描、不加载、不清理索引；新建/分叉/回合结束/回退时同步写入对应会话索引并增量更新，删除会话/项目时同步删除对应文件；真正访问缺失索引或版本升级时才按需完整重建，外部删除留下的残留文件由当前会话目录在查询时过滤。搜索文本按 64KiB、首条 prompt 与单条子代理 prompt 按 16KiB、子代理 prompt 总量按 64KiB 截断。消息级大负载在 `blob_threshold_bytes` 达到阈值时整条外置到 blob，日志仅保留引用、长度与角色，加载活动窗口时再 hydrate。
- 首页入口（`ui.entry`）为 `payload/web/index.html`（旧版手写工作台）。

- `chat` 权限模式：可选 `mode`（`read_only` / `workspace_write` / `full_access` / `null`）在回合启动前写入会话覆盖并同步审批策略，当前回合立即生效；未传保持原模式，运行中的会话（含 `steer=true` 插话）拒绝修改，非法值报错且不启动回合；它不切换 Agent 预设，编程模式仍由 `preset_activate({"id":"coding"})` 切换。
- `chat` 模型选择：可选 `provider`、`model`、`reasoning_effort`（字符串或 `null`）与 `mode` 一样在回合启动前写入会话覆盖并应用到当前回合，校验/合并/清除语义与 `session_set_options` 相同；未传保持原选择，运行中会话拒绝修改。
- flow 托管回合 worker（#276，ADR-0187）：插件启动后在后台线程经 `svcd.call` 保留服务 `flow` 调用 `worker.register/claim/heartbeat/finish`（provider 固定 `agent`），只上报结构化结果，不维护第二套流程状态；`managed_turn` 能力（effect `write`，非幂等）作为 flow activity 绑定契约（`uses: managed_turn@<版本主版本>`），`prompt_resolve` 解析插件 SPK 只读 `payload/prompts/<name>.md` 并写 pin 快照，`managed_status` 查看注册/租约/受管会话摘要。一个 Agent WorkUnit 独占一个后台会话（跨 Attempt 复用、不切换用户 active 会话、终态保留 transcript；受管会话在 `sessions_list` 标记 `managed=true`，公开 `chat`/`retry_turn`/`approve`/`cancel` 对受管会话拒绝，只能经 flow 回答）。每个 Attempt 是一个 turn；问题经既有 question 交互解析成结构化 `needs_input` question RequestGroup，人工审批经 Agent worker 的审批 gate 变成 approval RequestGroup（不进入 Agent UI 待审批）；flow 回答后在同一 session 起下一 turn（question 用 `interaction_responses`，approval 写一次性 grant/remember 并提示模型继续）。自动审批策略在 Agent worker：项目 `auto_approval.tools.auto_approve`、工作区内安全写文件、操作员 grant/remember 自动批准，其余转人工；question 仅当 `questions.mode=recommended` 且 `stage` 在 `questions.stages`（不含 triage）且全部题目有合法推荐时自动回答，否则整组转人工。prompt 引用固定 `{plugin,name,version,sha256}`，WorkUnit 创建时由 `prompt_resolve` 固定并写内容寻址快照，升级插件不影响旧 WorkUnit；缺失/版本不符/哈希不符/模板变量缺失明确 `finish(failed)`，不静默回退。租约丢失/重启不自动重跑：本地 Attempt 记 interrupted，后续 flow Attempt 优先从 transcript 安全恢复已完成 turn，否则在原 session 以“恢复续跑”指令继续，绝不盲目重发原始 prompt；受管并发由 flow `flow_worker_slots` 槽位控制（测试覆盖 ≥4 并发、队列、租约、心跳）。
- 托管审批挂起与重放（#289，ADR-0194）：托管 gate 等待操作员时返回 `Defer`，core 记录等待审批的非错误工具结果并发 `ToolCallCompleted(kind="awaiting_approval")`，Agent 页面不显示“工具调用被拒绝”红色错误；回合状态为 `paused`/flow `needs_input`。操作员批准后 worker 从同一 session transcript 按 `tool_call_id + tool_name` 找到原顶层工具调用，用原 arguments 构造新的唯一 `tool_call_id` 在下一 Attempt 由 core 直接执行（消费一次性 grant 或 remember），再继续模型循环，不让模型重写参数；审批/拒绝结果通过 `run_with_hidden_context` 作为内部 system 上下文，不显示为用户输入也不回显工具参数。同组含 question、调用来自 `batch`/`tools_call` 代理或历史不可定位时回退旧的提示重发 + 精确 grant 路径；拒绝操作员答案仍把原因交给模型调整。
- 运行中策略同步（#292，ADR-0197）：新增 `managed_policy_update {workspace, auto_approval}` 宿主能力，按项目根（含 worktree）匹配未终态托管 WorkUnit，保留 `stage` 更新并持久化 policy，同时更新已注册受管 gate 的 `tools.auto_approve`；`apply_snapshot` 在本地已有 policy 时不再用旧 flow 快照覆盖。已 pending 的 approval Request 不被自动回答；question 自动回答阶段变化从下一 Attempt 生效；模型侧 `agent.*` 宿主工具仍禁用。
- 强制 stage gate（#281，ADR-0190）：`managed_turn` 可选输入 `gate {id,title,description,approve,options}`；`approve` 固定为 `approve`，`options` 恰有 `approve`/`rework` 两个 id（label 自定义）。模型回合正常结束且没有待答问题/审批时，Worker 若尚未看到操作员批准，返回 kind=gate 的 `needs_input` RequestGroup；`decision=approve` 才批准，`decision=rework` 作为返工。批准记录与 gate 配置写入 `worker_context`，回答后在同一 session 续跑；未批准前绝不标 completed，gate 不参与推荐答案自动回答。返工把 `feedback` 作为同 session 的用户输入，修改完成后再次打开 gate。
- 分段托管与步数检查点（#296，ADR-0201）：`managed_turn` 可选 `segments` 数组（每项是 prompt 变量覆盖对象）；Agent 用一个固定 prompt 模板逐项渲染，在同一 session/worktree 内按顺序为每个 segment 启动独立模型回合，`segment_index` 与已渲染 prompt 跨 Attempt 持久化（回答 Attempt 只带 `answers` 时仍能续当前票）。`max_model_steps` 只约束单个模型回合；达到上限后比较回合前后 git worktree 指纹（HEAD、`git diff HEAD --binary`、`git status --porcelain -z --untracked-files=all` 与未跟踪文件内容），有变化且该段自动续跑少于 4 次时以隐藏系统上下文继续，否则按 `turn_failed` 交回 flow recovery；没有 `segments` 时保持旧的单回合行为。
- 分段开工确定性动作（#312，ADR-0216）：`segments[]` 可带 `on_start {tool, arguments}`；Agent 在每段模型回合前经 `host_client.call` 执行（`tool` 为 `<plugin>.<capability>`，拒绝 `svcd`/`flow`/`agent`/`mcp` 保留服务；`arguments` 必须是对象）。动作与 `segment_prompts` 对齐持久化为 `segment_starts`，回答 Attempt 从本地状态恢复；步数续跑、自动回答、审批重放不重复执行，恢复/重试 Attempt 在开始时重跑当前段（hook 必须幂等）；动作失败在模型回合前以 `segment_start_failed` 失败，不执行该段代码工作。

- 托管会话直接交互（#313，ADR-0217；修订 #278/ADR-0189 的只读；#315 移除常驻状态横幅；#317 顶栏按钮改为图标；#318 改用独立 `inbox` 图标避免与 Deck `taskList` 重复）：允许直接对话与运行中 `steer` 插话；顶栏仅托管主会话显示图标按钮（title/aria-label「打开 Flow 待办」），G1–G4 gate 与 recovery 仍去 WebXUI。Worker 启动回合前等待会话空闲（lease lost / cancel 有确定收尾）。纯 question 待办沿用 question 卡片，回答经 `flow.requests.answer` 写回同一个 flow RequestGroup，不启动额外普通回合；含 approval 的待办组（含混合组）在会话内轻量「Flow 待办」面板整组提交；普通用户回合的 `approve` 照旧可用；`cancel` 仍拒绝托管会话。WebXUI 作为同一 RequestGroup 的另一入口无需改动。
- 托管中断恢复记录最新 turn（#314，ADR-0218）：`record_turn_started` 每次以当前 turn 覆盖 `AttemptRecord.turn_id`；`mark_attempt_interrupted` / `run_attempt` 优先写最新已知 turn。恢复判定 Final 前校验传入 turn 是最近 transcript 中最大 turn，否则返回 Partial；旧 turn 的 final 不再让多段 WorkUnit 提前完成。单 turn、finish 丢失且 transcript 已有 final 的免模型恢复保持。
- 未完成中断恢复走 `RetryLastStep`（#320，ADR-0221）：Partial 恢复按 `/retry` 语义原地重试上一个模型步骤，不把恢复说明追加成新的 user 消息；session 仍复用，用户消息数不变。问题/审批回答与已有失败 Attempt 的恢复路径不变。
- 区分中断与失败（#322，ADR-0223）：`interrupted` + Partial（含已消费 answers 的回答回合）走 `RetryLastStep`，不新增 user 消息；`finished_failed` / 回答 Attempt 的 previous_failed 改为新 Attempt 的隐藏 system 上下文，携带上一 Attempt 的 `error`（截断到 2,500 字符），让模型知道上次失败原因，不把日志变成用户输入。`Final` 免模型收口与 `NotStarted` 的 continuation prompt 保留。

## 能力

| 能力 | 作用 |
| --- | --- |
| `status` | 工作区、模型、Key 来源、skills 根、活动会话、运行状态、上下文 token 占用与工具调用指标 `tool_metrics` |
| `state` | 首屏/外部聚合入口：读取当前会话最近一段消息（首屏预算 256 KiB，超长历史从最旧消息截断并返回 `messages_offset`/`messages_total`，滚动到顶继续按页加载）、会话列表、项目列表、累计 usage 与上下文 token 占用；没有活动会话时恢复或新建 |
| `session_state` | 读取当前活动会话的轻量状态（不包含 `sessions`/`projects` 列表），供切换会话后按需刷新 |
| `history_turns` | 按轮次分页读取摘要（默认 20 轮；`before_turn` + `limit` 取更早一页），供右侧历史导航条使用 |
| `slash_suggestions` | 返回斜杠补全候选（系统命令与当前有效技能目录），支持 query 过滤 |
| `attachment_upload` | 把宿主 blob（网页端先 `uploadBlob` 再传 `blobArg`）保存为附件到 Agent 插件 data 目录的 `attachments/<session_id>/`（≤20MB），返回相对路径/类型/大小/SHA-256 |
| `session_set_options` | 设置会话级自动审批覆盖、Agent 模式（read_only/workspace_write/full_access）、provider/model/reasoning_effort 与上下文预算档位 `context_profile`（null 清除覆盖并跟随插件配置；运行中的会话拒绝修改模型/档位）；响应返回最新模型选择、`context_tokens`/`context_window`/`compaction_threshold`/`context_profile`，页面据此立即刷新上下文用量；`chat` 也支持可选 `mode`、`provider`、`model`、`reasoning_effort`（同校验与 `null` 语义），在回合启动前应用，运行中会话拒绝修改 |
| `provider_catalog` | 返回 openai core 配置的 provider、模型列表与推理等级；直接按配置的 `models` 数组生成，不请求 `/models`、不落盘缓存，API Key 不返回页面 |
| `presets_list` / `preset_save` / `preset_delete` / `preset_activate` / `preset_reset` | Agent 预设列表、保存、删除、激活与内置预设恢复初始值；内置 Standard、编程模式与 WebXUI 开发也可保存覆盖（`customized` 标记），包含 system_prompt/skills_root/auto_approve/approval_timeout_secs 及可选 tool_groups/host_tools/resident_host_tools/resident_builtin_tools（不含模型配置）；保存活动预设、激活预设或恢复活动内置预设后按当前预设与 openai core provider 配置重建核心 |
| `preset_tool_options` | 返回预设编辑器的只读候选：按来源插件分组的宿主工具（canonical id、可读名、只读标记、说明）、工具组、可延迟加载内置工具、16 个上限与目录警告 |
| `mcp_list` / `mcp_save` / `mcp_delete` | MCP 服务器配置与项目分配管理（运行时常驻客户端接入见 #991） |
| `subagent_children` | 解析 subagent 工具结果，返回子会话树与运行中子代理 |
| `session_view` | 按会话 id 读取只读 transcript/标题/项目/运行状态，供子会话 tab 使用 |
| `background_tasks` | 汇总主会话运行回合、后台进程 job 与后台调用作业（子会话数据只走 `subagent_children`，不再重复） |
| `background_tasks_clear` | 清空已完成/中断的后台进程 job 与调用作业（子会话由子会话弹窗的「清空」管理） |
| `file_preview` | 预览项目工作区文件（`full_access` 会话可访问工作区外文件；`file_preview`/`file_download`/`reveal_path`/`file_blob` 支持可选 `workspace` 指定面板关联的 tracker 工作区，显式覆盖为已登记项目根或仍存在的会话工作区时，不要求旧会话工作树存在；内部 `attachments/...` 优先读插件 data 目录，缺失的图片仅在旧会话记录有内嵌 `images[].data_url` 时回退）：文本返回文本、图片返回 data URL、其它返回 other |
| `file_exists` | 轻量检查项目工作区内的路径是否存在（返回 `exists`、`kind`、`size`，不读取内容）；沿用 `file_preview` 的工作区/附件/`full_access` 围栏 |
| `file_download` | 返回项目工作区文件的 base64 供下载（≤20MB） |
| `reveal_path` | 在宿主资源管理器中定位文件（`full_access` 会话可定位工作区外文件） |
| `list_directories` | 只读列举绝对路径下的直接子目录（空路径返回盘符/根目录；最多 500 项），供项目目录选择器使用 |
| `projects_list` | 列出已登记项目的名称、绝对路径、会话数与选中/活动项目，并返回默认项目位置 `root` |
| `project_create` | 在指定父位置（缺省默认位置）创建 `<名称>` 项目目录并初始化 `.scratch`（名称全局唯一，拒绝非法字符与 Windows 保留名） |
| `project_open` | 登记已有项目目录，缺少 `.scratch` 时自动创建；不移动/复制文件，已有会话按 workspace 路径归组；不同路径目录 basename 重名时自动生成 `<name>-<路径哈希>` 别名并在响应 `name_conflict` 标出，返回的 `project.name` 供后续会话/清理寻址 |
| `project_select` | 选中并持久化指定项目，不切换当前活动会话；活动会话切换或新建时同步更新选中项目，未分组会话清空选中项目 |
| `project_migrate` | 将项目目录迁移到新的父位置（目标 `<新位置>/<项目名>`），同步项目注册表、会话工作区元数据与活动状态；运行中拒绝 |
| `ungrouped_migrate` | 将未分组会话的遗留工作空间目录迁移到新的父位置（目标 `<新位置>/<目录名>`），同步会话 `workspace` 路径；缺少 `.scratch` 时自动创建并登记为项目；运行中拒绝 |
| `project_rename` / `project_delete` | 重命名/删除项目并同步项目注册表、会话元数据与日志；`project_delete` 默认只移除项目注册项，保留项目目录、`.scratch`、会话与其它全部数据，传 `delete_scratch: true` 时才删除 `.scratch` 与项目内会话数据（目录无其它文件时删除整个目录）；已登记项目的 `.scratch` 已不存在时仍可删除项目；`delete_scratch: true` 会先按项目内会话及其全部子会话（含使用独立 worktree 的子会话）收集删除目标并清理 job 快照，任一后台任务仍在运行/停止中时拒绝删除并返回明确错误 |
| `sessions_list` | 列出所有会话的标题、所属项目、归档/活动/运行状态 |
| `session_new` | 关闭当前会话、清理待审批、在指定/当前/默认项目下新建会话；可选 `title` 与仅后台会话（`active=false`）使用的 `preset`（另可传 `workspace`）；传 preset 时用对应预设立独立 Core，不改全局 active preset，并把 profile 随会话覆盖持久化 |
| `session_delete` | 永久删除会话日志与元数据并清理无引用的孤儿 blob，同时清理该会话的附件、上下文、`session-index` 与 job 快照；删除根会话会级联删除其全部子会话，后台任务或子会话仍在运行/停止中时拒绝删除并返回明确错误；当前活动会话删除后切换到同项目下一个既有会话，没有才新建 |
| `session_switch` | 只激活指定会话并恢复其 JSONL 历史，返回最小确认；不再接受 `include_state`、不返回聚合状态；前端随后单独调用 `session_state` 读取当前会话 |
| `session_rename` | 重命名会话并持久化标题 |
| `session_archive` / `session_unarchive` | 归档/取消归档（保留日志，仅从默认列表隐藏） |
| `extensions_list` | 列出内置与外部 SPK 扩展、类型、权限、来源、启用状态与不可用原因 |
| `extensions_set_enabled` | 启用/停用某个扩展并持久化到 `extensions.json`，重新计算模型语法贡献；活动会话空闲时会重建核心并恢复会话，使新语法在下一轮生效 |
| `extensions_refresh` | 重新读取宿主插件目录中的外部扩展声明并刷新列表 |
| `preferences_get` | 读取 Agent 界面通用设置（`suggestionsEnabled`） |
| `preferences_set` | 保存 Agent 通用设置；`suggestionsEnabled` 变化时重建 core，移除或恢复 `suggest_next_steps` 工具 |
| `chat` | 启动一个用户回合，或 `steer: true` 在运行中插话（下一个模型步骤并入当前回合）；立即返回 `accepted`/`steered`；事件经 `notifications/message` 推送 |
| `retry_turn` | 原地重试上一回合失败/中断的模型步骤，不新增 user 消息；可选 `session_id`（active 或后台会话）与 `max_model_steps`；带 `session_id` 时后台/非 active 会话也可重试，UI `/retry` 不传参数仍作用于当前会话 |
| `cancel` | 取消当前活动会话的运行中回合 |
| `approve` | 批准/拒绝等待中的工具调用（`tool_call_id` + `approve`/`deny`） |
| `managed_turn` | flow activity 绑定契约能力（effect `write`，非幂等）；支持 `segments` 按票/分段逐项启动回合；直接调用只预检输入（含 gate 配置与 segments）并解析/固定 prompt，不创建会话或启动回合 |
| `prompt_resolve` | `{name, plugin?}` 解析 Agent SPK `payload/prompts/<name>.md`，返回 `{plugin, name, version, sha256}` 并写 prompt pin 快照 |
| `managed_status` | 读取 flow worker 注册状态、provider session/capacity、活跃 Attempt 租约与受管会话摘要（只读） |
| `managed_policy_update` | 把项目最新 `auto_approval` 同步到匹配 workspace 的运行中托管 WorkUnit 与活动 gate；仅受信宿主/插件调用（write） |

## 配置

配置模板在 `package/config/config.json`，配置页可修改：

模型的 provider、API Key、默认模型、模型元数据（上下文窗口、最大输出、输入类型）与推理等级统一在 `openai` 系统组件配置（`openai` 插件 README 的 provider 配置：`providers[]` 内每个 provider 带 `models[]` 与 `reasoning_efforts`），Agent 不重复保存也不接受旧模型配置字段。

| 字段 | 默认 | 说明 |
| --- | --- | --- |
| `workspace` | 空 | 默认项目位置（新建项目未选择位置时的父目录）；空为插件 `data/workspace`，相对路径相对 data 目录；已登记项目可位于任意绝对路径 |
| `skills_root` | 空 | Skills 根目录；空为随包 `payload/skills`（递归加载其中 SKILL.md） |
| `web_tools` | `true` | 向模型注册 `web_search` / `web_fetch`，通过本机 svcd 调用已安装的 web-search / web-fetch 插件 |
| `host_tools` | `true` | 经插件桥直接读取宿主能力目录（排除 `agent.*`、`*.start`、svcd 生命周期操作与 `mcp.*`）；关闭只关闭宿主来源，`tools_*` 元工具保留 |
| `tool_groups` | 空（全部） | 启用工具组：`core`、`web` 与 `host_read`、`svcd`、`flow`、插件/服务 id；不影响外部 MCP 工具 |
| `resident_host_tools` | `svcd.services` | 直接注册到模型顶层工具列表的顶层宿主工具（canonical 或可读名）；仅显式配置生效（Deck 等高频工具需在配置或 Agent 预设显式设为顶层），上限 16 个，其余走加载策略搜索/调用 |
| `host_tool_projects` | 空（不限制） | 项目级宿主工具分配：`{projects, all_projects, groups, plugins}` 数组（宿主工具组/插件（服务））；配置后未匹配项目不加载宿主工具 |
| `host_tool_loading` | `search` | 宿主工具加载策略：`search` 只保留顶层宿主工具与固定元工具；`upfront` 全部前置；`auto` / `auto:N%` 按可延迟工具定义 token 与当前会话模型 `context_window` 百分比扣除已强制顶层工具后的预算自动选择，并在会话内固定 |
| `system_prompt` | 空 | 附加到内置系统提示后的自定义指令；作为隐藏上下文进入模型请求，不写入会话 transcript |
| `workspace_instructions` | `true` | 读取当前项目工作区根目录的 `AGENTS.md` / `GLAD.md` 并隐藏注入模型上下文；预算为 `min(档位基数, U/8)`，超限截断并附完整文件路径 |
| `context_profile` | `balanced` | 设置页“上下文预算档位”：`frugal`/`balanced`/`quality`；影响触发比例、最近保留、保留用户原文、摘要输出、技能目录、工作区规则与 active_state 预算，显式配置覆盖仍优先；可用 `session_set_options.context_profile` 按会话覆盖，null 恢复继承 |
| `tool_wait_ms` | `10000` | 工具调用同步等待窗口（毫秒，100–600000）；窗口内完成按原样返回，超过后自动转后台并返回 `running + job_id`，工作继续且只执行一次。适用于 `exec`、`subagent` 与外部 MCP 工具；`jobs start` 入口不变 |
| `auto_approve` | `false` | 自动批准工具调用；仅用于完全受信任环境 |
| `max_concurrent_sessions` | `4` | 允许同时运行的会话数量上限（1–16）；切换会话时后台会话继续运行。只限制运行中的回合，不限制根会话总数 |
| `max_loaded_sessions` | `0` | 允许同时驻留内存的顶层根会话数量（0–1024，0 表示不限）。只限制已打开/后台挂起的根会话数量，不影响运行并发；`0` 默认不限制。 |
| `compaction_threshold` | `0` | 压缩阈值覆盖（tokens）；`0` 按上下文窗口自动推导；上下文窗口取自 `openai` 配置里每个模型的 `context_window`（缺失时回退内置 128000） |
| `keep_recent_messages` | `0` | 压缩后优先保留的最近消息条数；`0` 自动（`clamp(W/16000, 4, 32)`）；最后一条用户消息及其后工作过程始终保留 |
| `keep_recent_tokens` | `0` | 压缩后最近消息的 token 预算；`0` 自动（可用窗口的 10%/16%/25%，随 profile）；尾部超预算也不退化为 0 |
| `keep_user_message_tokens` | `0` | 压缩后逐字保留原始用户消息的 token 预算；`0` 自动（`clamp(U/divisor, min, max)`，随 profile，且不超过窗口的 1/4） |
| `output_reserve_tokens` | `0` | 为模型输出预留的 token；`0` 自动（模型配置了 `max_output_tokens` 时取 `min(max_output_tokens, 窗口/4)`，否则最多 8192 且不超过窗口的 1/16） |
| `headroom_tokens` | `0` | 额外安全余量；`0` 自动（最多 32768 且不超过窗口的 1/6） |
| `min_reclaim_tokens` | `0` | 缓存感知闸门：摘要回收量低于该值时跳过（溢出恢复除外）；`0` 自动（窗口的 1%，至少 512） |
| `overflow_retries` | `1` | 上下文窗口超限后强制压缩并重试的最大次数（0–5） |
| `tool_result_prune_threshold_chars` | `8192` | 超过该字符数的工具结果在压缩前修剪为头+尾；`0` 禁用修剪 |
| `tool_result_prune_head_chars` | `4096` | 修剪保留的头部字符数；头+尾必须小于阈值 |
| `tool_result_prune_tail_chars` | `1024` | 修剪保留的尾部字符数；头+尾必须小于阈值 |
| `spill_threshold_chars` | `16384` | 工具结果超过该字符数时写入会话隔离的 spill 文件并返回头尾预览与读取路径；`0` 关闭自动 spill |
| `spill_preview_head_chars` | `4096` | spill 预览保留的头部字符数；头+尾必须小于自动 spill 阈值 |
| `spill_preview_tail_chars` | `1024` | spill 预览保留的尾部字符数；头+尾必须小于自动 spill 阈值 |
| `spill_max_file_bytes` | `16777216` | spill 缓存单文件上限；超出部分缓存截断并标注，持久原文仍保存完整内容 |
| `spill_max_total_bytes` | `67108864` | 每会话 spill 缓存总字节上限；按最旧优先清理缓存，持久原文不参与清理 |
| `spill_max_files` | `64` | 每会话 spill 缓存文件数上限；按最旧优先清理缓存，持久原文不参与清理 |
| `skill_max_chars` | `32000` | Skill 工具与 `/skill:` 注入的技能正文上限；超出截断并提示技能目录资源 |
| `skill_reload_budget_chars` | `0` | 压缩后活跃技能正文重挂总预算；`0` 仅保留已加载技能名称与目录提示，需要时用 `Skill` 重载 |
| `session_notes_max_chars` | `32768` | `session_note` 会话笔记最大字符数 |
| `summary_max_retries` | `2` | 摘要失败/溢出/收缩校验不通过时的最大重试次数（0–10）；耗尽后降级确定性摘要 |
| `context_spill_enabled` | `true` | 回滚开关：关闭后不写入 spill 文件（自动 spill、exec/子代理输出落盘与修剪原文落盘），没有可读 spill 时工具结果修剪也不执行，会话笔记仍可用 |
| `context_prune_enabled` | `true` | 回滚开关：关闭后跳过工具结果修剪阶段（仍需有可读 spill 才能修剪） |
| `context_compaction_enabled` | `true` | 回滚开关：关闭后不执行摘要压缩（压力自动压缩、溢出恢复压缩与 `/compact`）；压力触发下只要有可读 spill，修剪仍可独立生效；溢出错误直接返回并持久化 |
| `mcp_trust_read_only_hints` | `false` | 是否信任外部 MCP 工具的远端 `readOnlyHint` 作为只读自动放行依据；默认全部按写权限审批 |
| `context_dedupe_ttl_secs` | `600` | 跨轮重复工具结果去重窗口（秒，0–86400，0 关闭）；仅去重已成功 spill 的非错误结果，命中前读取原 spill 文件逐字节校验，条目仅内存保存并在重启后失效 |
| `shared_workspace`（Core 固定开启） | `true` | agent 插件允许多个会话共享同一项目工作区并行运行 |
| `approval_timeout_secs` | `300` | 等待 UI 审批的超时；超时按拒绝处理 |

## 模块地图

| 变化域 | 模块 |
| --- | --- |
| 插件状态、构造与依赖装配 | `src/plugin/mod.rs`、`src/plugin/lifecycle.rs`、`src/plugin/build.rs` |
| 能力分发与帧预算 | `src/plugin/dispatch.rs`、`src/plugin/frame.rs` |
| 审批、待处理请求与记住授权 | `src/plugin/approvals.rs`、`src/plugin/chat.rs` |
| 会话列表、切换、新建、选项与归档 | `src/plugin/sessions.rs`、`src/plugin/snapshot.rs` |
| 会话删除、分叉、回退、搜索、导出、审计 | `src/plugin/session_ops.rs` |
| 子代理与会话视图 | `src/plugin/subagents.rs`、`src/plugin/session_view.rs` |
| 文件预览/下载/定位、附件与路径围栏 | `src/plugin/files.rs`、`src/plugin/reveal.rs` |
| 项目、任务、MCP、预设与扩展能力 | `src/plugin/projects.rs`、`src/plugin/project_registry.rs`、`src/plugin/browse.rs`、`src/plugin/jobs.rs`、`src/plugin/mcp.rs`、`src/plugin/presets.rs`、`src/plugin/extensions.rs` |
| Provider 配置读取、模型目录与请求路由 | `src/plugin/providers.rs`、`src/plugin/provider_config.rs`、`src/plugin/provider_models.rs` |
| 宿主工具目录与 MCP 工具加载 | `src/plugin/host_tools.rs`、`core/src/tools/mcp_provider.rs` |
| 会话持久化索引/活动状态与会话级工具 profile | `src/plugin/state.rs`、`src/plugin/runtime.rs`、`src/plugin/session_profile.rs`、`src/plugin/catalog.rs`、`src/plugin/turn_leases.rs` |
| 提示词与共享辅助 | `src/plugin/prompt.rs`、`src/plugin/helpers.rs`、`src/plugin/util.rs` |
| 插件测试 | `src/plugin/tests.rs`、`src/plugin/tests/` 子模块、`src/plugin/provider_tests.rs`（外置测试，生产行按 0 计） |
| flow 托管回合 worker（协议/托管会话/审批 gate/问题上抛/stage gate/prompt 固定，ADR-0187、ADR-0190） | `src/plugin/managed/**`（`worker.rs`、`turn.rs`、`attempt.rs`、`approval_replay.rs`、`runner.rs`、`recovery.rs`、`session.rs`、`requests.rs`、`stage_gate.rs`、`gate.rs`、`policy.rs`、`prompt.rs`、`protocol.rs`、`state.rs`、`mod.rs`；测试在 `src/plugin/managed/tests/**`） |
| Core 会话状态与生命周期 | `core/src/session/mod.rs`、`core/src/session/handle.rs` |
| Core 模型流与工具循环 | `core/src/session/run.rs`、`core/src/session/tools.rs`、`core/src/session/batch.rs` |
| Core 压缩、摘要与维护 | `core/src/session/context.rs`、`core/src/session/summary.rs`、`core/src/session/maintenance.rs`、`core/src/session/recovery.rs` |
| Core 回查归档与保留消息 | `core/src/session/archive.rs`、`core/src/session/retained.rs` |
| Core 持久化与事件 | `core/src/session/persist.rs`、`core/src/session/commands.rs`、`core/src/session/hook.rs` |
| Core 后台任务与调用作业 | `core/src/jobs/**`、`core/src/host_jobs.rs`、`core/src/session/background.rs` |
| 前端会话状态与子代理状态展示 | `package/payload/web/agent-session-state.js` |

文件预算由 `node tools/size-lint.mjs` 守护；规则见仓库根 `AGENTS.md`。

## 构建与安装

```bash
cd plugins/agent
plugin-tools build --platform x86_64-pc-windows-msvc
plugin-tools check dist/agent-0.41.23-x86_64-pc-windows-msvc.spk
# 本地未签名安装需要 svcd.conf 的 allow_insecure_install = on
plugin install dist/agent-0.41.23-x86_64-pc-windows-msvc.spk
plugin start agent
```

安装后用 svcd 控制台打开插件 UI；或在本地回环调用：

```bash
curl -s -X POST http://127.0.0.1:8787/api/v1/call \
  -H 'content-type: application/json' \
  -d '{"name":"agent.status","arguments":{}}'
```

## 本地验证

插件单测：`cargo test --offline --bin agent`（配置解析/路径、事件 JSON 映射、会话列表/切换/重命名/归档/重启恢复、显式技能隐藏正文注入、轮次摘要与 20/10 分页、扩展清单/状态机/启用持久化/模型语法预算、交互响应校验/过期/fork/rewind/裁剪，以及用本地 OpenAI SSE mock 跑通 `state` → `chat` → `write_file` 工具 → 完整 transcript 的闭环；另有 `managed::tests` 的 flow worker 协议、托管会话/问题/审批/prompt 固定、租约恢复与 ≥4 并发验收）；前端 UI 回归测试：`node tests/ui-dom.test.mjs`。

核心单测：`cd plugins/agent/core && cargo test --offline`（分段轮转与重启读取、按页/按引用读取不打开更早段、检查点恢复只读活动窗口、摘要 token 验收与溢出重试、Blob 外置、归档只渲染原始消息等）。

端到端闭环可在仓库外准备一个本地 OpenAI SSE mock，在 `openai` core 配置 provider 与默认模型、设置 `auto_approve` 后调用：`agent.chat` 启动回合 → `agent.state` 读取完整消息 → 检查工作区文件；`auto_approve=false` 时在 SSE `approval_request` 之后调用 `agent.approve`。当前实现用该方式在本机 svcd 上验证过纯文本回合、工具写入回合与人工审批回合。


## 测试与部署

- 核心与插件测试：在 `plugins/agent` 运行 `cargo test`，在 `plugins/agent/core` 运行 `cargo test`。

- 自动部署（默认 agent）：`node tools/deploy-plugin.mjs agent`。

## 上下文预算（第二批）

- 工具目录存在且 `host_tool_loading` 非 `upfront` 时，`read_file`、`write_file`、`edit_file`、`grep`、`glob`、`exec`、`batch`、`subagent`、`jobs`、`web_search`、`web_fetch`、`session_note` 内置工具走按需加载：原生延迟协议（Responses / Anthropic Messages）按 `defer_loading` 延迟，命中 `tools_search` 后用 `tool_reference` 直接调用；Chat Completions 等非原生协议从顶层移除 schema，先用 `tools_search` 取 input_schema，再用 `tools_call` 调用。`tools_search`/`tools_describe`/`tools_call`、`Skill` 与 `suggest_next_steps` 常驻；`host_tool_loading=upfront` 保持内置工具常驻兼容路径。
- `tools_search/tools_describe/tools_call` 统一检索内置、宿主与外部 MCP 工具；内置条目 `source=builtin`，沿用只读/工作区/工具组过滤。
- 窗口自动预算：`keep_recent_messages` 默认 `clamp(W/16000,4,32)`；保留用户原文默认 `clamp(U/16,2,000,16,000)` 且不超过窗口 1/4；技能目录按可用窗口 1% token 预算并限制单技能描述 1,280 字符；工作区规则取 `min(4,000, U/8)`，均在每次请求按当前会话策略生效。
- `active_state` 增加总 token 预算（balanced 为 `min(2% U, 4,000)`）与 section 预算（用户约束 25%、最近文件 20%、运行任务 20%、已加载技能 30%、笔记/冷索引 5%，按头部扣除后的剩余预算分配）；原有条数/字符限制继续作为二级上限，超预算内容截断并带标记。
- `context_policy` JSON 增加 `keep_user_message_tokens_resolved`、`workspace_rules_tokens`、`skill_catalog_tokens`、`skill_description_chars`、`active_state_tokens`，展示当前实际解析值。
- ContextProfile 三档：`frugal` / `balanced`（默认） / `quality`；触发比例 0.75/0.80/0.85、最近保留 10%/16%/25% U、摘要输出 U/32、U/16、U/8、保留用户原文按档位 clamp、技能目录 0.5%/1%/2% U、active_state 1%/2%/4% U（上限 2k/4k/8k）、工作区规则 2k/4k/8k 且不超过 U/8。显式配置的阈值/保留 token/保留用户原文覆盖不被档位切换改写；`context_policy.profile` 展示当前档位。全局配置通过设置页的“上下文预算档位”字段（`package/config.schema.json`）或配置文件 `context_profile` 修改；会话级覆盖通过 `session_set_options.context_profile`（暂无独立输入框选择器）。
