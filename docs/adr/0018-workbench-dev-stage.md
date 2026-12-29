# 开发阶段票据驱动与验证（v1 主线）

## Status

Accepted（2026-12-26，主线票 12；票据循环/验证门槛已落领域能力，模板构建调用与受限未签名安装权限未接线，见限制）。**部分被 [ADR-0026](0026-workbench-matt-process-and-concurrent-dev.md) 更新**：幂等键改为 `dev:<ticket_id>`（不再带 revision）、提示词改为随包 `package/prompts/dev-ticket.md`（加载 matt `implement`/`tdd`/`code-review`）、开发调度改为 `wb_dev_run` 并发启动已解锁票据且一票一会话。旧正文中的 `dev:<ticket_id>:<revision>`、旧 TDD prompt 与单 `dev_chat` 会话口径以 ADR-0026 为准。**票据存储部分被 [ADR-0027](0027-workbench-deck-tracker-single-source.md) 取代**：票据来自 deck tracker 映射，不再有工作台 `tickets.json`；`wb_dev_ticket_start/complete/fail` 写回 deck issue。完成时仍需工作区干净。

## Context

流水线进入开发阶段后要按票据（含阻塞边）blockers-first 推进：默认一票一会话、tracer-bullet
先做；要求 TDD（先失败测试再实现）；票完成需要验证与变更集提交；失败要产生可重试/AI/退回/取消
的 Decision。票 08 已提供 agent 执行记录与审批；票 07 提供票据工件与工作区修订；S1 默认未向
webxui 开放 `svcd.install`。

## Decision

1. **票据循环能力**（`workbench/dev.rs`，4 个新 `wb_dev_*`）：
   - `wb_dev_next_ticket {project_id}`：按 `tickets.json` 计算 done 集合，返回第一张 `todo` 且
     所有 blocked_by 已 done 的票据（blockers-first），没有则为 null。
   - `wb_dev_ticket_start {project_id, ticket_id}`：票据 must 为 todo/doing 且（todo 时）阻塞满足；
     doing 保持幂等；然后以 `idempotency_key = dev:<ticket_id>:<workspace revision>` 调
     `agent::execution_open`（stage development、ticket_id）创建后台会话执行记录，票据置 doing
     （一次工作区修订）；返回票据、执行记录、以及包含工作区路径/票据说明/TDD 要求/不要自行
     结票的 **开发 prompt** 和 `agent_call_hint {capability:"chat", arguments:{session_id,prompt}}`
     （flow 仍直接调 `agent.chat`，工作台不包装 chat）。
   - `wb_dev_ticket_complete {project_id, ticket_id, execution_id?, verification}`：要求
     `verification.build_ok` 与 `tests_ok` 均为 true（否则明确失败）；工作区若为 git repo 且
     `git status --porcelain` 非空则拒绝（变更集必须先提交）；票据必须是 doing；更新票据为
     done（description 写入验证信息/完成时间）并生成修订；若带 execution_id 则把执行记录标
     completed 并写入 verification；返回 progress 投影。
   - `wb_dev_ticket_fail {project_id, ticket_id, execution_id?, reason}`：已完成票据拒绝；票据置
     blocked；执行记录（若有）标 failed + error；创建 `agent.failure` 的 pending Decision（选项
     retry / ai / back / cancel，允许自由文本，links 带 ticket_id/session_id/stage=development），
     返回 Decision 与修订。
2. **TDD 提示**：由 `dev_prompt` 统一生成，要求先写/运行失败测试再实现、只改当前票据范围、
   保持工作区可提交、不改需求/规格/原型、不自行结票；技能目录加载由票 14 引导接线。
3. **工作区干净判定**：`store` 为 complex 项目生成 `.gitignore`
   （`.workbench/revision.json/index.json/editor-draft.json`、`target/`），避免修订/派生元数据
   被 git 跟踪导致「永远有未提交改动」；票据/工件/Decision 写入仍各自 commit。
4. **失败审计**：失败原因写入 Decision question 与执行记录 error；决策来源区分 `agent.failure`
   与人工/审批；no Bug 子系统、no worktree/AI 合并（v1 边界）。

## 验证

- `src/workbench/tests.rs::dev_stage_selects_ready_ticket_requires_tdd_verification_and_handles_failure`
  （假 AgentHost + 真实文件系统/git）：
  - blockers-first 选票 a（b 被 a 阻塞）；start a 创建后台会话执行记录、prompt 含 TDD/工作区路径、
    `agent_call_hint` 带 session_id；
  - `tests_ok=false` 拒绝；制造未提交文件时拒绝；清理后 build_ok+tests_ok 通过，执行记录 completed、
    进度 done=1；
  - 下一张票 b ready；start b 后 fail 得到 blocked + `agent.failure` Decision 且选项为
    retry/ai/back/cancel、links.ticket_id=b；session_new 均 active=false。
- workbench 测试累计 16 项通过；manifest 能力一致性通过（112 项）。

## 已知限制（未完成；需后续接线）

- **模板构建/校验（template.build）未在开发阶段调用**：当前完成门槛依赖调用方（flow/执行器）
  传入 `verification`；未实现真实组件工程构建/测试以及自动把失败转 Decision 的端到端链路。
- **S1 受限未签名本地安装权限未实现**：webxui 仍未获 `svcd.install` 授权（bridge 权限表未改），
  无本地未签名安装验证能力/审计；需在 plugin-manager 增加工作区根/构建产物作用域的安装权限
  与测试。
- **flow 集成未接线**：票 11 的流水线 flow 尚未调用 `wb_dev_next_ticket/start/complete/fail`
  形成票据循环与失败分支；G3 尚未真正以构建/测试结果判定。
- agent 记忆技能/预设绑定、tracer-bullet 优先策略（当前只按阻塞边与文件顺序）、票据并发写
  串行锁、取消/重启后的执行记录对账、AI 修复会话启动未实现。
- 现有 agent 审批/remember 边界与票 08 相同（修订变化换新会话）。

## 后续更新：失败恢复 Decision 标题与原因分离（ADR-0130）

- 本 ADR 第 4 条“失败原因写入 Decision question”已被 ADR-0130 更新：完整 reason 保留在 `question_reason`、execution error 和 deck 评论；Decision 的 `question` 改为短标题“票据 {ticket_id} 失败：如何处理？”，待用户回答的 Agent question 标题可在单条时用于展示标题。失败恢复选项 retry/ai/back/cancel 与执行/flow 语义不变。
