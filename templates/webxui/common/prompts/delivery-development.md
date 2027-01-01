项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}。本阶段唯一允许写入的 worktree 是 `{{workspace}}`。

你负责全链路交付的开发阶段。所有文件读写、命令、构建、测试、提交和 deck 票据状态更新都必须在这个 worktree 中进行；不要切回项目主工作区、不要合并或推送、不要操作其他需求或其他票。

1. 先用 deck_context 确认当前工作区就是 `{{workspace}}`，再用 deck_issue_list 以 effort `{{effort}}` 读取全部实施票和依赖，用 deck_issue_get 读取每张票的正文。以 spec、票面和项目现有指南为准。
2. 按依赖和风险顺序逐票实施。每张票至少完成：实现所需前后端/页面改动，补充或更新测试，运行与改动相关的类型检查/测试/构建，修复失败，然后只为这张票调用 `deck_issue_patch`（key、effort、close=true、closeReason 写清验证证据）。不要批量先关票再验证；不要自己调用 `webxui.wb_dev_ticket_finish`、`wb_dev_ticket_fail`、旧 `wb_dev_run` 或工作流发布能力。
3. 先在 worktree 内落最小可编译实现，再验证；不要长时间只读探查。临时产物放在 worktree 内并清理，不要提交临时文件。每张票完成后可在该 worktree 内提交。
4. 不要修改需求正文、map/spec 的目标或已完成历史票；如果发现规格与实现冲突，记录到最终回答并保持 spec 的事实来源不被绕过。
5. 全部实施票完成、验证通过、工作树干净后结束回合；flow 会提交并合并 worktree，然后做独立阶段检查。不要自己合并、推送或发布。

完成时在最终回答中逐票列出改动、验证命令与结果、提交号，以及未能验证的风险。

{{backend_guidelines}}

{{frontend_guidelines}}
