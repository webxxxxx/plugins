# 插件仓库

一个承载插件源码、语言模板与发布产物的单一仓库：源码与产物同源，产物只由流水线产生，从不手写。

## Language

**插件仓库**:
存放插件源码、模板与发布产物的单一仓库；任何进入 catalog 的包都必须由这里的流水线构建。
_Avoid_: 市场、应用商店、插件中心

**模板（Template）**:
`templates/<lang>/` 下一个可被 CI 直接构建的最小插件骨架；它的可用性由构建证明，不由文档声明。
_Avoid_: 脚手架、样例（样例是 `plugins/` 下的真实插件）

**源清单（Source manifest）**:
插件目录里由人写的 `manifest.json`，不含 `files[]`；`files[]` 只能由打包器计算。
_Avoid_: 插件配置、plugin.json

**插件 id（Plugin id）**:
源清单里的 `id`，插件的唯一身份：ASCII、`[a-z0-9][a-z0-9_-]{0,63}`，不能是 `svc`；源清单不写时
打包器取项目目录名。安装目录、日志文件名、MCP 工具名前缀（`<id>.<能力>`）、`/plugin-ui/<id>/`、
产物文件名都用它。
_Avoid_: 插件名、包名（那是显示名或文件名）

**显示名（Display name）**:
源清单里的 `name`，只给人看：任意 UTF-8，可中文，缺省等于 `id`。命令与 API 只认 `id`，
不按显示名解析。
_Avoid_: 插件名（有歧义）

**输出契约（outputSchema）**:
能力上可选的 `outputSchema`，声明该能力结果的结构；只投影进 MCP `tools/list`，运行期不校验
（不写 = 未声明，`{}` = 任意）。
_Avoid_: 返回值校验、结果 schema

**包图标（icons）**:
源清单里可选的 `icons: {png?, ico?, icns?}`，值必须是包内文件；构建校验存在与非空，验包再校验
魔数与大小，不做转格式或转尺寸。
_Avoid_: 图标资源、logo

**协议通道（Protocol channel）**:
宿主和插件之间传协议帧的 stdio 管道；wire 上是协议 1 或协议 3。服务型 Rust SDK 在 `serve` 启动时把它复制为私有、不可继承的句柄，把公共 stdin/stdout 改为惰性流（stdin 空设备、stdout 指向 stderr），所以子进程和业务打印不会污染协议；`oneshot`/能力 hook 使用 stdin 参数、stdout 结果的独立契约。
_Avoid_: 把公共 stdout 当协议通道、子进程可继承的协议管道

**协议 3（Protocol 3）**:
宿主与插件之间的一种传输：`u32 payload_len | u32 stream_id | payload` 帧；stream 0 承载 JSON-RPC
（能力调用、通知、ping），stream ≥ 1 是不透明字节，配给 `/raw` 的 WebSocket 订阅者。一条管道
同时跑调用、推送与 raw，替代"要么 JSON 要么 raw"的互斥模式。
_Avoid_: 二进制协议、raw 协议（协议 3 不止 raw）

**stream 0**:
协议 3 里承载 JSON-RPC 的那条流，语义与协议 1 的换行 JSON 相同；单帧上限 1 MiB（宿主 `CALL_FRAME_MAX`）。
_Avoid_: 控制流、主通道

**raw 流（Raw stream）**:
协议 3 里 stream ≥ 1 的通道：插件按 stream 写不透明字节，宿主转给该 stream 的 `/raw` 订阅者。
关流对插件可见：宿主在订阅者离开或插件往死流写数据时发控制流 close（SDK 回调 `raw_closed`），插件也可用 `Streams::close` 主动关流；本地 close 后该流拒后续帧，往死流写的帧由宿主回 close，不再静默丢弃。
_Avoid_: 二进制通道、WebSocket 直连

**控制流（control stream）**:
协议 3 里 stream `0xFFFF_FFFF`（数据流是 `1 ..= 0xFFFF_FFFE`）。payload 是一个 ≤128 字节的
JSON 对象，目前只有 `{"op":"close","stream":N}`，双向、幂等：宿主在订阅者离开（或插件往死流
写数据）时发 close，插件用 `Streams::close` 发 close 让宿主把该 WebSocket 干净关闭（1000）。
非法控制帧被忽略并计数，不占 stream 表、不计入 raw 数据字节。
_Avoid_: 关流通知、svcd.stream.*（那是没落地的早期设想）

