# deck

统一 tracker 后端插件：本地继续读写工作区里的 Markdown（`.scratch/<effort>/`）；
远端只做 **Issues 托管 tracker**（GitHub / GitLab / Gitee），用统一的标签 + 正文约定
映射到同一套 `Snapshot / Effort / Map / Spec / Issue / Comment` 领域模型。默认使用本地 Markdown，
不需要 GitHub、不需要网络，也不要求工作区里的 Markdown 已被 git 跟踪。

## 能力

| 能力 | 作用 |
| --- | --- |
| `snapshot` | 读取当前 tracker 的 efforts、地图/规格、issues、阻塞引用、评论数与后端能力/只读状态；远端 Issues 后端支持 `page` 按页读取（每页 50 条，返回 `pagination`）和 `refresh: true` 绕过缓存同步当前查询页，本地后端返回完整快照 |
| `issue_detail` | 按 `id` 读取单票摘要、正文、frontmatter、评论与 `open` 打开信息（本地为文件，远端为 issue URL）；远端支持 `refresh: true` 绕过详情缓存 |
| `map_tickets` | 读取一个 effort 的 map/spec 文档、全部子票与阻塞边（含阻塞方是否仍未完成） |
| `issue_comments` | 读取单票评论列表 |
| `issue_create` | 本地在 effort 下创建 `NN-slug.md`（全局递增编号、frontmatter、原子写入）；远端创建托管 issue 并写 `Effort` / `Type` / `Part of` / `Blocked by` 约定 |
| `issue_update` | 更新 title/status/labels/blockedBy/type/partOf；本地保留未知 frontmatter 与正文，远端走平台原生字段 + 正文约定 |
| `comment_add` | 本地追加到 `## Comments` / `## 评论`；远端发布为平台 issue 评论 |
| `init_tracker` | 仅本地后端：在当前工作区初始化 `.scratch/<effort>/` 的 `map.md`、`spec.md` 与 `issues/` 骨架；远端后端会明确拒绝 |
| `list_directories` | 面板目录选择器用：列出指定绝对目录的直接子目录（不读文件内容），省略 `path` 返回根目录/盘符；最多 500 项 |
| `preferences_get` | 读取当前 Agent 工作区在插件 `data/preferences.json` 保存的面板偏好（Tracker 位置/后端选择），桌面版与 Web 版共享 |
| `preferences_set` | 保存/清除当前 Agent 工作区的 Deck 面板偏好；写入插件 data 目录，原子替换 |
| `context` | Agent 工具：确认当前工作区、后端、可写状态与地图清单，返回工具用法说明 |
| `issue_list` | Agent 工具：按状态/类型/label/assignee/关键词列出地图、规格与任务薄行 |
| `issue_get` | Agent 工具：按 key 读取票/地图/规格的正文、关系、label、assignee、进度与评论 |
| `issue_patch` | Agent 工具：改评论、label、assignee、标题正文、进度、维护者原话与关闭（正文替换要 bodyDigest） |
| `issue_report` | Agent 工具：上报当前会话在办/处理过的票到本机在办表（开始/切换/完成/释放某票时调用，保持胶囊显示当前任务），支持 release 撤销误报；与 DSH 一致，`issue_create`/`issue_patch`/`map_link`/`map_plan_create` 成功后也会自动把涉及的票记入当前会话工作路线 |
| `map_snapshot` | Agent 工具：查看地图全部子票、进度统计与阻塞边 |
| `map_link` | Agent 工具：补 parent / blockedBy 边或按 edges 批量写边并读回 |
| `map_plan_create` | Agent 工具：一次建整张地图骨架（地图 + 子票 + 边），planId 复用已完成结果 |
| `work_route` | Agent 工具：读取本工作区在办表（按会话分组，默认近 24 小时，可 includeStale） |
| `probe` | Agent 工具：返回 Deck 工具通道与版本诊断信息 |
| `list_backends` | 列出已注册的后端适配器（本地 Markdown 在前，其后 GitHub/GitLab/Gitee Issues），供面板后端选择器使用 |
| `pick_directory` | 打开系统文件夹选择器（Windows FolderBrowserDialog / macOS choose folder / Linux zenity/kdialog）；返回所选绝对路径或取消标志，服务会话/无桌面工具时由面板回退内置目录选择器 |

