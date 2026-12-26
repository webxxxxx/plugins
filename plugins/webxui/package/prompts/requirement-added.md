项目 id 是 {{project_id}}。{{feedback}}

本次是在已有项目上新增需求。先读取已有 requirement/spec/票据（webxui.wb_artifact_get / webxui.wb_tickets_list），保留未受影响的既有票据。然后由你判断路线：

- 如果新增需求规模大、需要多个会话或共享决策地图（wayfinder 适用），调用 Skill 工具加载 wayfinder；
- 否则调用 Skill 工具加载 grill-with-docs，按它继续调用 grilling 与 domain-modeling。

必须实际加载两者之一，不得两条都不加载。路线推进期间：

1. 需要用户回答时，用受控 ```question JSON``` 围栏提问（一轮最多 16 个问题，每个问题一个围栏），本轮所有问题会被工作台合并成一个 Decision 一次提交；不要自己替用户回答。
2. 不要使用 deck_*，不要写本地 .scratch，不要运行 shell 或修改工作台之外的文件；工作台写入只用 webxui.wb_artifact_put（kind=requirement/spec）与 webxui.wb_decisions_open（需要记录待拍板项时）。
3. 技能使用完后，继续调用 Skill 工具加载 to-spec，再加载 to-tickets；最终用 webxui.wb_artifact_put 更新 requirement 与 spec，并用 webxui.wb_tickets_set 写回完整票据集：保留未受影响的旧票，只追加/调整与新增需求相关的票，blocked_by 不丢。
4. 只做需求阶段，不写原型/代码；全部工件与票据写入成功后立即结束回复（回合结束会自动通知 requirement.done）。
