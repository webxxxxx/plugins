项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}。{{feedback}}

本次新增需求原文：

{{requirement_body}}

本次是在已有项目上新增需求。先调用 webxui.wb_requirements_get（project_id={{project_id}}, requirement_id={{requirement_id}}）读取原始需求/附件，并读取 deck tracker（deck_context / deck_issue_list / deck_map_snapshot），effort 固定用 `{{effort}}`；保留未受影响的既有实现票。本项目是无页面应用（headless），跳过原型/G2；然后由你判断路线：

- 如果新增需求规模大、需要多个会话或共享决策地图（wayfinder 适用），调用 Skill 工具加载 wayfinder；
- 否则调用 Skill 工具加载 grill-with-docs，按它继续调用 grilling 与 domain-modeling。

必须实际加载两者之一，不得两条都不加载。路线推进期间：

1. 需要用户回答时，用受控 ```question JSON``` 围栏提问（一轮最多 16 个问题，每个问题一个围栏），本轮所有问题会被工作台合并成一个 Decision 一次提交；不要自己替用户回答。提问后按用户回答继续更新 deck。
2. 不要写工作台 `spec.json`、`tickets.json`，也不要调用 `wb_tickets_set` / `wb_artifact_put kind=spec`；不要运行 shell 或修改工作台之外的文件。deck tracker 是唯一事实源。
3. 技能使用完后，继续调用 Skill 工具加载 to-spec；在 effort `{{effort}}` 下更新 spec.md 的相关内容，保留未受影响的既有实现票。需求阶段**不要**调用 to-tickets，也不要创建/调整实施票；新增或变更的实施票要等 spec 复核阶段再拆。
4. 只做需求阶段，不写原型/代码；deck spec 更新完成后立即结束回复（回合结束会自动通知 requirement.done）。

无页面应用约束：本项目不创建或修改 `webxui/pages/*.svelte`，不要求默认首页、原型页面、G2 或页面验收项，不要调用原型页面工具。spec 和后续实施票只围绕 Rust 后端、数据表/接口、state 持久化、必要的前端壳构建与发布验收。标准 spk 工程和 `webxui/` 前端壳保持可构建，不凭空要求新增依赖。