tracker 后端相关能力（`snapshot` / `issue_detail` / `map_tickets` / `issue_comments` /
`issue_create` / `issue_update` / `comment_add` / `init_tracker`）都接受可选 `workspace`、
`trackerRoot` 与 `backend` 参数（覆盖配置里的 `workspace`/`tracker_root`/`backend`；
`trackerRoot` 传空串表示忽略配置强制自动探测，面板始终显式传这些参数）；本地后端的读写限制在该
工作区内，远端后端只访问被选中的托管仓库。`id` 本地是工作区相对路径（例如
`.scratch/alpha/issues/01-first.md`），远端是 `#<issue 编号>`（GitHub/GitLab 为数字，Gitee 为
`I8K2L1` 这类字母数字串）。`list_directories`、`list_backends` 与 `pick_directory` 是面板辅助
能力，不接受工作区/后端参数。

## 本地 Markdown 格式

默认 tracker 根为 `<workspace>/.scratch`；如果存在 `docs/agents/issue-tracker.md` 且其中用反引号
或目录词元声明了本地目录（例如 `` `.board/` ``），优先使用该目录。`tracker_root` 配置显式指定时
优先级最高。

```
<tracker_root>/
  <effort>/
    map.md
    spec.md
    issues/
      01-first.md
      02-second.md
```

- 需求目录也可以嵌套在已有需求目录下（例如 `.scratch/pdf-edit/zh-font-edit/spec.md`）；
  扫描会跳过隐藏目录、`issues/` 与指向工作区外的符号链接/联接，嵌套目录的 effort 以相对
  tracker 根的路径作为 slug（如 `pdf-edit/zh-font-edit`），其票的读写、评论与阻塞解析仍按
  该目录下的 `issues/` 工作。
- 规格的规范引用是 `<effort>/spec`（如 `pdf-edit/zh-font-edit/spec`）；工具同时接受
  `spec.md` 路径、`<目录 basename>/spec`（旧写法 `zh-font-edit/spec`）、frontmatter `id`
  以及带 `effort`/`feature` 的 `00`，解析后统一回到规范引用。目录归属是本地 Markdown 父子
  关系的事实来源：同一 `<effort>/issues/` 下的票自动归到该 effort 的规格/地图，手写票也
  能被面板、详情和工具识别；`part_of` 在读取别名与写入时都会归一化为规范父票引用。
- `map.md` / `spec.md` / issue 支持 YAML 风格 frontmatter：
  `id`、`title`、`status`、`type`、`labels`、`blocked_by`、`part_of`、`progress` 等；
  未知 frontmatter 字段在更新时原样保留。
- 没有 frontmatter 的文件支持顶部约定行（允许先有 `# 标题` 与注释）：
  `Status:`、`Type:`、`Labels:`、`Blocked by:`、`Part of:`、`Priority:`、`Progress:`。
  frontmatter 同名键优先。
- 标题取 frontmatter `title`，否则取首个 `# ` 标题，否则取文件名。正文展示时会去掉 frontmatter、
  顶部元数据行、首个 H1 与评论节。
- 评论位于 `## Comments` 或 `## 评论` 下，每条以 `### 作者` / `### comment N` 开头；
  `comment_add` 追加到该节末尾（或文末新建）。
- 偏好只按 Agent 会话对应的 tracker 项目根保存 Tracker 位置与后端，不继承其它项目的最近位置/后端；没有显式覆盖时跟随当前项目工作区，票据开发会话的 `<project>/.worktrees/<key>` 会先归并到 `<project>`（面板去掉 Windows `\\?\` 前缀），避免例如 Gitee 项目继承 GitHub 项目位置后出现主机不匹配。项目重命名时接收 `workspaceRenamed` 广播，把偏好键从旧项目路径迁移到新路径并清理旧键；旧 worktree 键偏好也会迁移到项目根；偏好键统一 `/` 分隔并去掉尾斜杠。
- `blocked_by` 引用支持 `01`、`#01`、`02-slug`、`effort/01`；同一 effort 内会解析成 issue id
  放进 `blockedByIds`，原始引用保留在 `blockedBy`；`map_tickets.edges` 给出 `blockerOpen`。
- 状态 `done/closed/resolved/cancelled/wontfix/completed/fixed/archived` 等视为已关闭，其余视为 open；
  `Status:` 原始字符串保留在 `status`，布尔状态在 `isOpen`。
- `progress` 可来自 frontmatter `progress: 40`，或 `## 进度` / `## Progress` 节里的 `40%`。

写操作使用同目录临时文件 + 原子重命名，只改目标字段；拒绝 symlink、路径逃出工作区、非法控制字符、
危险 label 分隔符和超限正文。配置 `read_only: true` 或文件系统不可写时，`writable=false`，
写能力关闭且写调用返回只读错误；文件系统只读不阻止读取与详情。

## Issues 托管后端

