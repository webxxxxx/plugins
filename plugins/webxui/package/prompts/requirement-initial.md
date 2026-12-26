/wayfinder 项目 id 是 {{project_id}}。{{feedback}}

本次是初始需求。必须按 wayfinder 技能规划这次交付，并把工作台当作 tracker：

1. 先用 webxui.wb_artifact_get 读取已有 requirement（若存在）与 spec；若不存在，以项目标题与当前需求为起点。
2. 按 wayfinder 先定 Destination：用 webxui.wb_artifact_put 写 requirement/spec 摘要；需要用户回答时，用受控 ```question JSON``` 围栏提问（一轮最多 16 个问题，每个问题一个围栏），本轮所有问题会被工作台合并成一个 Decision 一次提交；不要自己替用户回答。
3. 不要使用 deck_*，不要写本地 .scratch，不要运行 shell 或修改工作台之外的文件；工作台写入只用 webxui.wb_artifact_put（kind=requirement/spec）与 webxui.wb_decisions_open（需要记录待拍板项时）。
4. wayfinder 路线确定后，继续调用 Skill 工具加载 to-spec，再加载 to-tickets；最终必须用 webxui.wb_artifact_put 写 requirement 与 spec，用 webxui.wb_tickets_set 写至少一张可实现票据（含 id/title/description/blocked_by，status=todo）。
5. 只做需求阶段，不写原型/代码；全部工件与票据写入成功后立即结束回复（回合结束会自动通知 requirement.done）。
