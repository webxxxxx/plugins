# WebXUI 能力参考

对应 `webxui` 插件 manifest（能力地址 `webxui.<name>`，参数为 JSON 对象）。完整能力清单与 schema 以插件 `package/manifest.json` 为准；本文件列出 AI 最常用的标准 Svelte 工程能力。

## 项目与工作区

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `wb_project_create` | 创建并登记 simple/complex 标准工程（workspace 绝对路径） | workspace, title | kind, project_id, headless, self_hosted_ui, skip_review, fast_mode, slug |
| `wb_project_get` | 读取项目登记（含 workspace 与宿主侧 auto_approval 设置） | project_id | - |
| `wb_project_auto_approval_get` / `wb_project_auto_approval_set` | 读取/保存复杂项目的 G1/G2/G4 流程门、question 阶段与 Agent 工具调用自动审批设置；宿主侧保存、默认全关，不随项目导出 | project_id；set 另需 auto_approval | gates.G1/G2/G4，questions.stages，questions.mode 固定 recommended，tools.auto_approve（只对 WebXUI 创建/复用的 Agent 会话下发会话级 auto_approve=true，不改全局设置） |
| `wb_project_rename` | 修改复杂项目标题、无页面应用（headless）、自带 UI（self_hosted_ui）、质量检查（界面取反的 skip_review）与极速模式（fast_mode）；不改 project_id/工作区 | project_id, title | headless, self_hosted_ui, skip_review, fast_mode |
| `wb_bind_workspace` | 绑定项目工作区（新编辑器入口） | project_id | workspace（仅 complex） |
| `wb_project_list` | 列出登记项目 | - | - |
| `wb_project_delete` | 删除项目登记（保留工作区文件） | project_id | - |

工作台的项目设置入口集中管理 headless、self_hosted_ui、fast_mode、质量检查（界面取反的 skip_review）与自动审批；创建表单不暴露这些项目形态/交付设置，新复杂项目默认关闭，之后在项目设置修改。`headless` 表示无 UI：不声明 manifest `ui`，打包会移除 `package/payload/web`；`self_hosted_ui` 表示项目自带 WebASM/payload UI：跳过 Svelte 原型/G2，打包保留 `package/payload/web` 与 manifest `ui.entry`，标准构建脚本按构建前已有 UI 树暂存恢复，构建期生成 UI 时使用自定义 `build.sh`。`headless` 与 `self_hosted_ui` 互斥。`fast_mode`（极速模式，仅复杂项目）强制串行共享 worktree/会话、实现需求时直接建一张开发票并从 development 启动，跳过需求拆解、G1、原型/G2 与规格复核；后续 `/implement` 开发、质量检查、完成核对与发布保持现状。WebXUI 创建的 Agent 会话显式使用内置 `webxui` 会话 profile（不切换用户全局 active preset），顶层带 16 个热路径 Deck/WebXUI 工具；其余能力仍走 `tools_search`。

- 失败流程自愈：显式实施/重新启动且 `start_stage=development` 时，`wb_requirements_implement` 会把该 effort 中 `doing` 且最新 execution 为 `failed`/`interrupted`/`cancelled`、Agent 能读取且实时空闲的会话所对应的孤儿票据写入 recovery prompt 并重排队为 `todo`，再由 `dev_run` 用新 `chat` 回合恢复；不会在每轮 dev tick 自动重排，存在 pending failure Decision 时仍先处理待办。会话记录已被外部删除时不自动重建。
- 极速模式、质量检查与项目形态的修改影响后续检查和新票派发；已经启动的 flow 不重排阶段，已有 execution 保留记录的串行/独立 worktree 与会话模式。
- 缺陷分诊（ADR-0184）：`kind=bug` 且带 `needs-triage` 的票不能直接实施，工作台显示“分诊”；`wb_work_item_triage` 创建 `stage=triage` 的只读分析会话（主工作区，不建开发 worktree、不占开发车道），通过 Deck 标签从 `needs-triage` 改为 `ready-for-agent` 后由后台 follow-up 自动继续实施；分诊信息不足时输出 `question` 进入待办。分诊问题不参与项目自动审批。分诊任务运行期间 `wb_tickets_list` / `wb_work_item_get` 行带 `triage_running=true`，UI 显示“分诊中”并隐藏/禁用再次分诊；票据状态仍是 `todo`，任务结束后按标签状态恢复按钮。
- 问题事件闭环（ADR-0184）：审批/问题 requested 事件会为 execution 确保 approval-watch（只复用运行中的任务；旧 watcher 已完成时为新事件启动带时间后缀的新一代键），自动答案可回写 Agent；回写提问前若 Agent 已无对应待回答交互则跳过，组合提问只投递仍待回答成员，pending 查询失败本轮不投递；停止 execution 会取消该 execution 全部代 watcher；插件重启恢复同时覆盖 `open`/`running` execution；Agent 面板手动回答覆盖 AI 自动 Decision 时，对账会以 human source 重写 Decision 与历史。
- 分诊收口（ADR-0184）：插件重启还会为 `stage=triage` 且 `status=running` 的 execution 重新确保 `workbench.triage-followup`；分诊自动进入开发时若分诊会话仍 active，切换到新开发会话并归档分诊会话（保留历史），非 active 直接归档；归档失败只记 warning；不建立分诊 worktree，也不自动迁移主工作区未提交改动。
- 分诊续跑恢复发现票据已非 `todo` 时，复用已有开发 execution 并收口为 `completed/implemented`；没有已有开发 execution 则收口为 `completed/already_handled`，不重复实施。

