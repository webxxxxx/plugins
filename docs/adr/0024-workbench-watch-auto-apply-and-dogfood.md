# workbench 审批 watch 自动回写与真实 dogfood 发现

## Status

Accepted（2026-12-26；真实宿主 complex 流水线已跑通需求/原型/开发阶段，dogfood-10 全链路 22 节点 succeeded；发布执行与真实模型稳定性限制见正文。后续 code-review 修复见 ADR-0025：gate 否定分支、提问 Decision、自动 resolver、stale 对账、受限安装与按 chat 的步数上限）。

## Context

真实宿主以 `flow run webxui.workbench.pipeline --input '{"project_id":"dogfood-1"}'` 跑流水线时发现：

1. flow 的 `req_chat` 直接调 `agent.chat`，但 flow 没有启动 `wb_agent_execution_watch`；agent 插件自身的
   审批策略会在 `exec` 等工具调用上挂起等待批准，而工作台的安全规则/Decision 映射只有 watch 轮询才生效，
   所以回合卡在第一个 approval_request。
2. 即使手工启动 watch，人工 resolve 审批 Decision 后还需要单独调 `wb_agent_apply_decision` 才会回写
   agent；watch 不消费已解决 Decision，流程会继续卡住。

## Decision

- `wb_agent_execution_watch` 后台循环新增：每轮 `approval_check(apply=true)` 之后，列出本项目
  `source=agent.approval`、`status=resolved` 且 `links.session_id` 等于本执行会话的 Decision；
  对每个（进程内去重）调用 `apply_decision` 回写 agent approve/deny；单个失败不终止 watch。
- 随包 `workbench.pipeline` 在 `req_chat`/`proto_chat`/`dev_chat` 之后增加 `*_watch` 任务节点，
  固定绑定 `webxui.wb_agent_execution_watch@0`，参数为 `project_id`、`execution_id`（来自对应 `*_open`）、
  `interval_ms:250`、`max_rounds:28800`；原 `*_wait` 继续等 agent 回调 signal。
- 工作流随包定义需重新同步（webxui 启动后台线程自动 `flow_def_put`）；旧定义上的旧 run 不热更新。

## 验证

- 真实宿主 dogfood（dogfood-1/dogfood-2，临时清理）：
  - 需求阶段：agent 后台会话经 `agent.chat` 真实模型运行；watch 自动批准安全工具，`exec` 风险工具生成
    `agent.approval` Decision；人工 `wb_decisions_resolve` 后 watch 自动回写，agent 继续直到回合结束；
  - `callbacks → svcd.flow_run_signal` 命中 `req_wait`，flow 从 requirement 推进到 `gate1`，
    `on_pause` 经 `wb_decisions_open` 生成 pending Decision（source=flow.on_pause, gate=G1, wait_id=gate1#1）；
  - 手工清理：cancel 两个 run、清理测试项目/执行记录/工作区、取消注册测试 flow；
  - 注：dogfood-2 的 watch 节点自动启动（无需手工调 watch），但人工审批 Decision 仍由脚本 resolve（UI 审批入口未参与）。
- 单元测试：`agent_execution_watch_applies_resolved_approval_decision`（FakeAgent + 真实 Decision 文件：
  watch 生成/等待 Decision→resolve→watch 自动回写 approve，audit 带 source=decision/decision_id；agent approve 被调用）；
  workbench 测试累计 19 项通过；flow fixture 绑定/节点测试通过。

## 追加：原型阶段 dogfood 通过

- 更新 `req_chat`/`proto_chat` prompt，明确要求 agent 直接调 `webxui.wb_artifact_put` 写
  requirement/spec/prototype 工件（prototype content 为 WebXUI 项目文件对象），不运行 shell；
  避免无关 exec 审批，需求阶段在真实模型中数秒完成。
- 真实 run `run-1798279987530-2`：requirement 阶段零风险审批 → gate1；G1 经 `flow submit`
  推进 → proto_open/proto_chat/proto_watch；agent 写入 prototype 工件（17KB、含 pages/snapshot），
  回合回调用 `prototype.generated` 唤醒 proto_gen_wait；`wb_editor_draft_save` 保存原型 +
  `wb_editor_submit notify{run_id,signal:"prototype.submitted"}` 唤醒 proto_edit_wait；
  proto_read → proto_refine（13 项修复? 实际 fix_count 见日志）→ gate2 启动，on_pause 生成 G2 Decision。
