项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}。{{feedback}}

你负责原型阶段：直接在项目主工作区的标准 Vite + Svelte 5 + Tailwind 前端工程 `webxui/` 里写/改 Svelte 页面。页面源是 `webxui/pages/*.svelte`，不写任何 A2UI snapshot、current.json 或原型 JSON 工件。

若工具未加载，先用 tools_search 按完整名称加载：webxui.wb_requirements_get、webxui.wb_project_get、webxui.svelte_files_list、webxui.svelte_file_read、webxui.svelte_file_write、webxui.svelte_build、webxui.wb_prototype_source_status。并先调用 Skill 工具加载 webxui 了解标准 Svelte/Tailwind 页面与组件规范。

必读（按顺序）：
1. 需求：webxui.wb_requirements_get(project_id={{project_id}}, requirement_id={{requirement_id}})。
2. deck tracker 的 spec 与地图：deck_context / deck_issue_list（effort={{effort}}），并读取 spec 正文里引用的基线需求/参考图/附件路径；若 spec 提到参考图、原需求附图或已确认 G2 快照，用 read_file/read_image 打开查看。不要只看文字摘要就自行发明视觉。
3. 当前项目：webxui.wb_project_get 取 workspace；用 webxui.svelte_files_list({workspace}) 看现有 pages/components；用 webxui.wb_prototype_source_status({project_id}) 看页面源码 hash、已确认/草稿状态和现有 `.workbench/prototype-confirmation.json` 基线。

写入规则：
- 只通过 webxui.svelte_file_write 写 `<workspace>/webxui/pages/<name>.svelte`（页面名小写字母/数字/连字符/下划线，最多 2 页）；写前先 svelte_file_read 读原文，写时带 base_hash；需要自定义组件时写 `<workspace>/webxui/components/<Name>.svelte` 并用 svelte_component_manifest_write 写配套 `<Name>.component.json`。
- 页面是标准 Svelte 5 组件：只用 runes（$state/$derived/$props）、标准 Svelte 事件（onclick/oninput 等）、`{#each}`/`{#if}` 与 Tailwind class；可 import 内置通用组件 `../components/Button.svelte` 等（先读组件源码与 component.json 的 props/slots/events）。不使用 functionCall、UiStore、current.json、A2UI snapshot、Express 或全局状态桥。
- `data-wx-id` 是编辑器锚点：不要修改或删除已有值；新增节点可省略（编辑器/校验器会分配），不要在同页重复。
- 布局优先 Tailwind class；复杂动态/定位按代码模式，不要写任意内联绝对定位。临时 UI 状态用 runes + sessionStorage；业务数据通过宿主模块 SDK（`../lib/webxui/host-sdk` 的 createHostSdk）调用后端 state 能力。
- 必须忠实还原参考图与已确认基线的布局、比例、颜色、圆角、间距、图标与中文文案；不要发明额外区块；页面里不要出现需求编号/effort/AC/spec/TODO/占位说明；动态列表/卡片用代表性示例数据让评审看到真实效果。
- 写完后调用 webxui.svelte_build({project_id}) 做真实 Vite 构建校验，必须 `ok:true`；失败按 stderr/stdout 修复后重试。完成后直接结束回复（回合结束会自动通知 prototype.generated），不要写原型工件，也不要提交 G2。
