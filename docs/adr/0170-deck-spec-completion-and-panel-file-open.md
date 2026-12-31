# ADR-0170：Deck 面板的地图完成态派生与已清理工作树中的文件打开

- 状态：Accepted（2026-12-31）
- 相关：ADR-0028（工作台以 deck spec 关闭为需求完成）、ADR-0136（deck tracker 在开发 worktree 中归并到主项目根）
- 关联代码：`plugins/agent/src/plugin/files.rs`、`plugins/agent/package/payload/web/agent-panel-bridge.js`、`plugins/agent/package/payload/web/agent-panel-host.js`、`plugins/deck/package/payload/web/{deck-panel-model.js,deck-panel.js}`、相关 README 与测试

## 背景与用户报告

用户在 Agent 的 `test` 项目 deck 面板中报告两个问题：

1. 同一个需求的 `spec` 已经完成，但地图仍显示 `active`。
2. ticket 详情页的「打开原票」以及地图/规格详情的「查看地图详情」「查看规格正文」都报错（用户口语称后者为「打开地图」「打开规格」）。

## 当前事实（2026-12-31 真实宿主核对）

### 1. 文件打开失败

- Agent 插件当前活动会话是 `session-1798586296811766405`，其会话工作区为 `\\?\D:\test\.worktrees\todo-req-0001-5`。该 ticket 工作树已被清理，目录不存在。
- Agent 的 deck panel host 将面板的 `workspace` 归一化为项目根 `D:\test`（ADR-0136）；deck 面板点击打开文件时调用 `openFile`，发送绝对路径 `D:/test/.scratch/todo-req-0001/...` 与 `workspace: "D:/test"`。
- Agent 的 `file_blob` / `reveal_path` 最终进入 `AgentPlugin::resolve_file_path`（`plugins/agent/src/plugin/files.rs`）。该函数先 `canonicalize(session_workspace)`，再解析显式 `workspace` 覆盖；因此即使 `workspace` 是有效且已登记的项目根，只要会话工作树已删除就会先返回「当前项目工作区不存在 …」。
- 真实宿主复现：以该会话调用 `agent.file_blob` 并传 `path=D:/test/.scratch/todo-req-0001/map.md`、`workspace=D:/test`，返回 `capability_failed`，消息为「当前项目工作区不存在 \\?\D:\test\.worktrees\todo-req-0001-5：系统找不到指定的文件。 (os error 2)」；换用工作区存在的会话 `session-1798654854084221628` 调用相同参数返回 `$blob` 成功；不传 `session_id` 时会回退到上述活动会话，也失败。
- 三个打开入口（任务详情的「打开原票」、地图详情「查看地图详情」、规格详情「查看规格正文」）都走同一个 `openFile` → Agent `file_blob` 链路，因此同时报错。

### 2. 地图仍为 active

- `D:\test\.scratch\todo-req-0001\map.md` 的 frontmatter 为 `status: active`，最后修改时间为 2026-12-30 04:45；同 effort 的 `spec.md` 为 `status: closed`，最后修改时间为 2026-12-30 07:25；`issues/01-state.md` 到 `07-state.md` 共 7 张票全部 `status: closed`。
- `plugins/deck/package/payload/web/deck-panel-model.js` 的 `unifiedListItems` 直接用 `container.status` 构造容器行；地图详情对本地后端取 `map_tickets`，对远端从 `mapViewFromSnapshot` 取快照中的 `map` 文档，因此地图状态始终来自 `map.md` 自身。
- DSH deck（`dsh-mattpocock-skills-deck`）把地图和规格当作独立容器，关闭规格不会自动修改 `map.md`；其 spec 关闭守卫只校验实施票全关与收尾评论，没有地图状态联动。因此本次修复不能依赖写入侧自动改 `map.md`。
- ADR-0028 已约定「需求 `已完成` 以该需求的 deck spec 容器关闭为准；map 关闭不改变需求完成状态」，验收事实是 spec 已关闭、需求已完成，但 deck 面板仍把同 effort 的地图展示为 `active`。

## 决策

### 1. Agent 文件解析不再要求已消失的会话工作树存在

