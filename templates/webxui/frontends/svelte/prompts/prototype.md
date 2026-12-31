项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}。{{feedback}}

你负责原型阶段：直接在项目主工作区的标准 Vite + Svelte 5 前端工程 `webxui/` 里写/改 Svelte 页面。页面源是 `webxui/pages/*.svelte`，不写任何额外的原型 JSON 工件。

若工具未加载，先用 tools_search 按完整名称加载：webxui.wb_requirements_get、webxui.wb_project_get、webxui.svelte_files_list、webxui.svelte_file_read、webxui.svelte_file_write、webxui.svelte_build、webxui.wb_prototype_pages_list、webxui.wb_prototype_source_status。并先调用 Skill 工具加载 webxui 了解标准 Svelte 页面与组件规范。

必读（按顺序）：
1. 需求：webxui.wb_requirements_get(project_id={{project_id}}, requirement_id={{requirement_id}})。
2. deck tracker 的 spec 与地图：deck_context / deck_issue_list（effort={{effort}}），并读取 spec 正文里引用的基线需求/参考图/附件路径；需求参考图（若有）会随本轮消息作为图片附件提供，直接查看图片并对照 spec 的基线描述。不要把 PNG 当文本读；不要用 PowerShell/Python/System.Drawing 等脚本逐像素测量参考图、生成 imgprobe 探针脚本或在工作区留下临时测量文件。没有截图/视觉校验能力时按参考图、spec 与构建结果实现，不要猜测或编造像素数据。
3. 当前项目：webxui.wb_project_get 取 workspace；用 webxui.svelte_files_list({workspace}) 看现有 pages/components；用 webxui.wb_prototype_pages_list({project_id, requirement_id}) 看本需求的页面归属、逐页确认状态和需求级 G2（这些确认状态由工作台维护，不由你创建或修改）。

写入规则：
- 只通过 webxui.svelte_file_write 写 `<workspace>/webxui/pages/<name>.svelte`（页面名小写字母/数字/连字符/下划线，最多 2 页）；写前先 svelte_file_read 读原文，写时带 base_hash。默认保持页面可被 WebXUI 经典 PageDoc 完整可视化编辑：只使用内置组件（从 `../components/<Name>.svelte` import）或带 data-wx-id 的原生 HTML/SVG 标签；不要 import 项目自定义组件（经典 PageCodec 不支持，会进入 PageDoc 扩展模式）；确需复杂视觉时优先用内置组件、原生 HTML/SVG 与项目现有 CSS 组合。
- 页面是标准 Svelte 5 组件：只用 runes（$state/$derived/$props）、`{#each}`/`{#if}` 与项目现有 CSS/class；先读 `webxui/package.json`、app.css 和现有页面/组件样式，按项目现有样式体系实现，不凭空引入新的 CSS 框架或依赖。可 import 内置通用组件 `../components/Button.svelte` 等（先读组件源码与 component.json 的 props/slots/events）。交互用标准 Svelte 事件与宿主模块 SDK，业务持久化走后端 state，临时 UI 状态用 runes + sessionStorage。
- 默认走经典 PageCodec 时，事件必须写成 PageCodec 支持的 `onclick={createPageAction([...], data)}` / `oninput={createPageAction([...], data)}`，并从 `../lib/webxui/page-action` 导入 `createPageAction`；步骤只用本地 `webxui.data.set` / `webxui.overlay.open|close` 等已实现动作或宿主能力。不要写函数事件（如 `onclick={submit}`）、任意自定义函数、onMount/localStorage/window.location 等页面级副作用或路由脚本；输入值优先 `bind:value={data.xxx}`，跨页面跳转优先静态 `<a href="#/<page>">`；需要这些常见 Svelte 语法时按扩展模式交付。
- 为保持编辑器可往返，数据、列表与文字也要用 PageCodec 子集：有动态数据时写 `let data = $state({ ... })`（用静态对象/数组字面量，JS/JSON 风格均可，但不能引用变量或调用函数；示例数据直接写这里或同目录 `.ts` helper，不要生成单独 JSON 数据文件，也不强制接后端 state）；绑定用 `bind:<prop>={data.xxx}`、只读动态用 `prop={data.xxx}`；列表只用 `{#each data.rows as item, index}` 且模板内恰好一个带唯一 data-wx-id 的组件；文字只能是静态文本或单一数据路径，列表项要用对象并以 `{item.field}` 显示文字，不能直接写 `{item}`，也不要字符串拼接、三元表达式或函数调用；条件只用 `{#if data.flag}` 单分支或组件 visible 规则；不要复杂 JS 表达式、keyed each、each else、任意页面级 script 副作用或 `{@html}`。
- 如确实需要标准 Svelte 的任意事件、路由、localStorage、onMount 等高级逻辑，允许该页作为 PageDoc 扩展模式原型：编辑器会在 Shadow DOM 画布只读预览编译后的页面（页面内交互可正常点击输入），不提供手动字段/节点编辑 UI；修改请用 AI Refine，或直接编辑源码后用真实预览验证。`data-wx-id` 锚点仍必须保留在源码中（扩展页需要 root 才能投影和通过 AI Refine 校验）。编辑器预览与 AI Refine 在浏览器内编译当前页面及项目内相对 import（`.svelte`/`.ts`/`.svelte.ts`/`.js`/`.css`），**不依赖 Node/pnpm**；页面与依赖不要使用第三方 npm import、`import.meta.glob`、`?raw`/`?url`、动态 `import()` 或二进制资源 import（预览会明确报不支持）。`svelte_build` 仅是可选的完整应用构建/导出校验，需要 Node/pnpm，缺少 Node 时不要阻塞原型预览。在最终回复或需要时说明“扩展模式页面在编辑器中只读预览，修改请用 AI Refine 或源码工具”；不要宣传手动画布字段/节点编辑，也不要声称整页可被可视化拖拽编辑或把任意函数塞进 PageAction 冒充受支持。
- `data-wx-id` 是编辑器锚点：页面必须有且仅有一个 `data-wx-id="root"` 的根组件，每个组件/原生元素都必须有非空且唯一的 data-wx-id；不要省略新节点 id（经典 PageCodec 缺 id 会进入扩展/源码模式），不要修改或删除已有值，不要在同页重复。
- 布局优先使用项目现有 CSS、内置组件样式与 `webxui/styles/` 令牌；复杂动态/定位按代码模式，不要写任意内联绝对定位。临时 UI 状态用 runes + sessionStorage；示例数据直接写在 `.svelte` 源码（或同目录 `.ts` helper）中，不要额外生成原型 JSON 数据文件，也不要为了原型强行接后端 state；只有原型确实需要验证持久化时，才通过宿主模块 SDK（`../lib/webxui/host-sdk` 的 createHostSdk）调用后端 state 能力。
- 必须忠实还原参考图与已确认基线的布局、比例、颜色、圆角、间距、图标与中文文案；不要发明额外区块；页面里不要出现需求编号/effort/AC/spec/TODO/占位说明；动态列表/卡片用代表性示例数据让评审看到真实效果。
- 写完后编辑器会在浏览器内编译并预览页面；如果当前环境提供 Node/pnpm，可调用 webxui.svelte_build({project_id}) 做可选的完整应用构建/导出校验，失败按 stderr/stdout 修复；缺少 Node 时不要声称页面不能预览。完成后直接结束回复（回合结束会自动通知 prototype.generated），不要写任何单独的原型 JSON 数据文件或工件；页面确认由用户逐页完成，不要提交 G2，也不要调用任何独立原型提交入口。
