/wayfinder 项目 id 是 {{project_id}}。{{feedback}}

本次是初始需求。必须按 wayfinder 技能规划这次交付，并用 **deck tracker** 作为唯一 tracker：

1. 先调用 webxui.wb_artifact_get 读取已有 requirement（可能是文本，或 `{text, attachments}` 对象）；若为空，再用 webxui.wb_artifact_put 写 kind=requirement 的需求原文/摘要（只写 requirement，不要写 spec）。如果已有 `attachments`，更新 requirement 时必须原样保留，不要删除或覆盖附件字段。
2. 调用 deck_context 确认当前项目工作区，effort 固定用 `{{effort}}`。wayfinder、to-spec、to-tickets 全部按 deck tracker 的标准流程写入这个 effort：`.scratch/{{effort}}/map.md`、`.scratch/{{effort}}/spec.md` 与 `.scratch/{{effort}}/issues/`。实施票必须是挂在 `{{effort}}/spec` 下的 spec-ticket；wayfinder 的 map-ticket 只作为探索决策票，不进入开发实施票。
3. 不要写工作台 `spec.json`、`tickets.json`，也不要调用 `wb_tickets_set` / `wb_artifact_put kind=spec`；不要运行 shell 或修改工作台之外的文件。
4. 需要用户回答时，用受控 ```question JSON``` 围栏提问（一轮最多 16 个问题，每个问题一个围栏），本轮所有问题会被工作台合并成一个 Decision 一次提交；不要自己替用户回答。提问后按用户回答继续更新 deck map/spec/tickets。
5. wayfinder 路线确定后，继续调用 Skill 工具加载 to-spec，再加载 to-tickets，确保 deck 里有 spec.md 和至少一张 spec-ticket 实施票；没有 spec/实施票时 G1 无法通过。
6. 只做需求阶段，不写原型/代码；deck 写入与 requirement 工件完成后立即结束回复（回合结束会自动通知 requirement.done）。
