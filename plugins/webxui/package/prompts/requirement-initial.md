/wayfinder 项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}。{{feedback}}

本次需求原文：

{{requirement_body}}

1. 先调用 webxui.wb_requirements_get（project_id={{project_id}}, requirement_id={{requirement_id}}）确认原始需求与附件；不要改写需求正文和附件。
2. 调用 deck_context 确认当前项目工作区，effort 固定用 `{{effort}}`。wayfinder、to-spec 按 deck tracker 的标准流程写入这个 effort：`.scratch/{{effort}}/map.md` 与 `.scratch/{{effort}}/spec.md`。需求阶段**不要**调用 to-tickets，也不要创建实施票；实施票要等 G2 原型确认、spec 复核修复后再拆。
3. 不要写工作台 `spec.json`、`tickets.json`，也不要调用 `wb_tickets_set` / `wb_artifact_put kind=spec`；不要运行 shell 或修改工作台之外的文件。
4. 需要用户回答时，用受控 ```question JSON``` 围栏提问（一轮最多 16 个问题，每个问题一个围栏），本轮所有问题会被工作台合并成一个 Decision 一次提交；不要自己替用户回答。提问后按用户回答继续更新 deck map/spec。
5. wayfinder 路线确定后，继续调用 Skill 工具加载 to-spec，确保 deck 里有 spec.md；没有 spec 时 G1 无法通过。实施票留到 G2 后 spec 复核阶段再拆。
6. 只做需求阶段，不写原型/代码；deck map/spec 写入完成后立即结束回复（回合结束会自动通知 requirement.done）。

架构约束：复杂项目与简单项目共用标准 spk 工程（ADR-0075）：前端工程根是 `webxui/`（Vite + Svelte 5，按项目现有 package.json、app.css 与内置组件样式实现，不凭空引入新的 CSS 框架；页面源 `webxui/pages/*.svelte`、组件 `webxui/components/*.svelte` + `component.json`、宿主模块 SDK `webxui/lib/webxui/`）；根 `src/` 只放 Rust 后端；业务持久化走后端 state 能力，临时 UI 状态用 runes + sessionStorage，交互用标准 Svelte 事件/宿主 SDK；不使用 A2UI/current.json/functionCall/UiStore。Node 只用于构建/预览，运行时不需要 Node；spec/票必须要求标准 Svelte 实现，遵循项目现有样式与组件，不凭空要求新增依赖。
页面交付约束：页面必须保持 WebXUI 编辑器视觉可编辑（根组件 `data-wx-id="root"`、每节点唯一 `data-wx-id`、只用内置组件或原生 HTML/SVG、不 import 项目自定义组件；动态数据用 Svelte 源码内 `let data = $state({...})` 静态对象/数组字面量，不要求单独原型 JSON 数据文件，不强制原型接后端 state）；spec/票必须要求该可往返子集。
