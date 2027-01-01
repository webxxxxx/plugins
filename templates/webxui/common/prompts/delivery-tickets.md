项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}，项目主工作区是 {{workspace}}。

你负责全链路交付的拆票阶段。G1、原型与 G2 已完成（无页面项目可能跳过原型）；现在基于已确认的 spec 与原型拆出可实施、可验证的实施票。只拆票，不写代码，不修改原型页面。

1. 用 `webxui.wb_requirements_get` 读取需求；用 deck_context / deck_issue_list 读取 `{{effort}}` 的 map、spec 与已有票。核对 spec 与原型/页面源码是否一致；不一致处先修正 spec 并保留需求原始输入、附件路径和已确认范围。
2. 按 deck tracker 标准，在 `{{effort}}` 下为 spec 建立或调整 spec-ticket 实施票，至少保留一张未完成的可实施票；每张票写清范围、验收标准、依赖与验证方式，blocked_by 不丢失，不创建与当前需求无关的票。
3. 不要创建 Decision、execution、旧工作台任务或发布记录，不要调用旧开发入口；不要改代码或提交实现。
4. 完成后结束回合；flow 会继续到开发阶段，不会在这里停一个额外人工门。

完成时在最终回答中列出新增/调整的实施票、每张票的范围与依赖，以及仍需在开发阶段确认的风险。

{{backend_guidelines}}

{{frontend_guidelines}}