`github-issues` / `gitlab-issues` / `gitee-issues` 只读写托管平台的 Issues，不浏览仓库文件、不做
远端 git 操作。列表读取按平台分页，一页 50 条；面板的 `snapshot` 初始只请求第 1 页，滚动到底时
带 `page` 请求下一页并在本地合并，返回的 `pagination` 为 `{ page, pageSize, hasMore }`。每页
额外并入同页序的未关闭 issue、`wayfinder:map` 与 `wayfinder:spec` 容器并去重，避免旧但未完成的
「可接」票或地图/规格被大量已完成票挤到后面，需求也能首屏显示。本地
Markdown 后端仍返回完整快照，由面板按 50 条做本地分页。

远端列表页（含状态/标签查询与 GitHub 原生子票）与单票详情（含评论）都以工作区隐藏目录下的
独立 JSON 文件为准，不驻留内存：列表页读取
`<workspace>/.deck-cache/hosted-issues/<provider>/<repo>/pages/`，详情读取同级 `details/`；
未命中才实时拉取并写回对应文件。手动刷新按钮在列表页覆盖当前查询页文件、在详情页覆盖该单票
文件，两者互不触发对方请求；写操作会清理当前仓库对应磁盘缓存。该缓存目录自带 `*` 的
`.gitignore`，页与详情的磁盘条目数分别受限；重启插件后仍可离线命中。

GitHub 原生 sub-issues 会作为 `Part of` 父子关系读取：当前页加载到地图/规格容器时，额外拉取其
原生子票并归入同一 effort，因此需求的「子票/已完成」计数和地图详情不再显示 0。GitHub Issue
Dependencies 的原生 `blocked_by` 也会读取（列表/详情响应带 `issue_dependencies_summary` 时按摘要
补拉阻塞项），与正文 `Blocked by` 合并去重；DSH Deck 只写原生依赖的票因此在 Agent 面板里同样
显示被阻塞，接口不可用或响应缺摘要时回退正文约定。GitLab /
Gitee 仍按正文约定（`Part of` / `Effort`）解析父子关系。远端单票详情只取该票及其
父引用、阻塞项与评论，在办表与写后路线不再依赖完整快照。仓库从配置 `issues_repo` 或当前工作区
`git remote`（优先 `origin`）推断；访问令牌
依次取配置里的 `github_token` / `gitlab_token` / `gitee_token`，再取环境变量 `GITHUB_TOKEN` /
`GH_TOKEN`、`GITLAB_TOKEN` / `GL_TOKEN`、`GITEE_TOKEN`。`issues_api_base` 可覆盖 API 根地址，
用于自建 GitLab/GitHub Enterprise 或代理；未配置时按 provider 与 remote 主机推导。
推断仓库时只用只读本机 git 命令，并对当前工作区及其祖先目录通过 `-c safe.directory=<path>`
临时放开所有权检查，不修改用户全局 git 配置；这样以 LocalSystem 等不同账户运行的 svcd 服务
也能读取用户拥有的仓库，不会因 `detected dubious ownership` 失败。

平台原生字段只承载：标题、标签、开/关状态、认领与评论。Deck 需要的结构与元数据统一写进正文顶部：

- `Effort: <slug>`：所属 effort；任务可据此归组。
- `Kind: map|spec`：地图/规格容器；也兼容识别 `wayfinder:map` / `wayfinder:spec` 标签。
- `Type: ...`、`Status: ...`：类型与更细的状态；issue 关闭时仍以平台关闭状态为准。
- `Part of: #<issue>`、`Blocked by: #<issue>, #<issue>`：父子与阻塞关系；正文约定为主，
  GitHub 同时读取原生 sub-issues 作为父子关系（原生子票优先于正文 `Part of`），并读取原生
  issue dependencies 的 `blocked_by` 与正文阻塞项合并。
- `## 进度` 与 `## 维护者原话`：与本地 Markdown 完全相同的进度和维护者原话区。

读取时没有 `Effort`/`Part of` 的 issue 归入 `inbox`（面板显示「未分组」）；`wayfinder:map` 或
`Kind: map` 的 issue 作为地图容器，`wayfinder:spec` 或 `Kind: spec` 的作为规格容器，不再作为
任务票出现在列表里。列表排序、筛选、阻塞解析、进度与评论继续复用统一领域模型。远端后端只
读取 issue，不读取 PR；Gitee 的字母数字编号保留为稳定 key，不强制转成数字。

写操作走平台 API（GitHub REST、GitLab REST、Gitee OpenAPI v5），正文修改继续复用
`markdown_write` 的顶部元数据、进度、原话与正文替换逻辑，因此本地与远端的正文约定保持一致。
`read_only: true` 时远端能力全部降级为只读；缺少 token 或无法推断仓库时在打开后端时给出明确错误。

## 面板 UI 与 Agent 接入

