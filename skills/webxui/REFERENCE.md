# WebXUI 能力参考

对应 `webxui` 插件 manifest（能力地址 `webxui.<name>`，参数为 JSON 对象）。完整能力清单与 schema 以插件 `package/manifest.json` 为准；本文件列出 AI 最常用的标准 Svelte 工程能力。

## 项目与工作区

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `wb_project_create` | 创建并登记 simple/complex 标准工程（workspace 绝对路径） | workspace, title | kind, project_id, headless, skip_review, slug |
| `wb_project_get` | 读取项目登记（含 workspace） | project_id | - |
| `wb_bind_workspace` | 绑定项目工作区（新编辑器入口） | project_id | workspace（仅 complex） |
| `wb_project_list` | 列出登记项目 | - | - |
| `wb_project_delete` | 删除项目登记（保留工作区文件） | project_id | - |

## Svelte 页面/组件文件

| 能力 | 说明 | 必填参数 | 常用可选参数 |
| --- | --- | --- | --- |
| `svelte_files_list` | 列出 webxui/pages/*.svelte 与 webxui/components/*.svelte 及 hash | workspace | - |
| `svelte_file_read` | 读取一个页面/组件源码与 hash | workspace, kind, name | - |
| `svelte_file_write` | 写入源码（base_hash 乐观锁，冲突返回 hash_conflict） | workspace, kind, name, source | base_hash |
| `svelte_components_list` | 列出项目组件与 component.json 校验结果 | workspace | - |
| `svelte_component_manifest_write` | 写项目组件标准 component.json（schema v1） | workspace, name, manifest | base_hash |
| `svelte_build` | 校验组件清单后执行 pnpm install + Vite build，生成 webxui/dist；可选 `island:true` 额外返回页面 island bundle 的 js/css 供 Shadow DOM 画布使用 | project_id, workspace?, island? | 默认 island=false，主应用构建不变 |

编辑器先尝试经典 PageCodec（完整可视化往返）；失败但官方 AST 可投影常见 Svelte 语法（动态属性/表达式、函数事件、`bind:`/`class:`/`style:`、`{#if}`/`{#each}`/`{#key}`/`{#snippet}`/`{#await}`、`{@render}`/`{@html}`/`{@const}` 等）时进入 PageDoc 扩展模式：Shadow DOM 画布运行真实编译页面，右侧「页面语法节点」可编辑属性、事件/指令表达式、文本/插值和常见控制流表达式，并可在同级上移/下移或删除节点；脚本正文、RAW 节点、节点插入与跨父级拖拽/移动仍需源码或真实预览。不要声称整页可被可视化拖拽编辑。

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

- 发布：`publish_workspace`、`publish_plan`、`publish_app` 等标准工程发布能力。
- 工作台（complex）：需求/决策/票据/进度/发布能力；未列出的能力不要使用，以 manifest 为准。
- 旧 `project_create` + `page_add` + `page_context` + `page_apply` + `draft_*` + `page_export` + `export_site` 流程已被标准 Svelte 工程取代。
