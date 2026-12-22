# WebXUI 能力参考

对应 `webxui` 插件 manifest（版本 `0.3.88`）。能力地址为 `webxui.<name>`，参数是 JSON 对象；带有“必填”的能力必须传对应字段。

## 创建页面最常用

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `project_create` | 创建空项目（无默认页面，页面由 page_add 显式创建） | id | name |
| `page_add` | 向项目添加一个页面（画布）；默认生成只有 root Column 的空 snapshot | id, name | title, snapshot |
| `page_context` | 读取项目/草稿中某一页的完整上下文（revision、页面 snapshot、responsive）；AI 生成修改前读取 | id | editId, page |
| `page_outline` | 读取项目/草稿的页面结构摘要（页面名、标题、surfaceId、组件 id/类型），不返回整份快照 | id | editId |
| `components` | 列出组件：builtin 是包内组件名，imported 是数据目录里导入组件的 catalog 条目 | 无 | - |
| `page_apply` | 一次性语义 Patch：打开临时草稿 → apply ops → 以 baseRevision CAS 提交；返回新 revision 与 diff | id, ops | page, baseRevision, scopeIds, components |
| `draft_open` | 从项目已保存 revision 打开编辑草稿；草稿只在内存，不污染文档 | id | baseRevision |
| `draft_apply` | 在草稿上原子应用一组语义 ops，只改草稿并返回 diff | editId, ops | page, scopeIds, components |
| `draft_undo` | 撤销草稿上最近一次 apply | editId | - |
| `draft_commit` | 把草稿以 baseRevision CAS 一次写回项目；revision 已变时拒绝 | editId | checkpoint, label |
| `draft_discard` | 丢弃草稿，不改项目文件 | editId | - |
| `page_propose` | 让宿主模型对项目/草稿的一页生成候选修改提案（Express 或 ops 经同一套编译与强校验）；不修改草稿，返回 proposals 与 diff 前数据 | id, instruction | editId, page, scopeIds, selectedIds, format, capabilities, attachments, round, steer, previous, temperature, timeout_ms |
| `table_add` | 向项目追加一张数据表定义；复用现有表规范化与迁移规划，不绕过破坏性检查 | id, table | - |
| `upload_asset` | 上传一个资源（png/jpeg/webp/svg/woff2，单文件 ≤8 MiB，项目总量 ≤64 MiB）；blob 走宿主上传通道 | fileId, blob, name | mime |
| `import_component` | 导入 .zip 组件包（component.json + 入口 .svelte + 可选 assets/）：先编译校验，通过后写入插件数据目录，引擎重载；不需要重新发布插件 | archive | - |
| `save_app_meta` | 保存项目的应用元数据（id、名称、版本、描述、图标资源名、目标平台）；只改 app 字段，不动页面与 revision | id, app | - |
| `page_preview_image` | 渲染当前页面（文件或草稿）并返回 PNG 预览图；优先桌面 WebView2，回退 Obscura 插件截图，都没有则返回 skipped 状态，不阻塞编辑 | id | editId, page, width, height |
| `page_export` | 导出页面：svelte（Svelte 组件源码 + 初始 dataModel）、json（快照 + 响应式 sidecar）、aot（静态 HTML）、runtime（JSON + A2UI runtime 预览站点 zip blob，内置组件页面） | id | editId, page, format |
| `export_project_source` | 导出可继续开发的 spk 源码工程（标准插件目录 + webxui 项目源 + AOT/runtime 目标 + build.sh 双目标构建）；可写目录或返回 zip blob | id | app, outDir |
| `export_svelte_project` | 导出可编辑的 SvelteKit 源码工程（页面/组件 Svelte 源码、样式、资源、静态构建配置）；返回 zip blob | id | — |
| `publish_plan` | 发布前检查：从页面动作与宿主描述符算依赖闭包、平台交集、缺项与可选完整/精简包；带 target 时向 store 解析发布目标、已有版本和下一版本 | id | app, descriptors, target |
| `publish_project` | 导出应用工程：完整/精简包（可选，默认精简），依赖 .spk 优先从本机已安装版本导出、缺平台走商城；可写目录或返回 zip blob | id | mode, outDir, build, app, descriptors, flowDefinitions, packages |
| `publish_app` | 发布应用闭环：store 解析目标与下一版本 -> 更新应用元数据 -> template core 构建未签名包 -> store 本地签名/更新 catalog 或远程提交/PR；返回版本、目标与结果 | id, target | mode, app, descriptors, flowDefinitions, packages, readme, notes |