`package/payload/web/` 是 Deck 自己独立运行的面板页面（`index.html` / `deck-panel.js` /
`deck-panel.css` / `deck-panel-model.js` / `deck-markdown.js` / `plugin-ui.mjs`），不依赖 Agent 的 DOM 或内部状态：

- 通过自身 RPC（`ui.invoke`）调用本插件的 `snapshot` / `map_tickets` / `issue_detail` /
  `comment_add` / `init_tracker` / `work_route` / `preferences_get` /
  `preferences_set` / `list_backends` / `list_directories` / `pick_directory`，展示 efforts、
  地图/规格、任务列表、详情、标签、阻塞关系（阻塞方未完成时高亮，点击跳转）与评论。
  远端后端（`open.url` 存在）的任务行（包括已完成的地图/任务）与详情页都显示打开原票链接图标；
  详情页图标按钮同时带「打开原票」文字。远端后端的「查看地图详情」/「查看规格正文」也在面板内
  打开同样的详情页（正文 Markdown 与评论），复用 `issue_detail` 缓存并按详情页刷新；本地
  Markdown 仍保持打开工作区文件的行为。
- 面板头部只保留 logo、工具名称、标题后的常驻 pin 图标和新建需求/新建 Bug/刷新/关闭图标，不展示后端与位置文本；
  pin 状态与输入框上方胶囊面板显示状态一致（显示为开启、隐藏为关闭）：点击 pin 开启立即展示胶囊面板，关闭立即隐藏；
  关闭抽屉（获得输入框焦点/Esc/遮罩/抽屉右上角关闭 X/切换会话/打开文件到 tab）不影响 pin 与胶囊面板显示；
  输入框上方胶囊右侧关闭 X 隐藏面板并同步关闭 pin；当前任务入口使用地图定位图标；
  新建需求弹出“探索地图 / 实施地图”两张卡，分别新开会话并填入 `/wayfinder` 或
  `/grill-with-docs` 提示词；新建 Bug 直接新开会话并填入 `/wayfinder` 新建 BUG 单提示词
  （带 `bug`、`needs-triage` 标签要求与四项澄清提示），与 DSH 行为一致。头部固定不随内容
  滚动，整个面板高度锁定在视口内，只有主内容区滚动。
- 后端与 Tracker 位置设置移到设置视图（由胶囊条的「设置」/ `open` 动作的
  `view=environment` 打开，也可从面板内返回列表）。后端列表包含本地 Markdown 与
  GitHub/GitLab/Gitee Issues；Tracker 位置只对本地后端显示，远端后端在设置里显示当前
  `trackerRoot`（如 `github-issues:owner/repo`）。后端切换与位置选择继续保存在插件
  `data/preferences.json`，桌面版/Web 版共享，未选择时跟随插件配置。
- Tracker 位置优先调用 `pick_directory` 打开系统文件夹选择器（Windows 系统文件夹选择
  对话框 FolderBrowserDialog / macOS `choose folder` / Linux zenity 或 kdialog）；服务会话
  （Windows Session 0）或缺少桌面工具时自动回退到内置目录选择器（`list_directories`，列出
  服务端绝对目录、支持上一级/路径输入/当前项目工作区）。关联已有项目目录或 tracker 根目录
  （含尚无 tracker 的外部目录）后按当前项目根保存在插件 `data/preferences.json`，
  重载/切换会话/桌面版与 Web 版同步恢复，“使用当前工作区”清除；选择外部项目
  路径后打开/定位文件由 Agent 权限决定。
- 内容区不再保留 efforts 侧栏和地图摘要卡：顶部只显示筛选条件（全部/Open/已关闭/阻塞/可接/
  诊断，更新/创建/编号↓/标题排序，以及彩色 label 筛选），下面是统一的跨 effort 列表。
  本地 Markdown 新票号在每个 tracker 内全局递增（创建时跨该 tracker 下所有 effort 的 issues 目录取最大编号 +1）；历史数据已有的跨 effort 重号不做迁移；列表、详情、胶囊当前任务和注入提示词统一显示短 `#票号`（不再带 effort 前缀），跨 effort 归属由行内 effort 标签与元信息展示；若本地 Markdown 票面标题自带相同编号前缀（如 `14: …`、`02: …`，允许前导零），展示时去掉重复前缀；列表项包含所有任务票和地图/规格容器本身；一个 effort 同时有 `map.md` 与 `spec.md` 时两者
  各自作为容器项出现在列表和需求里（地图行 id 为 `effort:<slug>`，规格行 id 为
  `effort:<slug>:spec`），只有地图容器固定带 `wayfinder:map` 标签；规格容器只使用 `spec.md`
  自己的 labels（本地规格没有 labels 时不生成标签，行首类型显示「规格」），点击后进入该
  effort 对应容器详情与相关票（带返回按钮）。需求视图（`view=maps`）列出所有地图与
  规格容器，按最近活动时间（子票 `updatedAt`）倒序排列。
