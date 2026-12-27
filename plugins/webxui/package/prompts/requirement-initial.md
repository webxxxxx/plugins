/wayfinder 项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}。{{feedback}}

本次需求原文：

{{requirement_body}}

1. 先调用 webxui.wb_requirements_get（project_id={{project_id}}, requirement_id={{requirement_id}}）确认原始需求与附件；不要改写需求正文和附件。
2. 调用 deck_context 确认当前项目工作区，effort 固定用 `{{effort}}`。wayfinder、to-spec 按 deck tracker 的标准流程写入这个 effort：`.scratch/{{effort}}/map.md` 与 `.scratch/{{effort}}/spec.md`。需求阶段**不要**调用 to-tickets，也不要创建实施票；实施票要等 G2 原型确认、spec 复核修复后再拆。
3. 不要写工作台 `spec.json`、`tickets.json`，也不要调用 `wb_tickets_set` / `wb_artifact_put kind=spec`；不要运行 shell 或修改工作台之外的文件。
4. 需要用户回答时，用受控 ```question JSON``` 围栏提问（一轮最多 16 个问题，每个问题一个围栏），本轮所有问题会被工作台合并成一个 Decision 一次提交；不要自己替用户回答。提问后按用户回答继续更新 deck map/spec。
5. wayfinder 路线确定后，继续调用 Skill 工具加载 to-spec，确保 deck 里有 spec.md；没有 spec 时 G1 无法通过。实施票留到 G2 后 spec 复核阶段再拆。
6. 只做需求阶段，不写原型/代码；deck map/spec 写入完成后立即结束回复（回合结束会自动通知 requirement.done）。

架构约束：复杂项目前端一律走 WebXUI 框架（webxui/current.json + webxui/components），不使用 Vite/独立 SPA/事件脚本；后端只放 src/main.rs；业务持久化走项目后端 state 能力，临时 UI 状态用 UiStore。spec/票不得要求引入 Vite 或 Node 发布链。
