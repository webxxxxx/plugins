# workbench 流水线 flow 定义（v1 主线）

## Status

Accepted（2026-12-26，主线票 11；当前交付 flow 定义夹具+注册；线性 happy path 已在真实宿主跑通，见 ADR 0024 的 dogfood-10（22 节点 succeeded）；失败/退回/重开分支限制仍见正文）。**部分被 [ADR-0026](0026-workbench-matt-process-and-concurrent-dev.md) 更新**：需求阶段改为 `req_mode` + `wb_prompt_render` + `req_chat_init/add`（wayfinder / AI 判定）；开发阶段改为 `dev_run`（`wb_dev_run` 后台并发调度）+ `dev_wait`；提示词统一在 `package/prompts/`。节点列表与本 ADR 不同时以 ADR-0026 与 flow 定义为准。

## Context

票 06 已提供 `on_pause`/`/run_id`/per-run 事件信箱；票 07 已提供 workbench 领域能力与
自有 flow 幂等注册/清理机制；票 08/10 已提供 agent 执行器/审批规则与编辑器提交/refine。
票 11 要求在 webxui 包内落地 workbench 自有流水线 flow：四阶段（需求→原型→开发→发布）、
G1/G2/G4 人类门（`on_pause` 建 Decision）、G3 规则门、agent 直调 `chat` + `notify`、
原型编辑等待 `wait.for.signal`、编辑器提交信号与 refine 校验、失败/重开/退回分支与
flow 注册/升级/清理生命周期。

## Decision

1. **随包 flow 定义**：新增 `package/workbench-flows/workbench.pipeline.json`（`flow/2.0`，
   id `webxui.workbench.pipeline`（插件自有 flow 的宿主约定前缀）），由票 07 的 `workbench::sync_directory` 在插件启动时幂等
   同步到宿主（`svcd.flow_def_put`，归属由 S1 记录为 webxui）。
2. **固定 bindings**（应用 flow 不接受客户端绑定）：`webxui.wb_agent_execution_open@0 → webxui`、
   `agent.chat@0 → agent`、`webxui.wb_decisions_open@0 → webxui`、
   `webxui.wb_artifact_get@0 → webxui`、`webxui.wb_editor_refine_check@0 → webxui`。
3. **阶段与门**（线性图，v1 不跨 human/wait 用 subflow）：
   - 需求：`req_open`（wb_agent_execution_open stage=requirement，idempotency_key
     `/run_id-requirement`）→ `req_chat`（agent.chat 直调，notify run_id/signal
     `requirement.done`/key）→ `req_wait`（wait.for.signal `requirement.done`，timeout_secs 7200）
     → `gate1` human，`on_pause` 调 `wb_decisions_open`（stage requirement、gate G1、
     approve/rework 选项、允许自由文本、resolver human/auto=false、run_id 来自 `/run_id`）；
   - 原型：`proto_open` → `proto_chat`（notify `prototype.generated`）→ `proto_gen_wait`
     → `proto_edit_wait`（等编辑器提交信号 `prototype.submitted`，86400s）→ `proto_read`
     （wb_artifact_get prototype）→ `proto_refine`（wb_editor_refine_check，content 来自工件）
     → `gate2` human `on_pause` Decision（stage prototype、gate G2）；
   - 开发：`dev_open` → `dev_chat`（notify `development.done`）→ `dev_wait` → `gate3_rule`
     value 节点（passed=true, source=rule, gate=G3）；
   - 发布：`gate4` human `on_pause` Decision（stage release、gate G4、publish/cancel 选项）；
   - 所有 human gate 都通过 `on_pause` 轻量建 Decision（按 run_id/wait_id 幂等，见票 07），
     重任务留给工作台后台任务；agent 步骤由 flow 直接调 `agent.chat`（带 session_id+notify），
     工作台不包装 chat。
4. **编辑器提交信号**：`wb_editor_submit` 的 `notify` 经 `PeerFlowHost::signal_run` 调
   `svcd.flow_run_signal`（signal 默认 `prototype.submitted`，payload 带 project_id/revision），
   正好命中 `proto_edit_wait`；早到事件由票 06 事件信箱兜底。
5. **注册/清理/升级**：沿用票 07 `wb_flows_register`（内容一致 unchanged；变化时带 revision
   CAS upsert）、`wb_flows_cleanup`（flow_def_delete 清 run）与启动 `package/flows` 同步；
   `flow.def_put` 的权限/归属由 S1 保证（webxui 只能动自有 flow）。

## 验证

- `src/workbench/tests.rs::packaged_pipeline_flow_fixture_declares_stages_gates_and_registers`：
  校验 fixture 的 IR/id、固定 bindings 五项、G1/G2/G4 的 human `on_pause` 指向
  `webxui.wb_decisions_open@0`、G3 value 规则、四个 wait 信号、task 都有 major；用假 FlowHost
  注册得到 upserted，再按目录同步得到 unchanged（幂等）。
- 现有票 07 的 flow 同步/清理测试继续通过。

## 已知限制（未完成部分；需后续票/会话补齐）

- **未用真实 daemon/agent 执行该 flow 的端到端测试**，也未运行 `flow validate` CLI 校验
  整份 fixture（本环境 svcd 构建未启用 flow CLI 子命令）；实际运行前需在启用了 flow 的宿主
  上 validate + 起 run 验证 provider 版本 major/绑定名（插件服务版本 0.3.x → major 0）。
- 失败/重试/交给 AI/退回/取消分支、`when` + `node.skipped` 重开/新根 run、对账补建 Decision、
  原型取消/stale、G1/G2 的 rework 分支跳转、gate skip 逻辑未写入 fixture/未测试；当前图是
  线性 happy path（门答案目前仅记录 Decision，flow 不因 rework/cancel 选择分支）。
- flow 升级/卸载清理的宿主自动触发仍未接（当前靠能力/启动同步）；`provider_changed`/触发器
  默认停用由宿主能力保证，未在本票单独验证。
- `wb_agent_execution_open` 的 idempotency key 用字符串拼接表达式（`$concat`），需在真实
  宿主验证表达式与 provider 绑定解析；G3 规则尚未真正校验测试/构建结果（票 12）。

## 修订（2026-12-26）：随包 flow 自注册仍是过渡方案

宿主目前只对复合应用的 `manifest.flows[]` 做安装期自动装载；普通插件（如 webxui）的随包 flow 仍由插件在启动后用后台线程调用 `svcd.flow_def_put` 同步并重试，`package/workbench-flows/` 这个非标准目录也是为该绕行保留的。目标是由宿主在安装/启动阶段读取并登记普通插件的随包 flow；在接线前，插件侧自注册与重试应视为竞态补丁，不应被其他插件照抄为生命周期标准。