## 全部能力

| 能力 | 说明 | 必填参数 | 可选参数 |
| --- | --- | --- | --- |
| `pages` | 列出内置的 WebxUI 示例页面：name、title、一句话说明与包内 url | 无 | - |
| `render` | 把一份 A2UI snapshot 渲染成完整 HTML（内联 CSS、无 JS）：Svelte 编译器与 WebxUI 的 compileSurface 都跑在插件内的 QuickJS 里，不需要 Node。给 name 用内置页面，或给 snapshot 渲染任意快照 | 无 | name, snapshot, title |
| `remove_component` | 删除一个导入组件（内置组件不可删除） | name | - |
| `component_module` | 为一个导入组件编译客户端实现、生成的适配器与作用域 CSS；runtimeBase 指向编辑器的 editor/rt/，用于共享 Svelte 运行时 | name, runtimeBase | - |
| `save_page` | 把 A2UI snapshot 保存为页面（写入插件数据目录；revision 自增） | name, snapshot | title |
| `list_pages` | 列出已保存页面（name/title/revision/updatedAt，按更新时间倒序） | 无 | - |
| `get_page` | 读取一个已保存页面（含 snapshot） | name | - |
| `delete_page` | 删除一个已保存页面 | name | - |
| `export_page` | AOT 导出：按 name 或 snapshot 生成完整静态 HTML（内联 CSS、无 JS），用于下载/部署 | 无 | name, snapshot, title |
| `export_site` | AOT 交互导出：按 snapshot 生成可交互站点（岛 + 经典脚本 + 确定性 ZIP），navigation 可选 MPA 或 SPA 软导航，返回下载 URL | 无 | file, version, snapshot, name, route, title, navigation |
| `preview_url` | 返回插件内置预览服务的地址（默认监听 0.0.0.0:7788，可用 WEBXUI_PREVIEW_BIND 覆盖；局域网访问需宿主启用认证并携带登录会话）；给 name 时返回 /p/<name>，可直接在浏览器打开 | 无 | name |
| `list_files` | 列出项目文件（id/name/revision/pages/updatedAt）；没有实体文件时把旧的 pages/ 呈现为 synthetic default | 无 | - |
| `get_file` | 读取一个项目文件（含 pages 与 snapshot） | id | - |
| `create_file` | 新建空项目文件（0 页，revision 从 1 开始）；页面由用户显式创建，id 已存在时报错 | id | name, page |
| `duplicate_file` | 复制一个项目文件的内容到新 id；版本历史不复制，副本从 r1 开始 | from, to | name |
| `import_file` | 导入导出的 .wxui 文档（webxui-file/1）：校验 pages 后写盘，id 冲突时自动加数字后缀 | document | id |
| `save_file` | 保存项目文件（pages 整份写入，revision 自增）；checkpoint=true 时同时落一个不可变版本 | id, pages | name, checkpoint, label, expectedRevision |
| `delete_file` | 删除项目文件及其版本历史 | id | - |
| `save_version` | 为当前文件写一个不可变版本快照（不带 label 时自动 v<n>）；带 page 时是页面级版本 | id | label, page |
| `list_versions` | 列出版本历史（version/label/revision/createdAt/bytes，新到旧）；带 page 时只列该页面 | id | page |
| `restore_version` | 把某个版本恢复为工作文档；带 page 时只恢复该页面，恢复前会先把当前内容存成一个 before-restore 版本 | id, version | page |
| `delete_version` | 删除一个历史版本（不影响当前工作文档；删除后不可恢复该版本） | id, version | - |
| `list_assets` | 列出项目文件里的二进制资源（图片/字体）与当前引用数；未引用资源可删除 | fileId | - |
| `get_asset` | 读取一个项目资源并返回 blob（宿主同源预览加载图片/字体） | fileId, stored | - |
| `delete_asset` | 删除一个未被当前文档引用的资源；仍被引用时拒绝 | fileId, stored | - |
| `export_file_archive` | 把项目文件连同被引用的资源导出成 .wxui zip（document.json + assets/）；返回 $blob 供浏览器下载 | id | - |
| `import_file_archive` | 导入 .wxui zip：写文档、还原资源并把页面里的 /f/ URL 改到新项目 id | archive | id |
| `list_snippets` | 列出自定义组件（磁盘上的 snippets/*.json，跨浏览器/清缓存仍在） | 无 | - |
| `save_snippet` | 保存/覆盖一个自定义组件（命名子树片段）：id 为小写 slug，payload 含 components 与 roots | id, name, payload | - |
| `delete_snippet` | 删除一个自定义组件 | id | - |
| `status` | 渲染引擎状态：cold/ready、已渲染次数、上次耗时、组件数与内嵌编译器大小 | 无 | - |
| `refine` | 把 AI refine 的对话请求转给宿主托管的 openai 系统组件（openai.chat，非流式）；API key 留在宿主配置，不经过 WebXUI | messages | model, response_format, temperature, api, timeout_ms |
| `save_refine_session` | 把一份 AI refine 会话（消息 + 自动运行记录）原子写入插件数据目录 refine-sessions/<id>.json | session | - |
| `get_refine_session` | 读取一份 refine 会话完整 JSON | id | - |
| `get_refine_config` | 读取 WebXUI 插件配置里的 AI refine 自动运行参数（maxRounds / maxDurationMs / roundIntervalMs） | 无 | - |
| `get_refine_asset` | 把会话里的图片 asset 还原成 data URL；asset 只能是该会话目录内的文件 | id, asset | - |
| `list_refine_sessions` | 按 projectId/pageId 列出 refine 会话摘要（新到旧），顺手清理超过保留期的会话 | 无 | projectId, pageId |
| `delete_refine_session` | 删除一份 refine 会话文件 | id | - |
| `cleanup_refine_sessions` | 删除超过保留期的 refine 会话；默认 30 天 | 无 | retentionDays |
| `get_app_meta` | 读取项目的应用元数据（id、名称、版本、描述、图标、目标平台）；缺省值由项目本身补齐 | id | - |
| `save_project_meta` | 修改项目信息：支持改项目 id（newId，目录与资源引用同步迁移）、项目名称和 visibility（private/public）；不改页面内容，会自增 revision | id | newId, name, visibility |
| `plan_table_change` | 计算数据表变更计划（不落盘）：校验 tables、生成待执行 SQL 迁移与版本、破坏性变更与页面引用 | id, tables | - |
| `save_tables` | 保存项目数据表定义与迁移记录（page/tokens/app 保留）；同步页面里 CrudBlock 的 schema 快照；破坏性变更需要 confirmBreaking=true；数据库迁移由调用方用 turso.migrate 应用 | id, tables | expectedRevision, confirmBreaking |
| `plan_copy_table` | 规划从公共项目复制一张表到当前项目：生成新 tableId/fieldId/key/名称、建表迁移与完整迁移列表；不落盘，由调用方应用迁移后再 save_tables | targetProjectId, sourceProjectId, tableId | name |
| `list_public_tables` | 列出公共项目及其数据表定义，供工作台/编辑器展示与复制；可传 exclude 排除当前项目 | 无 | exclude |

## 备注

- 参数形状以 manifest 的 `inputSchema` 为准；`snapshot`/`pages`/`ops`/`table`/`app` 等对象按 WebXUI 文档结构传。
- `page_export` 的 `runtime` 返回站点 ZIP `$blob`；`svelte`/`json`/`aot` 返回结构化结果。
- 旧版 `save_page`/`list_pages`/`get_page`/`delete_page` 和 `create_file`/`save_file` 仍在，但新 AI 工作流优先使用 `project_create` + `page_add` + `page_apply`/`draft_*`。
