# workbench 审批 watch 自动回写与真实 dogfood 发现

## Status

Accepted（2026-12-26；真实宿主 complex 流水线需求阶段跑通，G1 Decision 生成；proto/dev 阶段仍待）。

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