- 容器主操作按 DSH 三态显示：规格无实施票时为「拆票」、有实施票时为「执行」、全部关闭时为
  「完成」；地图无子票时为「检查」、有未关闭子票时为「执行」、全部关闭时为「完成」。容器行
  同时显示子票计数（规格显示「实施票 已关闭/总数」，地图显示「子票 已关闭/总数」）。容器
  `closed/done/resolved/completed/cancelled/wontfix/fixed/archived` 等状态不显示主操作。
  同一 effort 的规格为已关闭状态时，地图的有效状态跟随规格显示为已完成（需求列表与地图详情一致），
  即使 `map.md` 自身仍为 `active`；不写回 `map.md`，规格重开后地图恢复自身状态；无规格或规格未关闭时
  仍使用地图自身状态。
  列表每行的主操作、新会话与打开原票都在行内直接给出；被阻塞的任务不显示主操作，仍可新会话或
  打开原票。规格注入的提示词引用规范 key `#<effort>/spec`。
- 任务详情页的描述完整展开、不在卡片内部滚动（仅整页滚动）；顶部为「返回」，按进入路径返回上一页（列表/需求/地图或规格详情/上一个任务详情/设置），并恢复返回前列表的滚动位置；
  正文、阻塞跳转、动作按钮、评论列表与发送评论。详情顶部始终提供「打开原票」：本地按工作区解析为
  绝对路径交给 Agent 文件页，远端在浏览器打开 issue 的 `open.url`；未完成任务还提供按标签选择的
  主动作与「新会话」。
  已完成任务在列表和详情中显示绿色对勾，状态文案统一为“已完成”，状态 pill 不换行。
- 已完成 ticket 的详情正文任务清单仍按 Markdown 原文的 `- [ ] / - [x]` 显示，不按 ticket 状态强制全勾；`## 进度` 区按正文 Markdown 显示，逐项完成由 Agent/开发者写入 `- [x]`；面板不写回票面。
- 地图/规格详情卡只在标题区域展示标题、状态、标签、子票统计与进度，标题下方直接进入任务列表；
  正文与分段不内联展示，统一通过“查看地图详情”“查看规格正文”打开对应容器：本地在 Agent 文件页
  （tab）打开 map.md / spec.md，远端在浏览器打开容器的 issue URL；打开后由 Agent 面板宿主只关闭抽屉，
  不影响输入框上方胶囊面板与 pin；打开地图/定位地图按钮已移除。统计文案区分「本图 N 张
  子票」与「本规格 N 张实施票」。
- 提示词统一使用 DSH Deck 同款中文模板（`deck-prompts.js`）：任务详情“实施/新会话”按任务标签
  选择 DSH 的 `/implement`、`/triage`、`/wayfinder` 等完整模板；地图/规格容器使用 DSH 的
  mapExecute/mapInspect/complete 与 specExecute/specComplete/specSplit（地图与规格共存时按当前
  容器分别生成，不会把规格的 /to-tickets 混成地图提示词；规格提示词引用 `#<effort>/spec`）；
  沉淀、交接、新建需求、新建 Bug 也逐字复用 DSH 文案。
- 标签按类别着色：`bug` 红、`needs-triage` 黄、`ready-for-agent`/`wayfinder:task` 绿、
  `enhancement`/`feature` 青、`wayfinder:map` 紫、`wayfinder:grilling` 橙、`wayfinder:research` 蓝、
  `wayfinder:prototype` 橙，未知标签按稳定哈希取色；地图/任务列表与详情共用同一套颜色。
- 任务行与详情主按钮按 DSH `rowActionKind` 显示中文动作（诊断/修复/讨论/研究/原型/实施/执行/
  接手/补充）与 DSH 同款 tip；父票徽章按容器类型着色（map 紫、spec 蓝）。
  为避免去掉中文标签后动作信息丢失，任务行会在没有真实动作标签时补一个 DSH 同名的英文标签：
  无标签旧票补 `needs-triage`，只有未知标签的票补 `wayfinder:task`；已有真实动作标签的票不重复补。
  地图/规格详情里的任务列表同样显示父票徽章与补齐后的英文标签。列表筛选与摘要计数口径一致：
  可接/阻塞/诊断等筛选只列任务票，不把地图/规格容器算作任务。
- 任务详情不再展示打开/定位/开始/继续/标记完成按钮；未完成任务的主操作改为“实施”（把实施
  提示词填入当前 Agent 输入框）与“新会话”（通过面板消息桥 `newSession` 新建 Agent 会话后填入
  提示词）；已完成任务不显示这两个操作，但仍可打开原票。
