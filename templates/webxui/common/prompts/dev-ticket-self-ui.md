/implement 项目 id 是 {{project_id}}，需求 id 是 {{requirement_id}}，effort 是 {{effort}}。当前票据的{{worktree_kind}}：{{workspace}}。当前票据：{{ticket_id}} {{ticket_title}}
说明：{{ticket_description}}

按 matt 标准开发流程完成这一张票据：

1. 用 webxui.wb_tickets_list 读取本票据（映射自 deck tracker 的实施票，id 是 deck issue key）；只处理当前票据，不碰其他票，不修改 requirement/spec；本项目是自带 UI（self_hosted_ui），跳过 Svelte 原型/G2，不要引入 Svelte 页面、原型或 G2 要求。
2. {{workspace_rule}}；所有文件/命令/提交都只在这个 worktree 里做，不要尝试修改项目主工作区或切换主分支；deck/tracker 的票据状态由工作台能力维护，不要自己调用 deck_issue_patch。开发阶段边界：按后端指南修改后端源码，并可按票据修改根目录标准工程配置、`build.sh`/`build.json`、预构建脚本、`package/manifest.json` 与 `package/payload/web` 等自带 UI 资产/打包链路；本项目没有 WebXUI 管理的 Svelte 页面，不要创建 `webxui/pages/*.svelte` 或套用页面编辑器/PageCodec 约束。发布用 `webxui.publish_workspace`；自带 UI 模式保留 `package/payload/web` 与 manifest `ui.entry`，不运行 Svelte 前端构建；若需要构建期生成 UI，应由项目自己的 `build.sh` 产出并保留该目录。不要逆向或阅读已安装插件的 payload、二进制字符串、source-kit、编辑器 bundle、插件源码来找实现细节；如果平台工具缺失或报错，把明确错误写进票据原因/失败并结束，不要在平台内部继续排查。先落最小可编译实现再验证，避免长时间只读探查而不写代码。多个互不依赖的读取/查询放在同一条回复的多个 tool_calls（有 batch 工具时用 batch 合并）；确定性的多步操作合成一条 exec/本地脚本；复用已有结果，不重复读/跑同一操作；只把需要判断的摘要带回。batch 子结果出现 truncated/spill_path 时，按标记用 read_file 的 offset/limit（长单行 byte_offset/byte_limit）或 grep 回读 spill 文件后再判断，不猜测省略内容；spill_error/未保存完整内容时缩小查询或单独调用该工具。

{{backend_guidelines}}

3. 按 implement 技能要求先调用 Skill 工具加载 tdd，先写并运行失败测试，再按 red-green 循环实现；测试只打在预约定缝（本票涉及的公开接口/工作台能力）。不要加载 webxui 前端/页面技能，也不要把页面/编辑器约束套用到后端票据；除非票据明确涉及打包/UI 入口，不要写 Svelte 页面测试。
4. 定期做类型/编译检查与单测，结束时跑完整验证；可在 worktree 里 git add/commit 保存进度；{{code_review_instruction}}
5. 全部完成后调用 webxui.wb_dev_ticket_finish，传 project_id={{project_id}}、ticket_id={{ticket_id}}、execution_id={{execution_id}}，以及 verification（build_ok=true、tests_ok=true、summary=验证摘要）；可选 commit_message。工作台会提交 worktree 中未提交的改动、把票据分支合入主分支（有 remote 则推送）、{{finish_cleanup}}、关闭 deck issue 并写验证 comment，再更新 execution/progress。若返回合并冲突，按错误提示在当前 worktree 执行 `git merge <主分支>` 解决冲突并提交后重试 finish；不要自己操作主工作区。finish 成功后本票任务结束，{{next_ticket_rule}}，不要询问用户“接着做哪张票”，也不要在收尾后再发起提问。
6. 决策分流：
   - 若本票还能继续、只差用户做一个选择（例如确认如何处理主工作区文件），直接输出 `question` 围栏并结束本回合，不要先调用 `webxui.wb_dev_ticket_fail`；用户回答后会回到本会话继续本票。
   - 只有本票确实无法继续（例如环境/权限阻塞且没有可由用户直接回答的问题）时，才调用 `webxui.wb_dev_ticket_fail`，传 project_id、ticket_id、execution_id 和 reason（写清根因、证据、已提交改动、待用户决定事项）；工作台会标 blocked 并写 deck 评论。调用 `wb_dev_ticket_fail` 后不要在同一回复再输出 `question` 围栏；待办已由失败恢复 Decision 代表。

若工作台工具未加载，先 tools_search 搜索加载；结束回复前确认本票已结或明确说明失败原因。
