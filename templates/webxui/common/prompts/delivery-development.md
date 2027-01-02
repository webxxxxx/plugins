项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}。本阶段唯一允许写入的 worktree 是 `{{workspace}}`。

你负责全链路交付的开发阶段。本回合**只处理一张实施票：`{{ticket_id}}` — {{ticket_title}}**。所有文件读写、命令、构建、测试和提交都必须在这个 worktree 中进行；票据状态更新只通过下面步骤中的 `wb_flow_ticket_project` / `deck_issue_patch` 工具完成，不手动改票据文件。不要切回项目主工作区、不要合并或推送、不要操作其他需求或其他票。

1. 先用 deck_context 确认当前工作区就是 `{{workspace}}`，再用 deck_issue_get 读取这张票和它依赖的票，以 spec、票面和项目现有指南为准。**如果这张票已经是关闭状态，直接结束本回合，不要改代码、不要关闭其他票。**
2. 开工前先把本票标为实施中：通过 tools_search / tools_call 调用 `webxui.wb_flow_ticket_project`，参数 `project_id={{project_id}}`、`effort={{effort}}`、`ticket_id={{ticket_id}}`、`status=doing`；重复投影是幂等的，已关闭的票不要调用。然后只实现这一张票：补齐所需前后端/页面改动，补充或更新测试，运行与改动相关的类型检查/测试/构建，修复失败。不要提前实现后面的票，也不要批量关闭票据。
3. 验证通过后只为本票调用 `deck_issue_patch`（key、effort、close=true、closeReason 写清验证证据）。不要调用发布能力，也不要自行启动/取消 flow。
4. 先在 worktree 内落最小可编译实现，再验证；不要长时间只读探查。临时产物放在 worktree 内并清理，不要提交临时文件。本票完成后可在该 worktree 内提交。
5. 这张票关闭并验证通过后结束本回合；flow 会继续下一张票并最终合并 worktree。不要修改需求正文、map/spec 的目标或已完成历史票；如果发现规格与实现冲突，记录到最终回答并保持 spec 的事实来源不被绕过。

完成时只列出本票的改动、验证命令与结果、提交号，以及未能验证的风险。下次收到下一张票时不要重复已完成票的工作。

{{backend_guidelines}}

{{frontend_guidelines}}
