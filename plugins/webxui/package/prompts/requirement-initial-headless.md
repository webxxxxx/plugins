/wayfinder 项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}。{{feedback}}

本次需求原文：

{{requirement_body}}

1. 先调用 webxui.wb_requirements_get（project_id={{project_id}}, requirement_id={{requirement_id}}）确认原始需求与附件；不要改写需求正文和附件。
2. 调用 deck_context 确认当前项目工作区，effort 固定用 `{{effort}}`。wayfinder、to-spec 按 deck tracker 的标准流程写入这个 effort：`.scratch/{{effort}}/map.md` 与 `.scratch/{{effort}}/spec.md`。需求阶段**不要**调用 to-tickets，也不要创建实施票；本项目是无页面应用（headless），跳过原型/G2，实施票在 spec 复核修复后再拆。
3. 不要写工作台 `spec.json`、`tickets.json`，也不要调用 `wb_tickets_set` / `wb_artifact_put kind=spec`；不要运行 shell 或修改工作台之外的文件。
4. 需要用户回答时，用受控 ```question JSON``` 围栏提问（一轮最多 16 个问题，每个问题一个围栏），本轮所有问题会被工作台合并成一个 Decision 一次提交；不要自己替用户回答。提问后按用户回答继续更新 deck map/spec。
5. wayfinder 路线确定后，继续调用 Skill 工具加载 to-spec，确保 deck 里有 spec.md；没有 spec 时 G1 无法通过。实施票留到 spec 复核阶段再拆。
6. 只做需求阶段，不写原型/代码；deck map/spec 写入完成后立即结束回复（回合结束会自动通知 requirement.done）。

无页面应用约束：本项目不创建或修改 `webxui/pages/*.svelte`，不要求默认首页、原型页面、G2 或页面验收项，不要调用原型页面工具。spec 和后续实施票只围绕 Rust 后端、数据表/接口、state 持久化、必要的前端壳构建与发布验收。标准 spk 工程和 `webxui/` 前端壳保持可构建，不凭空要求新增依赖。