- 在 `resolve_file_path` 中，先解析 `workspace` 覆盖（若提供）：校验绝对路径并 canonicalize，然后按现有权限规则判断——`full_access` 允许任意存在目录；否则允许「当前存在的会话工作区」或「已登记项目根」。
- 仅在**没有** `workspace` 覆盖时，才要求会话工作区存在并返回原有错误；显式覆盖已经给出可验证的读取根，不应因不相关的旧会话工作树被清理而失败。
- 不改 Agent 会话元数据中的 `session_workspace`，不恢复已删除的 worktree，不放宽工作区外访问规则，不改变 `file_blob` 返回 blob 与前端的文件页流程。
- `file_preview`、`file_download`、`reveal_path`、`file_blob` 共用此解析函数，一并恢复。

### 2. Deck 面板按同 effort 的 spec 完成态派生地图有效状态

- 在 `deck-panel-model.js` 增加纯函数：当同 effort 存在 `spec` 且 `spec.status` 为已关闭状态（复用 `isClosedStatus`，包含 `closed/done/resolved/completed/cancelled/wontfix/fixed/archived` 等）时，该地图的有效状态取 spec 的关闭状态；否则保留地图自身状态。
- 该派生同时用于统一列表的容器行与地图详情视图（本地 `map_tickets` 结果和远端 `mapViewFromSnapshot` 结果）；地图详情标题与状态 pill、列表行的「已完成」与主操作隐藏随之保持一致。
- 不修改 `map.md`、不改 `deck.snapshot` / `map_tickets` 的后端返回、不写用户 tracker 数据。地图自身的 `status` 仍可在文件中保留；若未来 spec 被人工重开，下一次加载会恢复为地图自身状态。
- 规格本身仍使用 `spec.md` 自己的状态；没有 spec 的 effort 不受影响。地图与规格仍作为两个容器出现在需求视图，只是地图不再在 spec 已完成时显示为活跃。

## 取舍与边界

- 地图状态采用展示层派生而非写回：避免面板读取时产生副作用，也不越权改写 DSH deck 维护的 Markdown；代价是 DSH deck 自己的面板与 `map.md` 原文仍可能显示地图原状态，本插件只保证 Agent deck 面板展示与 ADR-0028 的完成口径一致。
- 地图详情中的「查看地图详情」「查看规格正文」在容器已关闭时仍保留，用于查看正文；文件打开依赖 Agent 的修复。
- 本修复不处理 Agent 会话工作树本身被外部删除后的聊天/工具运行问题，只让显式 tracker 根下的文件打开不再被旧工作树阻断。

## 验证方式

- Agent Rust：新增测试，构造已登记项目根 + 会话工作树被删除的场景，断言无 `workspace` 覆盖仍失败、带已登记 `workspace` 时 `file_preview`/`file_blob` 成功；保留既有工作区越界、相对路径与已登记项目校验断言。
- Deck Node 模型测试：构造地图 `active` + spec `closed` 的同 effort，断言统一列表地图行 `status/isOpen` 为已完成、地图详情视图同样派生；地图自身 closed、无 spec、spec open 等情形保持原样。
- 构建/安装：重新构建并替换安装 Agent 与 deck 插件（同一版本号，--strategy replace），确认真实宿主版本与进程状态。
- 真实宿主：用当前活动会话（工作树已删除）调用 `agent.file_blob`，带 `workspace=D:/test` 与真实 `map.md` / `spec.md` / ticket 路径应成功；`deck.snapshot` 原始地图状态可仍为 `active`，但真实面板需求列表与地图详情应显示已完成；`D:\test\.scratch\todo-req-0001\map.md` 内容保持不变。
- 回归：`cargo test`（Agent 相关、Deck）、deck Node 全量、`git diff --check`；真实 Edge/CDP 或宿主 API 核对关键界面与错误消失。

## 实施与验证结果（2026-12-31，#255）