**发布钥（Release key）**:
仓库 CI 独占的 Ed25519 私钥，是打进 catalog 的唯一签发者；贡献者的自签钥只用于本地自测。
_Avoid_: 签名证书、管理员密钥

**catalog（索引）**:
描述"有哪些插件、哪个版本、支持哪个平台"的静态 JSON 树，是商城与管理器共同的唯一数据源。
_Avoid_: 注册表、插件表、marketplace API

**分类（category）**:
源清单里作者声明的单个小写 slug，只用于商城与编辑器的分组/筛选（宿主侧决定见 plugin-manager 的 ADR-0048）。`docs/plugins.json` 的行从源清单抄这个字段；没声明或值不合法时目录不写它，消费方按 `other` 处理。`builtin` 保留给宿主内置能力。
_Avoid_: 类型（kind 是载体）、标签（tags 未定）

**平台（platform）**:
源清单里的目标三元组，必须与宿主编译期三元组精确相等；一个包只服务一个平台。
_Avoid_: 架构（arch 只是三元组的首段）、系统

**门禁（Gate）**:
一个 PR 从"能构建"变成"可发布"必须通过的检查集合；签名发生在门禁之后，所以门禁就是信任边界。
_Avoid_: CI、流水线

**期（Phase）**:
一次交付范围的封口；一期只覆盖三个平台与双仓库的最小改动。
_Avoid_: 版本、里程碑

**应用工程（App project）**:
WebXUI 导出、按本仓插件目录布局组织的工程（`.plugin.json`、`build.json`/`build.sh`、`package/`，含静态 UI 产物、flow 定义、依赖组件 `.spk` 或引用锁）；由 `plugin-tools build` → 宿主 `plugin bundle` 打成复合应用包。导出时页面里的能力/flow 地址与 flow bindings 已改写成应用命名空间，工程不依赖宿主另装同名插件。见 ADR-0008。
_Avoid_: 项目（那是 WebXUI 的编辑单元）、应用包（包是 `.spk` 产物）

**需求（Requirement）**:
工作台里一条原始用户输入的需求记录，是多需求项目的交付单位；有自己的身份、状态、阻塞依赖和完成记录。需求不是 deck issue，map/spec 是它关联的 deck effort 里的内容。需求完成以该 effort 的 deck spec 容器关闭为准，不由 G3/G4 自动推导。
_Avoid_: 需求票、deck 需求（deck 的“需求”列表是 map/spec 容器视图）、用户故事

**需求 effort**:
一条需求专属的 deck effort，包含该需求的 map.md、spec.md 与 issues/；在需求点击“实施”时创建，未实施需求没有占位 effort。一个项目的多个需求各有独立 effort。
_Avoid_: 项目 effort、共享 spec

**需求阻塞（Blocked requirement）**:
需求记录上的 `blocked_by` 依赖：指向同项目其他需求；所有 blocker 需求完成后才解除；保存时拒绝循环依赖；satisfy 以 blocker 的 spec 容器关闭为准，与 deck/matt ticket 阻塞的“全部 blocker closed 才 unblocked”语义一致。
_Avoid_: 手工阻塞状态、项目阻塞

**完成核对（Completion check）**:
`dev_check` 之后由 flow 触发的核对节点/agent；读 spec、ticket 与实现证据。通过才关闭 spec（需求随之完成）；有缺口则生成新的 spec-ticket 或 bug 并回到开发；spec 未关闭且没有新票时需人工处理。deck 面板的“完成”按钮是同一核对语义的 deck 原生入口，不是一键置完成。
_Avoid_: 自动完成、G3、需求验收（验收是核对动作的一部分）

**未归属开发 effort**:
项目级 deck effort，用于没有关联需求/规格的手动 ticket 或 bug；进入开发 tab 的聚合列表，但不阻塞任何需求完成。
_Avoid_: 公共需求、垃圾桶

