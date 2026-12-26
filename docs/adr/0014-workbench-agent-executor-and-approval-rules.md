# workbench agent 执行器与安全默认审批规则

## Status

Accepted（2026-12-26，主线票 08）。

## Context

flow 需要直接调用 `agent.chat`（带 `session_id` + `notify`）执行需求/原型/开发任务；
工作台只负责执行记录、按 `session_id` 的审批/状态观测、内置安全默认批准规则与 Decision
桥，不包装 chat、不做执行队列或控制轮询、不切 active。agent 侧 S4（ADR-0012）已经提供
`session_new active=false`、`chat{session_id,notify}`、`pending_approvals`/`pending_interactions`、
`approve{session_id,remember}`、`session_status`。

## Decision

1. **agent 宿主接缝**：`AgentHost` trait（`call(capability, arguments)`）；生产实现
   `PeerAgentHost` 走插件桥 `agent.*`；`NoopAgentHost` 用于测试；`Workbench::with_agent`
   允许注入假宿主。`Workbench` 持有 `Arc<dyn AgentHost>` 与现有 `BackgroundRuntime`，
   可 `Clone` 供后台任务闭包使用。
2. **执行记录**：`<plugin data>/workbench/executions/<id>.json`（可重建索引/执行记录属于
   允许放 data 的形态）。`wb_agent_execution_open {project_id, stage?, ticket_id?,
   purpose?, session_id?, idempotency_key?}`：
   - `idempotency_key` 生成稳定 `exec-<hash>`，重复调用直接返回已有记录（`created:false`）；
   - 未给 `session_id` 时先 `agent.project_open {path: 工作区}` 登记 agent 项目，再
     `agent.session_new {project, active:false}` 建后台会话；返回 `{execution, created}`；
   - 不给 flow 发 prompt（flow 自己调 `agent.chat`）。
   `wb_agent_execution_get` 按 `execution_id` 或 `session_id` 读记录，并调 `session_status`、
   `pending_approvals`、`pending_interactions`（只读，不切 active、不全量 transcript）。
3. **内置安全默认审批规则**（`agent_rules.rs`，不提供用户规则编辑器）：
   - 自动批准：只读工具清单（read/list/search/preview/status/state/会话/任务读取等）；
     工作区内普通写文件工具（write/edit/create/save/patch/append/str_replace，路径词法规范化
     后必须位于工作区根内，拒绝 `..` 逃逸与外部绝对路径）；
   - 转 Decision：工作区外写入、删除/破坏性（delete/remove/unlink/rm）、命令执行
     （run/exec/shell/bash/command/terminal）、网络/下载/安装、git push/远端、
     凭据/环境/系统配置、无法判定的工具；
   - 规则命中/转待办/人工批准都写执行记录 `approval_audit`（rule_id、tool_name、
     tool_call_id、session_id、stage、ticket_id、decision、source、revision、at_ms、参数摘要）。
4. **审批检查与 Decision 桥**：`wb_agent_approval_check {project_id, execution_id|session_id,
   apply?}` 轮询 `pending_approvals`：
   - 自动批准项（apply=true）调 `agent.approve {session_id, tool_call_id, decision:"approve",
     remember:false}`；
   - 不安全项先按 `(session_id, tool_call_id, status=pending)` 查已有 Decision，避免重复；
     没有且 apply=true 时调 `wb_decisions_open` 建 `approve/deny` 二选一 Decision
     （`source:"agent.approval"`，links 带 session/tool_call/stage/ticket）；
   - `wb_agent_apply_decision {project_id, decision_id}` 把已解决的 Decision 答案
     （仅 approve/deny）回写 `agent.approve` 并写审计；其他答案拒绝；
   - `wb_agent_approve` 提供人工 `approve/deny`（带 `remember`、rationale），按
     `session_id` 寻址并写审计。`remember` 只记入执行记录且带当前工作区 revision；
     下次检查/审批检查时 revision 变化即清空失效（agent 侧 remember 由工作台通过
     “一票/一修订一后台会话”约束；当前 agent 无清 remembered 的接口，见限制）。
5. **后台审批轮询**：`wb_agent_execution_watch {project_id, execution_id, interval_ms?,
   max_rounds?}` 用 `BackgroundRuntime` 提交 `workbench.approval-watch` 任务（idempotency
   key `watch:<execution_id>`），每轮执行 `approval_check(apply=true)` + `execution_get`，
   会话空闲且无待审批即 `stopped:"idle"`；取消/达上限/异常返回对应状态；能力立即返回
   `{accepted:true, task_id, state}`，不占能力线程、页面关闭仍运行。
6. **事件**：执行打开/审批检查通过 `notifications/message` 发 `workbench/event`
   （`agent.execution.opened` / `agent.approval.checked`，带 project_id/session_id/
   execution_id/results），供后续 UI 票消费；事件只是通知，不是事实源。

## 兼容性

- 不修改 agent 插件代码/能力；只按 S4 已落地的能力调用，manifest 能力追加 6 个 `wb_agent_*`。
- 执行记录在插件 data，可删可重建（记录丢失不影响工作区事实）；工作区修订仍由票 07
  的 store 负责。
- 测试用假 `AgentHost`，不依赖真实 agent 进程/模型。

## 验证

`src/workbench/tests.rs` 新增 4 项（假 AgentHost + 真实文件系统/后台任务）：
- open 走 project_open + session_new(active=false)、同 key 幂等、get 返回 session_status/pending；
- 安全读/工作区写自动批准，外部写/命令转 Decision、重复检查不重复建 Decision、
  Decision resolve 后 apply 回写 deny 并审计；
- 人工 approve remember 记录与工作区 revision 变化后失效；
- 后台 watch 任务 accepted+task_id、自动批准后 idle 完成、审计可查。
workbench 共 12 项测试通过；webxui 全量（票 07 的 149 项 + 本次新增）通过。

## 已知限制（后续票处理）

- `remember` 的 agent 侧持久授权无法通过当前 agent 能力清除；工作台按 revision 清理本地
  记录并依赖“修订变化换新会话”，后续如需强制撤销可在 agent 加清 remembered 能力。
- 审批轮询超时与 agent 300s 自动拒绝的竞争只在 watch 结果/审计中体现，没有额外重试动作；
  Decision 关闭/重开与 flow 写回在票 11。
- 只实现执行打开/观测/审批与 Decision 桥；prompt 构造、票据循环、TDD 验证、Workspace
  git 提交执行等在票 12；UI 在票 09。
