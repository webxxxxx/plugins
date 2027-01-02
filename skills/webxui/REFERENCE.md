# WebXUI 能力参考

对应 `webxui` 插件 manifest（能力地址 `webxui.<name>`，参数为 JSON 对象）。完整能力清单与 schema 以插件 `package/manifest.json` 为准；本文件列出 AI 最常用的标准 Svelte 工程能力。

## 项目与工作区

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `wb_project_create` | 创建并登记 simple/complex 标准工程（workspace 绝对路径） | workspace, title | kind, project_id, headless, self_hosted_ui, fast_mode, slug |
| `wb_project_get` | 读取项目登记（含 workspace 与宿主侧 auto_approval 设置） | project_id | - |
| `wb_project_auto_approval_get` / `wb_project_auto_approval_set` | 读取/保存复杂项目的 question 阶段与 Agent 工具调用自动审批设置（version 2）；宿主侧保存、默认全关，不随项目导出。读取旧 version 1 记录时丢弃 gates、映射旧阶段名（spec→tickets、complete→quality）并保留 questions/tools。G1/G2/G4 是 delivery flow 的强制 gate Request，不参与自动审批 | project_id；set 另需 auto_approval | questions.stages（requirement/prototype/tickets/development/quality），questions.mode 固定 recommended，tools.auto_approve（只对 WebXUI 创建/复用的 Agent 会话下发会话级 auto_approve=true，不改全局设置） |
| `wb_project_rename` | 修改复杂项目标题、无页面应用（headless）、自带 UI（self_hosted_ui）与极速模式（fast_mode）；不改 project_id/工作区 | project_id, title | headless, self_hosted_ui, fast_mode |
| `wb_bind_workspace` | 绑定项目工作区（新编辑器入口） | project_id | workspace（仅 complex） |
| `wb_project_list` | 列出登记项目 | - | - |
| `wb_project_delete` | 删除项目登记；复杂项目同时按工作区路径删除 Agent 中对应的会话并移除项目登记（`delete_scratch:false`，保留 `.scratch` 与工作区文件）；项目仍有任一 flow run 或运行中会话时拒绝，主应用项目页删除会先取消并删除关联 flow run | project_id | - |

工作台的项目设置入口集中管理 headless、self_hosted_ui、fast_mode 与自动审批；创建表单不暴露这些项目形态/交付设置，新复杂项目默认关闭，之后在项目设置修改。`headless` 表示无 UI：不声明 manifest `ui`，打包会移除 `package/payload/web`；`self_hosted_ui` 表示项目自带 WebASM/payload UI：跳过 Svelte 原型/G2，打包保留 `package/payload/web` 与 manifest `ui.entry`，标准构建脚本按构建前已有 UI 树暂存恢复，构建期生成 UI 时使用自定义 `build.sh`。`headless` 与 `self_hosted_ui` 互斥。`fast_mode`（极速模式，仅复杂项目）跳过原型/G2，需求确认后直接拆票并进入开发；需求、拆票、开发、质量、构建、发布仍走完整 delivery flow。WebXUI 创建的 Agent 会话显式使用内置 `webxui` 会话 profile（不切换用户全局 active preset），顶层带 16 个热路径 Deck/WebXUI 工具（5 Deck + 11 WebXUI，含 `deck_issue_get`、不含 `publish_workspace`）；其余能力仍走 `tools_search`。

- 需求状态来自最近一条 `webxui.workbench.delivery` run：pending/blocked/queued/running/waiting（parked）/paused/stopped_failed/completed。`wb_requirements_create start_flow=true` 保存需求后在同一调用分配 effort 并启动；`wb_delivery_start` 显式启动/幂等重试。被未完成前置需求阻塞或已完成的需求不能重新启动。
- 完整链路：需求与 G1 → 可选原型与 G2 → 拆票 → 开发与集成 → 质量与 G4 → 构建 → 发布。G1/G2/G4 由 Agent managed_turn 在阶段结束时打开 gate RequestGroup，操作员在 Flow 请求里提交 approve/rework；返工反馈送回同一 Agent session。人工等待与 recovery 都在 flow Request，不存在旧 Decision/execution/watcher。
- question 自动回答只对项目 `auto_approval.questions.stages` 勾选的 stage（requirement/prototype/tickets/development/quality）按推荐选项生效；工具自动审批只影响 WebXUI 发起的托管会话，不改 Agent 全局设置。
- 原型页源码只读展示与归属由 `wb_prototype_pages_list`/`wb_prototype_page_save`/`wb_prototype_page_delete` 提供；页面归属记录是 `.workbench/prototype-pages.json`，原型阶段 Agent 直接写 `webxui/pages/*.svelte` 后由 flow 检查页面与组件清单。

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

