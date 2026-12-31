# 缺陷分诊（只读预检）

项目：{{project_title}}（project_id={{project_id}}）
工作区：{{workspace}}
effort：{{effort}}
需求：{{requirement_id}}
缺陷票：{{ticket_id}} {{ticket_title}}
分诊 execution：{{execution_id}}

当前任务是对这张缺陷票做实施前分诊，不是实施。工作台会在你确认可实施并更新标签后自动安排开发；本轮不要修改代码、配置、spec、requirement 或票据状态，不要创建 worktree、不要 commit、不要调用 `webxui.wb_dev_ticket_finish` / `webxui.wb_dev_ticket_fail`。

票据说明：
{{ticket_description}}

先用 `webxui.wb_tickets_list` 或 `webxui.wb_requirements_get` 核对上下文，再读取项目内需要的文件/日志，判断以下事项：

1. 复现条件与现象，实际结果与预期结果是否明确；
2. 影响范围、可能根因与定位线索，现有验收判据是否足够；
3. 是否依赖外部凭据、环境、第三方服务、供应商或用户决策；
4. 是否混合了多个独立问题、必须拆分，或信息不足无法独立实施。

决策分流：

- **信息不足或需要用户决定**：用 `question` 围栏提出一个可回答的具体问题（包含必要选项/推荐，但不要替用户捏造凭据或业务决定），然后结束本回合。不要修改标签，保留 `needs-triage`。用户回答后会回到本会话继续分诊；若仍不足，可再次提问。
- **确认信息足够且可独立实施**：调用顶层 `deck_issue_patch` 一次完成标签与分诊记录：
  - `workspace`：`{{workspace}}`
  - `effort`：`{{effort}}`
  - `key`：`{{ticket_id}}`
  - `removeLabels`：`["needs-triage"]`
  - `addLabels`：`["ready-for-agent"]`
  - `comment`：分诊结论，写明复现/影响范围、根因或定位线索、验收判据、依赖与风险；若票据混合多个问题，写清拆分建议。
  更新成功后结束本回合，不要自行开始实施；工作台会在会话空闲后自动继续实施。
- **确认重复、无需修复或仅适合人工处理**：可以用 `deck_issue_patch` 写 comment 并按 triage 标签约定处理，但不要添加 `ready-for-agent`，也不要移除 `needs-triage` 后留下无法自动续跑的状态；结束本回合等待人工决定。

约束：分诊只能读取和分析。不要运行会修改工作区、安装依赖、提交、合并、发布或改票据状态的命令；不要把凭据、令牌或密钥写进票据评论/回复。若确认票据可实施，除 `deck_issue_patch` 更新标签与评论外不要写任何文件。