- Agent：`resolve_file_path` 调整为只在没有显式 `workspace` 覆盖时才强制要求会话工作区存在；显式覆盖按原权限校验已登记项目根 / 仍存在的会话工作区 / `full_access`。新增 Rust 测试覆盖「会话工作树删除 + 无覆盖仍失败 + 已登记 workspace 下 `file_preview`/`file_blob` 成功」。Agent 全量 `cargo test --locked` **214 passed**。
- Deck：`deck-panel-model.js` 新增 `mapStatusWithSpec` 与 `normalizeMapView`；统一列表容器行、`mapViewFromSnapshot` 与本地 `map_tickets` 结果统一按同 effort 的已关闭 spec 派生地图有效状态；`deck-panel.js` 加载地图视图时调用归一化。新增模型测试覆盖 active map + closed spec、open spec、无 spec、地图自身 closed、输入快照不被修改等边界。Deck Rust **84 + 4 passed**，`markdown.test.mjs` 与 `model.test.mjs` 通过，相关 JS `node --check`、`git diff --check` 通过。
- 既有 UI DOM harness：前四个场景通过后在既有「tracker worktree root」场景失败（期望 `data-worktree=true` 实际 `false`）；把本次两个 deck JS 文件临时还原为 main 基线后重跑，同一场景仍失败，确认不是本次改动引入；真实安装面板验证见下。
- 真实宿主（分支安装）：Agent 0.41.153 PID **2912**、deck 0.2.45 PID **14516**。用活动会话 `session-1798586296811766405`（工作区 `\\?\D:\test\.worktrees\todo-req-0001-5` 确认不存在）与 `workspace=D:/test` 调用 `agent.file_blob`：`map.md` 成功返回 6,683 B、`spec.md` 38,166 B、`issues/01-state.md` 11,942 B；`agent.file_preview` 返回 ticket 文本。期间未登记的项目子目录/外部目录覆盖仍返回「面板工作区不是当前会话或已登记项目根」。
- 真实已安装 deck 面板（Edge CDP，9 项全部通过、无运行时错误）：以 worktree 原始路径发 `init(view=maps)` 后，需求列表地图行 `pill=已完成 / is-closed`、子票 7/7 且无「完成」按钮，规格行 `pill=已完成`、实施票 7/7；地图详情标题区显示 `closed`、无主操作按钮，保留「查看地图详情」「查看规格正文」；点击「查看地图详情」「查看规格正文」「打开原票」分别发出 `D:/test/.scratch/todo-req-0001/{map.md,spec.md,issues/01-state.md}` 与 `workspace=D:/test` 的 `openFile` 消息；ticket 详情显示「打开原票」。
- 用户数据未改写：`D:\test\.scratch\todo-req-0001\map.md` 仍为 `status: active`、6,683 B、mtime 2026-12-30 04:45:49，`spec.md` 仍为 `closed`、mtime 07:25:05；`deck.snapshot` 仍返回 `map=active / spec=closed`，符合「deck 只做展示派生、不写回 DSH 数据」的决定。
- 分支包：Agent SPK **12,320,256 B**（sha256 `1e08f3fd…cb5d1001`），安装二进制 `9d206a98…fd4fcbdf` 与分支 `target/x86_64-pc-windows-msvc/release/agent.exe` 一致；Deck SPK **4,506,624 B**（sha256 `120a62e7…7adc88ae`），安装二进制 `d3676fc0…599938e9` 与分支 `target/x86_64-pc-windows-msvc/release/deck.exe` 一致。
- 合并后 main（`a192d96`）：重建并安装 Agent 0.41.153 SPK **12,319,744 B**（sha256 `851fb28b…75f6b10f`，安装二进制 `326a40e7…5af5f64d` 与 main `target/x86_64-pc-windows-msvc/release/agent.exe` 一致）与 Deck 0.2.45 SPK **4,506,624 B**（sha256 `6149c2cd…48eba0c6`，安装二进制 `1f8d7eb5…af6155b9` 与 main 二进制一致），Agent PID **11812**、Deck PID **4148**。main 安装后同一已删除工作树会话与 `workspace=D:/test` 调用 `agent.file_blob`，`map.md`/`spec.md`/`01-state.md` 均返回 200（6,683 / 38,166 / 11,942 B）；已安装的 `deck-panel.js`、`deck-panel-model.js` 与 main 及已做真实面板验证的分支文件 SHA-256 完全一致（`5fa761b1…` / `fa7e2af4…`）；`map.md` 仍保持 mtime 2026-12-30 04:45:49、未改写。