- 发现的限制：flow submit 已推进 gate1，但 workbench 侧 flow.on_pause Decision 仍 pending
  （G1/G2 Decision 与 flow 表单答案未做自动对账）；测试 run/项目已 cancel/清理。

## 仍待完成

- proto 阶段（`proto_chat` 后编辑提交信号、`proto_read` 原型工件、`proto_refine`、G2）与 dev 阶段真实模型
  dogfood 未跑通；`proto_read` 需要的原型工件由 agent 写入的约定尚未在 prompt/工具编排里闭环。
- 真实 store 本地安装与回滚、零依赖 app 导出清单、旧 catalog 包 effect 问题仍待处理。

## 追加：workbench Decision 与 flow 人工节点对账

- `FlowHost` 增加 `submit_run`（PeerFlowHost 经宿主 `svcd.flow_run_submit`；测试 FakeHost 记录提交）。
- `wb_decisions_resolve` 在 Decision 解决后检查 `links.run_id` + `links.wait_id`（flow.on_pause 生成的
  Decision 都带）：肯定答案提交 `{ok:true, answer, feedback}`；否定答案取消旧 run，G1/G2 从
  `start_stage` 起新根 run，G4 只取消（见 ADR-0025，取代原先只提交 `{ok: true|false}` 的映射）；
  提交失败不回滚 Decision，只在结果里附 `flow_submit` 错误。
  普通 Decision（无 run_id/wait_id）不触发 flow 提交。
- 测试 `flow_on_pause_decision_resolve_submits_gate_answer_to_flow`（workbench 20 项通过）。
- 真实宿主 dogfood-4：G1 Decision 经 `wb_decisions_resolve` 解决后返回
  `flow_submit: {attempted:true, ok:true, accepted:true}`，无需手动 `flow submit`；flow 从 gate1 自动
  推进到 proto_open/proto_chat/proto_watch/proto_gen_wait。测试项目/run 已清理。
- 限制：答案到表单映射目前只覆盖 `{ok:boolean}`（本流水线 gate 表单）；通用人工节点表单字段映射
  后续需要 on_pause/form 契约扩展。

## 追加：dogfood-5 原型阶段模型循环与 prompt 加固

- 真实 run `dogfood-5`：需求阶段完成后（artifact/tickets 由模型按 prompt 写入，但本 turn 未产生票据），
  G1 解决自动推进到 proto_chat；原型阶段模型在写原型工件/编辑草稿时进入长循环
  （单 turn 累计约 3.2M tokens、189 个 Decision），未在合理时间内结束；已 cancel run/agent session、
  取消任务并清理项目/工作区。
- 原因观察：模型反复生成/重写大型 WebXUI snapshot，工具调用走审批/Decision 路径后继续重试；缺少
  agent turn token/工具调用预算护栏，长循环会阻塞后台会话与流程。
- 加固：`req_chat` prompt 明确必须写 requirement/spec 工件并至少 3 张票据、完成后立即结束；
  `proto_chat` prompt 限制最多 2 页/最小 snapshot、只写一次、禁止重试重写；`dev_chat` prompt 说明
  `wb_dev_next_ticket/wb_dev_ticket_start/wb_dev_ticket_complete` 票据循环（dev 阶段真实执行未验证）。
- 待办：给 agent/flow 增加 turn 级 token/工具调用上限与超时取消，避免真实模型长循环；
  票据写入与工件写入需要更强的结果校验（flow 在 gate1 前校验 artifact/tickets 非空）。

## 追加：agent 回合模型步数预算

- 历史实现曾在 agent-core `session/run.rs` 写死 `MAX_MODEL_STEPS_PER_TURN = 64`（见后续修复）：
  单用户回合累计模型步数超过上限时以 `CoreError::Model(Protocol("turn exceeded max model steps..."))`
  结束回合（failed 终态，callbacks 按失败路径通知），防止模型因工具结果/审批反复重试进入长循环
  （dogfood-5 曾单 turn 3.2M tokens、189 Decisions）。
- 审查发现该全局上限改变了普通 UI 会话、超出票面范围；ADR-0025 已改为 `agent.chat` 可选
  `max_model_steps`，workbench flow 显式传 64，普通会话缺省不限（agent 167 测试通过）。

## 追加：阶段门禁检查 wb_stage_check

- 新能力 `wb_stage_check {project_id, stage}`：
  - requirement：必须存在 requirement/spec 工件，票据非空且至少一张 todo/doing/blocked；
  - prototype：必须存在 kind=prototype 且 content 含非空 pages 数组的工件；
  - development：票据非空且全部 done。