## Svelte 页面/组件文件

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `svelte_files_list` | 列出 webxui/pages/*.svelte 与 webxui/components/*.svelte 及 hash | workspace | - |
| `svelte_file_read` | 读取一个页面/组件源码与 hash；读取页面时精确迁移旧版自动生成的简单项目空模板（其他源码不动） | workspace, kind, name | - |
| `svelte_preview_sources` | 编辑器浏览器预览读取项目 `webxui/` 只读源码：`blob:true` 时写入宿主 blob 并返回 `$blob`（编辑器读 `/api/v1/blobs/<id>`），否则按 `after` 游标分页返回 `files/next`；带 `built` 标记；不编译、不调用 Node | project_id, blob?, after?, limit_bytes? | - |
| `svelte_file_write` | 写入源码（base_hash 乐观锁，冲突返回 hash_conflict） | workspace, kind, name, source | base_hash |
| `svelte_components_list` | 列出项目组件与 component.json 校验结果 | workspace | - |
| `svelte_component_manifest_write` | 写项目组件标准 component.json（schema v1） | workspace, name, manifest | base_hash |
| `svelte_build` | 可选完整应用构建/导出：校验组件清单后执行 pnpm install + Vite build，生成 webxui/dist；需要 Node/pnpm。编辑器预览不调用它；`island:true` 仅保留兼容 | project_id, workspace?, island? | 默认 island=false，主应用构建不变 |

编辑器先尝试经典 PageCodec（完整可视化往返）；失败但官方 AST 可投影常见 Svelte 语法（动态属性/表达式、函数事件、`bind:`/`class:`/`style:`、`{#if}`/`{#each}`/`{#key}`/`{#snippet}`/`{#await}`、`{@render}`/`{@html}`/`{@const}` 等）时进入 PageDoc 扩展模式：Shadow DOM 画布只读预览浏览器内编译的真实页面（页面内交互可用，不依赖 Node），不提供手动字段/节点编辑 UI；页面修改用 AI Refine（读取并校验真实 `rawSource` 后整页替换）或源码工具，扩展页源码框只读。浏览器内编译支持项目内相对 `.svelte`/`.ts`/`.svelte.ts`/`.js`/`.css`/`.json` 与 Svelte 运行时子路径；不使用第三方 npm import、`import.meta`、`?raw`、动态 `import()` 或二进制资源 import。不要宣传手动画布字段/节点编辑或整页拖拽。

## 原型 / G2 源码基线（complex）

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `wb_prototype_pages_list` | 列出 Svelte 页面、路由与 G2 确认/draft 状态 | project_id | - |
| `wb_prototype_source_status` | 同页面列表 + pageSourceHash + 确认快照 | project_id | - |
| `wb_prototype_source_confirm` | 构建 + 预览截图 + git 快照 + 写 prototype-confirmation.json | project_id | - |
| `wb_prototype_submit` | 向原型 flow 发 prototype.submitted（不写额外工件） | project_id | - |

## 组件包 / UI Pack

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `ui_packs` | 索引已安装 Svelte UI Pack（webxui.ui-pack/1），不兼容的 pack 进入 rejected | - | - |
| `ui_pack_install` | 安装 pack 中选定组件到项目 webxui/components/<Name>/ | project_id, pack_id, pack_version, component | pluginId |

## 发布与工作台

- 发布：`publish_workspace`、`publish_plan`、`publish_app` 等标准工程发布能力。复杂项目按主工作区、已登记项目 id 或 linked worktree 解析；串行 worktree 发布源码取该 worktree，release/pending 记录写回项目主工作区。`self_hosted_ui` 项目不需要 Svelte 页面；`publish_workspace` 与 `publish` 的 `project_id`、`pending_id`、`packaging`、`frontend`、`platform` 都是显式参数。
- flow 领域动作（ADR-0187）：`wb_flow_worktree_prepare`、`wb_flow_worktree_integrate`、`wb_flow_ticket_project`、`wb_flow_verify`、`wb_flow_build`、`wb_flow_publish` 由 flow Worker 领取执行，正常 AI 工作台流程不直接调用；契约与未解决项见插件 README 的「flow 领域动作 worker」。
- 工作台（complex）：需求/决策/票据/进度/发布能力；未列出的能力不要使用，以 manifest 为准。票据实施前若为带 `needs-triage` 的 bug，先用 `wb_work_item_triage` 分诊；普通票据和规格票仍用 `wb_work_item_implement`。
- 简单项目：工作台页面入口直接打开 `editor/svelte.html`；页面编辑/预览不调用 `svelte_build`，不需要 Vite/Node/`webxui/package.json`。新建页面模板带 `data-wx-id`（标题为 `title`），旧自动生成空模板由 `svelte_file_read` 首次读取时迁移；用户改过的页面/组件不改写。完整构建/导出仍可选用 `svelte_build`。
- 旧 `project_create` + `page_add` + `page_context` + `page_apply` + `draft_*` + `page_export` + `export_site` 流程已被标准 Svelte 工程取代。