**票据 worktree（Ticket worktree）**:
每张开发实施票独占的 git 工作树与分支，承载该票的代码改动；与主工作区分开，完成后的集成由工作台负责；worktree 只承载代码与项目文件，不承载 deck 票据状态。
_Avoid_: 并行目录、每票 clone

**集成（Integration）**:
把一张票 worktree 的提交合入主分支、在配置了远端时推送、并清理该 worktree 与本地分支的动作；只推送票据分支不算集成。关票（deck 状态）发生在集成流程中，但关票本身不是集成。
_Avoid_: 合并分支、关票

**缺陷票（Bug）**:
deck 的普通 issue（kind=bug），不是 map/spec 容器，也不是 spec-ticket；在开发 tab 与实施票合并展示、筛选用类型区分，可手动新增。带 `needs-triage` 的缺陷票不能直接实施，必须先经缺陷分诊；不带该标签的缺陷票按普通 ready 票实施。新增走 deck 的 issue_create(kind=bug)，deck 面板与开发 tab 读同一份 deck snapshot，是同一张票的两个入口，不存独立副本也不做同步任务。缺陷放在某个需求 effort 时会阻塞该需求 spec 关闭；放在未归属 effort 时不阻塞需求。
_Avoid_: 故障需求、需求 bug、workbench bug 表

**缺陷分诊（Bug triage）**:
实施带 `needs-triage` 的缺陷票前的只读预检：工作台创建 `stage=triage` 的后台 Agent 会话（项目主工作区，不建开发 worktree、不把票据置为 doing、不占开发车道），确认复现、影响、验收判据与依赖。信息不足时 Agent 用 `question` 进入工作台待办；信息足够时通过 Deck 标签移除 `needs-triage`、添加 `ready-for-agent` 并写分诊评论，后台 follow-up 任务再自动转入实施。分诊阶段不参与项目问题自动审批。
_Avoid_: 缺陷修复、直接实施 bug

**WorkUnit（工作单元）**:
flow 中持久化的逻辑工作单元，构成 WorkUnit 树：一次 flow run 是根 WorkUnit，run 的节点或子流程对应子 WorkUnit。WorkUnit 创建时固定 Revision，状态只由 flow 修改。
_Avoid_: execution、job、把 `kind: task` 节点直接当成本词条所指的 WorkUnit

**Attempt（尝试）**:
Worker 对 WorkUnit 的一次有界执行：领取后持租约与 fencing，结束为 `completed` / `needs_input` / `failed` / `cancelled`。等待 Request 时 Attempt 已结束并释放 Worker；用户回答后由新的 Attempt 继续同一 WorkUnit。Agent 的一次 turn 是一次 Attempt。
_Avoid_: 重试次数、执行记录、把 Agent session 当 Attempt

**Worker（执行 worker）**:
从 flow 领取 Attempt、执行 WorkUnit 的工作、上报结构化结果的执行者；Agent worker 执行 Agent turn，WebXUI 提供领域动作 worker。Worker 不拥有 WorkUnit 状态。
_Avoid_: worker 释放、后台任务、进程释放/唤起钩子

**领域动作（Domain action）**:
WebXUI worker 通过 `flow.worker.*` 执行并上报的领域能力单元（首期为 worktree 准备/集成、验证、构建、发布、票据投影等）。领域动作只读写 WebXUI 领域数据并返回结构化结果；Attempt、租约、取消与恢复仍由 flow 拥有。
_Avoid_: 工作流任务、后台 job（那是 flow/旧路径的概念）

**Request（等待请求）**:
flow 中持久化的单个等待项；WorkUnit 等待人工输入时创建 RequestGroup，组内包含一个或多个 Request，kind 包括 `question`、`approval`、`gate`、`recovery`。Request 带稳定 id、schema、状态与回答；pending Request 是流程待办的唯一事实源。
_Avoid_: wait_id、WebXUI Decision、Agent pending interaction、待办记录

**RequestGroup（请求组）**:
一次原子提交对应的一组 Request；组内一次校验、一次提交、一起解决。WorkUnit 等待整组完成，提交后 flow 恢复其执行。
_Avoid_: 待办列表、表单副本