- 流水线 flow 在 `req_wait` 后插入 `req_check`、`proto_gen_wait` 后插入 `proto_check`、`dev_wait` 后插入
  `dev_check`（固定绑定 `webxui.wb_stage_check@0`），防止模型漏写工件/票据或票据未完成就过门。
- 测试 `stage_check_requires_artifacts_tickets_prototype_and_done_tickets`；workbench 21 项测试通过；
  webxui 重新构建/替换部署，flow 已自动同步（22 个节点）。

## 追加：dev 阶段真实 dogfood（dogfood-7，部分通过 + 门禁失败路径）

- 需求阶段：真实模型写 requirement/spec 工件与 4 张票据，`req_check` 通过后到达 gate1；
- G1 Decision 解决自动 submit，原型阶段真实模型写 prototype 工件，`proto_check` 通过；
  `wb_editor_draft_save` + `wb_editor_submit notify prototype.submitted` 唤醒 `proto_edit_wait`，
  `proto_read/proto_refine` 通过、gate2 生成；G2 Decision 解决自动 submit 进入 dev；
- dev 阶段：真实模型按 prompt 调 `wb_tickets_list` → `wb_dev_ticket_start` →
  `wb_dev_ticket_complete`，完成 T1/T2/T3（T4 为 doing），回合结束后回调 `development.done`
  唤醒 `dev_wait`；`dev_check` 因 T4 未完成而失败，flow 停在 dev_check（没有跳过门禁）。
  dogfood-7 期间 agent 单 turn 使用约 1.2M tokens；dev_chat 回合结束（是否触达 64 步上限/自然结束
  未单独核对），已 cancel run、清理项目/工作区/执行记录。
- 遗留：dev 阶段要完成全部票据（T4）并在 `dev_check` 通过后到达 G3/G4/publish；需要给 dev prompt
  增加更明确的票据完成/提交指引与模型预算配置；flow 目前只看到 `development.done` 信号，未区分
  callbacks 的 `status=failed`，失败也只会在 dev_check 暴露。

## 追加：dogfood-8 与 prompt 调整

- 调整 `req_chat` prompt 要求 2 张带阻塞关系的票据（缩短 dev 循环）；`dev_chat` prompt 强化为
  “必须循环到 wb_tickets_list 全部 done 才能结束，开始某票后不得中途结束”。
- 真实 run `dogfood-8`：需求阶段写 2 票据并通过 req_check → gate1；G1 自动 submit 进入原型；
  原型模型本轮没有写 `kind=prototype` 工件，`proto_check` 正确失败（flow 停在 proto_check），
  未进入 proto_edit_wait/gate2；已取消 run、清理项目/工作区/执行记录。
- 结论：阶段门禁有效拦截模型漏写工件；真实模型输出仍不稳定（dogfood-3 成功、dogfood-5 长循环、
  dogfood-7 T4 未完成、dogfood-8 漏原型工件）；后续需要更强的工具调用/结果校验或确定性 fixture 驱动
  dev 阶段验收，不能把单次模型行为当作稳定测试。

## 追加：dogfood-10 全链路真实闭环通过

- 修复 flow prompt 未提供 project_id：req/proto/dev prompt 用 `$concat` 注入 `{"$from":"/input/project_id"}`
  （此前模型把 workspace 路径当 project_id 导致 wb_artifact_put 失败）。
- 真实 run `run-1798281591263-9`（dogfood-10）**succeeded**，22 个节点全部 succeeded：
  req_open/req_chat/req_watch/req_wait/req_check → gate1 → proto_open/proto_chat/proto_watch/
  proto_gen_wait/proto_check → proto_edit_wait（编辑器 draft+submit notify）→ proto_read/proto_refine →
  gate2 → dev_open/dev_chat/dev_watch/dev_wait/dev_check（T1/T2 全部 done）→ gate3_rule → gate4
  （G4 Decision 答案 publish 经自动 submit 推进成功）。
- 66 个 Decision 全部 resolved（0 pending；大部分为 agent.exec 审批，watch 自动回写；G1/G2/G4 为
  flow.on_pause Decision，resolve 自动 submit flow）；progress：requirement/prototype/development 阶段
  done，release 阶段未 done（G4 人工确认后尚未在 flow 外执行 publish，progress G4 以 release 元数据为准）。
- 测试项目/工作区/执行记录已清理。限制仍保留：真实模型输出偶发不稳定（dogfood-8/9 曾失败，由
  proto_check 拦截）、零依赖 app 清单与旧 catalog effect、远程 store、工作区发布 UI。
