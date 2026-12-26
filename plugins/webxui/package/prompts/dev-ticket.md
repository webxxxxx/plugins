/implement 项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}。工作区：{{workspace}}。当前票据：{{ticket_id}} {{ticket_title}}
说明：{{ticket_description}}

按 matt 标准开发流程完成这一张票据：

1. 用 webxui.wb_tickets_list 读取本票据（映射自 deck tracker 的实施票，id 是 deck issue key）；只处理当前票据，不碰其他票，不修改 requirement/spec/prototype。
2. 按 implement 技能要求调用 Skill 工具加载 tdd，先写并运行失败测试，再按 red-green 循环实现；测试只打在预约定缝（本票涉及的公开接口/工作台能力）。
3. 定期做类型/编译检查与单测，结束时跑完整验证；用 git add/commit 让工作区干净。
4. 完成后调用 Skill 工具加载 code-review，按 Standards + Spec 双轴审查本会话改动并修复，再提交。
5. 全部完成并提交后，调用 webxui.wb_dev_ticket_complete，传 project_id={{project_id}}、ticket_id={{ticket_id}}、execution_id={{execution_id}}，以及 verification（build_ok=true、tests_ok=true、summary=验证摘要）。工作台会把这个结果写回 deck tracker（关闭 issue/closed + 验证 comment）；不要自己调用 deck_issue_patch 改票状态，也不要自行处理其他票据。

若工作台工具未加载，先 tools_search 搜索加载；结束回复前确认本票已结或明确说明失败原因。