**托管 Agent 会话（Managed Agent session）**:
由某个 Agent WorkUnit 独占、只用于该 WorkUnit 的后台 Agent 会话；跨该 WorkUnit 的多个 Attempt 复用，从不切换用户的 active 会话，终态后保留 transcript 供审计。
_Avoid_: 当前会话、用户聊天会话

**流程定义版本（Flow revision）**:
flow 注册表中一套不可变工作流定义的 revision；WorkUnit 在建立时固定 revision，之后定义的变化只影响新 WorkUnit。
_Avoid_: flow version（作者版本）、修改运行中的流程

**Prompt 资源（Prompt asset）**:
插件 SPK 内 `payload/prompts/<name>.md` 形式的只读 prompt 文件，按插件 id 与 prompt 文件名引用；内容随插件版本发布，WorkUnit 创建时固定插件版本与 prompt hash。
_Avoid_: flow 内联提示词、prompt 管理服务

**Prompt 固定（Prompt pin）**:
WorkUnit 创建时解析 prompt 得到的 `{plugin, name, version, sha256}` 引用，以及 Agent 插件 data 目录 `prompts/<plugin>/<name>/<version>/<sha256>.md` 的内容寻址快照。后续 Attempt 优先从快照解析，升级插件不改变旧 WorkUnit；快照与当前 SPK 都缺失、版本不符或哈希不符时明确失败，不回退到当前文件。
_Avoid_: prompt 热更新、静默回退当前 prompt、prompt 缓存

**手动发布（Manual publish）**:
不依赖 G4 的发布入口，打包当前工作区快照并写入 releases 记录；未完成 ticket 只警告不阻止，记录当时已完成的 ticket 列表，不做按 ticket 隔离打包。
_Avoid_: 强制发布、G4 发布

**附件（Attachment）**:
挂在需求记录或 deck issue（尤其是 bug）上的图片/文件；文件保存在工作区附件区，元数据随所属对象读取；系统通过宿主 blob 提供预览/下载，不把大图编码进 JSON 帧。bug 附件随 deck issue 身份同步，不建独立 bug 附件副本。
_Avoid_: 文件块、图片 base64、独立 bug 附件表

**UI Pack（Svelte 组件包）**:
以 `webxui.ui-pack/1` manifest 声明的已安装组件包，包内每个组件目录是标准 Svelte 5 组件 + schema v1 `component.json` + 可选 assets；索引由插件 `ui_packs` 提供，选定组件经 `ui_pack_install` 装进项目 `webxui/components/<Name>/`，构建交给项目 Vite。旧 A2UI `webxui-ui-pack/1|2` 不兼容，索引中标记 rejected 并提示重建。
_Avoid_: A2UI UI Pack、QuickJS pack 编译

**标准 spk 工程（Standard spk project）**:
简单与复杂项目共用的标准插件工程：`package/` 打包根；前端由所选前端模板提供（默认 Svelte，前端工程根为 `webxui/`，Vite + Svelte 5，按项目现有 CSS 与内置组件样式，不依赖 Tailwind）；后端由所选后端模板提供（默认 Rust，另有 C、PowerShell 后端；入口分别为 `src/main.rs`、`src/main.c`、`src/main.ps1`）；`build.json`/`build.sh` 等构建文件也来自对应后端模板。简单项目只跳过 workbench/需求/git 流程，不另造前端或构建模型；复杂项目可标记 headless（无前端工程、无 UI，打包移除 web payload），或标记自带 UI（self_hosted_ui，保留项目自带的 payload/WebASM UI 与 manifest `ui`，跳过 Svelte 原型/G2）。两种标记互斥。本地标准包发布直接把项目根交给 `template.build`，不再导出 AOT 工程。区别于本仓库早先定义的“应用工程”（见 ADR-0008/ADR-0068/ADR-0165）。
_Avoid_: front 工程、导出工程

**自带 UI（Self-hosted UI）**:
复杂项目的 `self_hosted_ui=true` 形态：项目自带 WebASM/payload 等 UI 入口（通常在 `package/payload/web` 与 `package/manifest.json` 的 `ui`），WebXUI 跳过 Svelte 原型与 G2，打包不运行 Svelte 前端构建、保留自带 UI 树；标准构建脚本使用构建前已有的 UI 快照恢复，构建期生成 UI 时由项目自定义 `build.sh` 产出。与无页面应用（headless）互斥。
_Avoid_: 把 headless 当作“自带 payload UI”的替代开关