- 地图/规格/任务正文与评论统一用 `deck-markdown.js` 做安全 Markdown 渲染（标题、列表、引用、
  表格、代码块、行内格式与白名单链接），代码块复制按钮可用；与 Agent 的 `agent-markdown.js`
  同一白名单实现，渲染结果再通过 `innerHTML` 写入，所有文本先转义、拒绝原始 HTML。
- 面板动作通过 Agent 面板消息桥协议 v1 发给宿主：`insertPrompt`（“实施/继续地图”等模板填入
  Agent 输入框，`send:false`）、`newSession`（新建会话并填入提示词）、`openFile`（在文件页
  打开后由宿主只关闭抽屉、不影响面板显示与 pin，不发送 `close`）、`revealPath`（都携带当前 tracker 工作区
  `workspace`，即使 tracker 关联在 Agent 会话工作区之外也能打开文件）、`notify`、`summary`、
  `pin`（`pinned` 切换胶囊面板显示状态）与 `close`（手动关闭抽屉）；
  响应 `init` / `theme` / `context` / `filter` / `view`，支持 `init.view` 与 `view` 消息切换
  `environment` / `maps` / `task` 视图；主题跟随 Agent，收到 `init` 后回复 `ready`。除经安全白名单
  渲染的 Markdown 外，所有文本用 `textContent` 写入，避免把任务内容当 HTML 执行。
- `summary` 把输入框上方胶囊条需要的摘要发给 Agent：统计整个快照的未完成可接/故障（`bug`）/诊断
  （无标签或 `needs-triage`）数量，并提供：
  - `entry`：当前会话在办表中按 `actionAt` 最新的一条任务，显示短 `#票号`；已完成（`state`
    为 closed/done 等）用灰色、未完成用蓝色，点击打开对应任务详情（`open` + `view=task`）；
    不同 effort 存在相同票号时按标题匹配所属票，避免把刚开始的同号任务误判成已完成；点击任务行/详情主操作向当前会话注入提示词时会先自动上报 `issue_report`，胶囊条立即显示该票，注入的提示词也提醒 Agent 开工先调用 `deck_issue_report`；
  - `maps`：需求，点击打开需求视图（含地图与规格容器）、按最近活动时间倒序（`open` + `view=maps`）；
  - `takeable`/`bug`/`triage`：打开面板并应用对应筛选；
  - `fixate`/`handoff`：把提示词填入 Agent 输入框；
  - `environment`：打开设置视图（`open` + `view=environment`），修改后端与 Tracker 位置。快照读取失败（如工作区不可读）时胶囊仍只发送这一个入口，面板也允许在无快照状态进入设置并切换后端/Tracker 位置后重试，避免错误状态把恢复入口一起藏掉。
  Agent 在主面板与隐藏摘要 iframe 两处都接收摘要，所以面板未打开时胶囊也能显示实时数量。用户发送的提示词由 Agent 以 `userPrompt` 转发给面板；Deck 识别 `/implement #3`、`/triage #3`、`/wayfinder #3` 等开头的票号后立即上报到当前会话工作路线并刷新胶囊，不需要等模型调用 deck 写工具。
- 从胶囊摘要进入“可接/故障/诊断”筛选时，面板切到统一列表，筛选与列表都按整个快照计算，
  数量与列表一致；诊断筛选显示所有未完成且无标签或带 `needs-triage` 的任务。每个任务行显示
  它自己的全部 label 标签（如 bug / needs-triage / ready-for-agent），颜色与地图标签一致；
  不再用 effort 名称冒充标签。任务行还会显示父票编号（优先匹配 `partOf` 指向的任务，其次
  匹配所属 effort 的 map；无编号的本地 map 以 effort slug 作为编号），悬停 `title` 显示父票标题。
- 面板刷新改为事件驱动，不再有固定间隔的 `revision` 轮询：Agent 插件在当前会话的写工具
  `tool_call_completed` 成功后经现有面板 postMessage 桥发 `refresh`（本地
  `deck_*`/`write_file`/`edit_file`/`exec`/`host_tools_call`），Deck 面板消抖后直接重读
  `snapshot`；隐藏摘要 iframe 同样收到 `refresh`，胶囊立即更新。窗口获得焦点、页面重新可见与
  写工具事件刷新复用远端缓存；只有手动刷新按钮会带 `refresh: true`，并按当前页面选择接口：
  列表页同步列表快照，详情页同步单票详情，互不触发对方请求。因此不需要轮询，也不会在没有事件
  时每 5 秒打一次远端 API。远端平台上其他人直接修改 issue 不会产生本地事件，点抽屉刷新按钮
  即可同步；`revision` 能力已随轮询一起移除。