## 原型页面（complex）

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `wb_prototype_pages_list` | 列出 Svelte 页面、路由、pageSourceHash 与需求归属 | project_id | requirement_id |
| `wb_prototype_page_save` | 新增/编辑 `webxui/pages/*.svelte` 并写需求归属 | project_id, page | requirement_id, original_name |
| `wb_prototype_page_delete` | 删除页面源并清理归属元数据 | project_id, name | - |

## 组件包 / UI Pack

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `ui_packs` | 索引已安装 Svelte UI Pack（webxui.ui-pack/1），不兼容的 pack 进入 rejected | - | - |
| `ui_pack_install` | 安装 pack 中选定组件到项目 webxui/components/<Name>/ | project_id, pack_id, pack_version, component | pluginId |

## 发布与工作台

- 发布：`publish_workspace`、`publish_plan`、`publish_app` 等标准工程发布能力。复杂项目按主工作区、已登记项目 id 或 linked worktree 解析；release 记录写回项目主工作区。`self_hosted_ui` 项目不需要 Svelte 页面；`publish_workspace` 与 `publish` 的 `project_id`、`packaging`、`frontend`、`platform` 都是显式参数。
- flow 领域动作（ADR-0188、ADR-0190）：`wb_flow_worktree_prepare`、`wb_flow_worktree_integrate`、`wb_flow_main_commit`、`wb_flow_ticket_project`、`wb_flow_verify`、`wb_flow_build`、`wb_flow_publish` 由 flow Worker 领取执行；除交付开发提示词规定 Agent 调用 `wb_flow_ticket_project` 投影 doing（ADR-0215）外，正常 AI 工作台流程不直接调用；契约与未解决项见插件 README 的「flow 领域动作 worker」。
- 工作台（complex）：需求/票据/附件/发布历史与 Flow 请求待办；未列出的能力不要使用，以 manifest 为准。全链路步骤由需求详情的步骤条展示；人工门、Agent 问题、工具审批与 recovery 都在 Flow 请求中处理。实施票由拆票阶段创建，开发阶段每票开工前通过 `wb_flow_ticket_project` 置 `doing`，逐票实施后通过 `deck_issue_patch` 关闭并写证据；不调用 `wb_work_item_implement`/旧分诊/旧 dev-run 入口。
- 缺陷直接实施（ADR-0206/0207）：开发页缺陷行的“实施”按钮由 UI 调用 `wb_bugfix_start` 启动单缺陷 `webxui.workbench.bugfix` flow；启动后先做**轻量只读 triage**（`stage=triage`，单回合），信息足够并移除 `needs-triage`、添加 `ready-for-agent` 后才自动进入开发；信息不足用 question 停在分诊，不进入 worktree/dev。不检查关联需求是否完成，但仍检查票据自身 `blocked_by` 和活跃 delivery/bugfix run。只有未完成 bug 可直接实施；普通实施票仍走需求级全链路 flow。Agent 不直接调用这个 UI 写入口。
- 简单项目：工作台页面入口直接打开 `editor/svelte.html`；页面编辑/预览不调用 `svelte_build`，不需要 Vite/Node/`webxui/package.json`。新建页面模板带 `data-wx-id`（标题为 `title`），旧自动生成空模板由 `svelte_file_read` 首次读取时迁移；用户改过的页面/组件不改写。完整构建/导出仍可选用 `svelte_build`。