**前端工程根（Frontend project root）**:
所选前端模板的前端工程根（Svelte 默认 `webxui/`），是标准 spk 工程的前端事实源。Svelte 模板是 Vite + Svelte 5 工程：`pages/*.svelte`、`components/*.svelte`、`lib/`、`tests/`、`package.json`、`vite.config.ts` 等，使用项目现有 CSS/组件样式，不依赖 Tailwind。Node 只用于构建/预览，运行时不需要 Node；不再使用 A2UI/AOT。headless 项目没有前端工程根。
_Avoid_: front、前端 dist、无 Node 前端

**页面源（Page source）**:
`webxui/pages/*.svelte` 中的标准 Svelte 5 页面源码，是 AI 与编辑器的唯一持久化事实源；页面文档（PageDoc）只是编辑器内存中的派生投影，不落盘为第二份 JSON。
_Avoid_: 页面 JSON、current.json（旧 A2UI 页面源）

**编辑器锚点（Editor anchor）**:
页面/组件节点上的稳定 `data-wx-id`，用于编辑器选中、边框、拖拽和测试定位；由编辑器分配，可在编辑器内显式重命名，但已有值不能被 AI/代码直接修改或删除（校验报错）。
_Avoid_: 节点 id（未限定来源）、页面 JSON 里的组件 id

**原型确认页（Confirmed prototype page）**:
G2 时写入 `.workbench/prototype-confirmation.json` 的页面源码 hash 与截图基线；是开发基线且只读保留。开发票修改页面后源码 hash 不再匹配就显示为 draft，不覆盖确认快照、不强制重走 G2。
_Avoid_: 原型草稿、已确认快照（指工件）

**项目内自定义组件（Project-local component）**:
放在 `<workspace>/webxui/components/*.svelte` 的标准 Svelte 5 组件，带 `component.json` 元数据（props/slots/events/默认值）供编辑器和 AI 使用；不需要先安装到全局，不作为 A2UI 组件包。
_Avoid_: 导入组件、A2UI 组件包

**后端状态能力（Backend state capability）**:
标准 spk 工程后端 SDK 自带的 `state` 能力（Rust/C/PowerShell runtime 语义一致）：把 JSON 状态原子写入插件 data 目录，提供 load/save/delete/get/set/patch；只负责持久化，业务规则仍由应用后端能力实现。Svelte 页面通过模块化宿主 SDK 的 capability 调用访问；不使用宿主 `file` 能力替代它。
_Avoid_: 前端 store、localStorage 状态、functionCall 状态

**临时 UI 状态（Transient UI state）**:
只存在于当前浏览器会话的前端状态（菜单开关、确认态、输入草稿等），用标准 Svelte runes 与 sessionStorage 管理（不使用 `writable` store）；不保存任务等业务数据，不作为业务持久化来源。
_Avoid_: UiStore、前端全局 store、状态桥

**spill 缓存（Spill cache）**:
会话 `context_dir/spill/` 下的模型可读临时缓存文件；超过 `spill_max_total_bytes`/`spill_max_files` 时按最旧优先清理（当前写入中的文件除外），不保护任何引用；超过 `spill_max_file_bytes` 时只截断缓存文件并标注，持久原文仍完整保存。缓存被回收后，读路径会回退读取同名持久原文。
_Avoid_: 唯一原文存储、引用保护、pin

**工具原文持久存储（Spill originals）**:
与会话 spill 缓存同级的 `context_dir/spill-originals/` 目录；每次写 spill 时由 `SpillStore` 同时写入完整脱敏原文（不受缓存单文件截断与容量清理影响），生命周期与会话一致，删除会话时一并清理，`/clear` 与重启不删除。读路径在缓存缺失时透明回退到这里；两者都缺失时返回专门的“spill 文件缺失或已回收（持久原文不可用）”错误。
_Avoid_: 归档复制全文、spill 缺口、软上限