- 所有任务列表（跨 effort 统一列表、需求、地图/规格详情里的任务列表）默认只渲染 50 条；
  滚动到主内容区底部时按 50 条续载，远端下一页异步返回后按当前滚动位置恢复（加载期间往上滚
  不会被拉回发起时的底部），底部提示「已显示 N / 总数 条」或「已显示全部」。
  切换筛选/排序/标签、进入/返回地图或视图时重置为 50 条。
- 响应式布局在窄屏（≤900px）把 efforts 变成横向滚动条、任务与详情单列；只读后端
  （`writable=false` 或 `capabilities.write=false`）不显示状态更新/评论表单并标记“只读”。
- Agent 工具使用 `deck_*` 名字：Deck 能力名投影为 `deck.context` / `deck.issue_list` 等 canonical 名，
  Agent 默认把 `deck_context`、`deck_issue_list`、`deck_issue_get`、`deck_issue_create`、
  `deck_issue_patch`、`deck_issue_report`、`deck_map_snapshot`、`deck_map_link`、
  `deck_map_plan_create`、`deck_work_route`、`deck_probe` 作为常驻宿主工具直接暴露；调用时
  Agent 自动注入当前 `workspace`/`sessionId`，Deck 再按该工作区偏好选择 tracker 位置与后端。
  `deck_context` 的 `howto` 对本地 Markdown 后端附带建票契约（目录布局、规范引用、kind/parentKey、
  `part_of` 归一化、不要手写票文件、关规格约束）；`deck_issue_create` 把 `part_of` 写成规范父票引用
  并在写后读回校验，不一致时返回 `partial` 明确告警；`deck_issue_get` 返回 `parentKey`，规格详情
  也返回实施票 `children`；`deck_issue_patch` 关闭规格时要求已有实施票、全部实施票已关闭，并在
  同一次调用里带 `comment` 写入收口评论，否则拒绝关闭。11 个常驻 Agent 工具的 schema 描述已精简：
  顶层说明去掉重复枚举/平台字段映射与展示细节，并移除 `workspace`/`trackerRoot`/`backend`/
  `sessionId` 四条重复参数说明；按核心估算从 3,799 tokens 降到 2,738 tokens（-1,061，约 27.9%），
  全部参数名、类型、范围与嵌套约束及运行行为不变，由 `tests/resident_agent_tool_schema.rs` 锁定。
- 当前工作区没有 effort 时显示“创建需求”入口，点击后复用新建需求选择（探索地图/实施地图），
  选择后把对应技能提示词填入当前会话输入框（不新开会话）并关闭抽屉；技能在需要时创建 `map.md` 或 `spec.md`
  与后续票据，需求文件写入后 Deck 刷新快照并展示，不再预先生成 map/spec 双骨架。
  面板头部“新建需求”入口保持新开会话的原有行为；`init_tracker` 仍作为 CLI/工具能力保留。
- 面板上下文里的 `workspace` 是当前 Agent 会话所属项目的工作区（不是 Agent 工作区根目录），
  因此 tracker 文件与打开/定位路径都落在当前项目里。面板始终显式传 `workspace` 与
  `trackerRoot`（不读取 Deck 配置里的位置）；`backend` 在面板未切换时跟随插件配置，切换后按
  工作区记在插件 `data/preferences.json`；打开/定位文件与“开始/继续”提示词里的
  路径都按工作区解析为绝对路径。
- 空状态不重复：后端仍为 CLI/工具调用保留“未找到 tracker 目录”warning，面板过滤该条。
- `package/payload/web/agent-extensions.json` 声明 `board` panel 扩展：
  `permissions: [context.read, composer.insert, file.open, file.reveal]`，`placement: composer`（输入框上方工具条），
  `entry: index.html`；manifest 通过固定指针 `agentExtensions` 暴露给宿主，Agent 只负责
  发现/启停与提供 iframe 宿主，不出现 deck 专属能力或重复配置表单。
- Deck 的配置（backend/workspace/tracker_root/read_only 与 Issues 仓库/token）仍归本插件的
  `config/config.json` 与 `config.schema.json`，作为 CLI/工具调用的回退；面板内的位置/后端选择
  保存在本插件的 `data/preferences.json`（跨客户端同步），不写入 Agent `extensions.json` 或 Deck 配置。

`deck-panel-model.js` 的纯逻辑（分组/KPI、筛选排序、阻塞解析、提示词模板、位置/后端
存储、摘要与只读判断）与 `deck-markdown.js` 的安全渲染可在 Node 下直接测试；
`tests/ui-dom.test.mjs` 用 headless 浏览器 + 桩 `plugin-ui.mjs` 验证面板渲染、主题切换、
详情/评论的 Markdown 渲染、筛选、地图/规格三态主操作、列表行内动作（主操作/新会话/打开原票）、
打开/定位文件（打开文件不发送关闭消息）、提示词注入、状态更新通知、系统/内置目录选择器、后端切换、位置恢复与关闭消息。

## 配置

`package/config/config.json`：

```json
{
  "backend": "local-markdown",
  "workspace": "",
  "tracker_root": "",
  "read_only": false,
  "issues_repo": "",
  "issues_api_base": "",
  "github_token": "",
  "gitlab_token": "",
  "gitee_token": ""
}
```

- `backend`：`local-markdown`（默认）、`github-issues`、`gitlab-issues`、`gitee-issues`，
  或注册到 `BackendRegistry` 的适配器 id；未知 id 会报出可用后端列表。面板未在
  头部切换后端时跟随这里的值，切换后按当前 Agent 工作区保存在插件 `data/preferences.json`
  （桌面版/Web 版共享）。
- `workspace`：CLI/工具调用的默认工作区；面板不使用，面板始终显式传当前项目工作区（票据 worktree 归并到主项目根）或用户上次关联的位置。
- `tracker_root`：本地后端的默认 tracker 根目录；面板显式传 `trackerRoot`（空串表示强制自动探测），不读取这里的值。
- `read_only`：强制只读模式；远端后端降级为只读能力，写调用返回只读错误。
- `issues_repo`：远端后端仓库（`owner/repo` 或多级 GitLab 路径）；空时从当前工作区 git remote 推断。
- `issues_api_base`：远端 API 根地址覆盖；空时按 provider 与 remote 主机推导。
- `github_token` / `gitlab_token` / `gitee_token`：`secret` 字段；留空时读对应环境变量
  （`GITHUB_TOKEN`/`GH_TOKEN`、`GITLAB_TOKEN`/`GL_TOKEN`、`GITEE_TOKEN`）。日志、错误信息与
  `--check-config` 摘要都不会输出 token 值。

所有字段在 `package/config.schema.json` 中有表单定义，保存前由 `--check-config` 校验。
运行中的服务优先读取宿主提供的 `SVCD_CONFIG`，没有时回退读取 `<插件目录>/config`
（安装时从模板复制的活动副本），因此直接修改配置里的 token 与 Issues 字段即可生效。

## 领域模型与适配器接缝

`TrackerBackend`（`src/backend.rs`）定义统一的 `snapshot/issue_detail/map_tickets/issue_comments`
与写方法，领域结构在 `src/domain.rs`，能力层在 `src/main.rs`。首批适配器：

- `local-markdown`：Markdown 扫描、解析、阻塞解析与原子写；
- `github-issues` / `gitlab-issues` / `gitee-issues`：共用 `hosted_issues` 的领域映射、统一
  标签 + 正文约定与 REST 适配，平台差异收敛在 `hosted_issues/provider.rs`。

新增其他托管平台适配器只需实现 `TrackerBackend` 并注册到 `BackendRegistry`；Agent 工具的
写路径已全部经 `TrackerBackend`（`issue_create` / `issue_update` / `issue_patch` /
`create_document` / `update_document` / `comment_add`），不再由工具层直接改文件，因此新增后端
不需要改领域模型、`main.rs` 的能力分发或前端协议。

## 构建与测试

```bash
cargo fmt --check && cargo test
node tests/markdown.test.mjs
node tests/model.test.mjs
node tests/ui-dom.test.mjs
plugin-tools build --platform x86_64-pc-windows-msvc
plugin-tools check dist/deck-0.2.36-x86_64-pc-windows-msvc.spk
```

测试覆盖：frontmatter 与顶部元数据、标题/正文/评论/进度解析、阻塞解析与边、显式 tracker 目录声明、
原子创建/更新/评论写、只读降级与能力开关、路径逃逸拒绝、大量非法输入、git safe.directory 覆盖、
后端注册优先级，以及远端 Issues 约定解析、GitHub/GitLab/Gitee 请求格式、Agent 工具
经托管后端的建票/挂边/改票往返；Markdown 渲染测试覆盖标题/列表/表格/代码高亮/XSS 过滤；面板逻辑与
headless 浏览器回归覆盖渲染、主题/上下文同步、地图/详情/评论 Markdown、已完成对勾、打开/定位、
开始/继续提示词注入、阻塞跳转、状态更新通知、系统/内置目录选择、事件刷新、远端 issue URL 打开与
关闭消息；全部使用临时夹具/桩，不依赖网络。
