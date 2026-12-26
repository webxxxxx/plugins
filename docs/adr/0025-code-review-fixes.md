# code-review 修复：gate 分支、agent 提问 Decision、自动 resolver、stale 对账、受限安装与前端规范

## Status

Accepted（2026-12-26；delivery-workbench-v1 主线两轴 `/code-review` 修复，票 15）。**部分被 [ADR-0026](0026-workbench-matt-process-and-concurrent-dev.md) 更新**：agent 提问由“每个 question 围栏一个 Decision”改为“一轮全部未答 question 聚合为一个 Decision、一次回写”；确认 `wb_prompt_render` 统一管理 flow/开发提示词；开发流改为 `wb_dev_run` 并发一票一会话。

## Context

对 `plugins`（`8616348^..9788c44`）与 `plugin-manager`（`be77da79..3e2ab230`）做 Standards + Spec 两轴审查，发现 3 项硬违规、5 项判断项与 9 项 Spec 问题：

- 实现错误：G1/G2/G4 的退回/暂不发布被映射成 `{ok:false}` 后 human 节点忽略并继续推进；`wb_editor_submit` 在无草稿、直接传 `content` 时跳过 base 检查；`svcd.job_*` 桥调用绕过审计。
- 缺失能力：agent 提问没有变成 Decision/回写 `chat.interaction_responses`；无 `wb_decisions_suggest` 与 `auto=true` 自动定案；无工件 stale 传播、影响清单、flow 对账/取消重开；webxui 受限未签名安装权限未落地；发布元数据缺产物 hash/previous_release。
- 范围：agent-core 全局 64 步上限改变了普通 UI 会话，超出票面范围。
- 规范：注释语言、死代码、审计参数数据团、flow 归属重复检查、工作台前端硬编码 token/路由/重复文案/视图控制器混层。

## Decision

### 宿主（plugin-manager）

- `permissions::audit` 改为 `AuditEvent` 结构体；`svcd.job_*` 桥调用在派发前写审计（owner 隔离保持原语义，不加权限门）；删除 bridge 中不可达的第二个 job_* match 分支。
- `allowed_for("webxui", ...)` 加入 `svcd.install`，同时新增 `install_allowed(paths, arguments, allow_insecure)`：必须 `allow_insecure_install=true`，`path` 可 canonicalize 且位于 `<data>/catalog`、`<data>/plugins/webxui/data` 或 webxui 工作台注册的 workspace 根内。桥与 flow target 共用同一判定并分别审计（`bridge_install_*` / `flow_install_*`）。Admin 其它工具仍拒绝。`check_bindings` 允许 webxui 的 `svcd.install` target（运行期再按路径判定）。
- 抽取 flow 归属检查 helper（`flow_owned_by`、`deny_flow`、`audit_flow_denial`），并修正中文注释。

### 工作台（webxui）与 agent

- **门分支**：`wb_decisions_resolve`/自动定案对肯定答案提交 `{ok:true, answer, feedback}`；否定答案不再提交 `ok:false`，而是取消旧 run；G1/G2 退回从 `start_stage`（`requirement`/`prototype`）起新根 run，`feedback` 带入 prompt；G4 暂不发布只取消不重启。flow 增加 `start` 节点与 `when` 条件边；`start_stage` 可跳过前序阶段，gate1/gate2 的推进边要求 `out.ok == true`。`wb_editor_submit` 强制要求 `base_revision`（显式或草稿携带）并 CAS。
- **agent 提问 → Decision**：新增 `wb_agent_interaction_check`，按 session + interactionId + sourceMessageIndex 幂等建 `source=agent.question` 的 Decision（记录 `interaction_kind/id/source_message_index/multiple`）。`wb_agent_apply_decision` 对提问 Decision 走 `agent.chat {prompt:"", interaction_responses:[...]}`，按 decision 写 `interaction_audit` 去重；watch 同时检查审批与提问、回写两类 Decision，并把待答交互计入“未空闲”条件。
- **自动 resolver**：`wb_decisions_suggest` 返回调用方提供的 `ai_recommendation` 或 rule 的 `default_option/preferred`；`open` 在 `resolver.auto=true` 且有建议时直接定案并写 source/rationale/confidence 审计；无建议/无法解析时保持 pending。自动定案的 flow Decision 也立即对齐 submit/取消重启。
- **stale 与对账**：工件按 `requirement→spec→prototype→dev→release`（可用 `depends_on` 覆盖）建依赖图；上游内容变化把已存在的下游标 `stale`、`stale_by`，下游重写清除自身 stale 并继续传播。新增 `wb_artifacts_graph`（节点/边/可选 kind 的影响清单）与 `wb_artifacts_reconcile`（按 stale 最早阶段取消同项目活跃 run 并从 `start_stage` 重启；`restart=false` 只取消）。
- **发布元数据**：`releases/<version>.json` 增加 `previous_release`、`releasedAt`、`gitHead`（`sourceRevision` 保留）和组件的 `sha256`。
- **步数上限收窄**：移除 agent-core 编译期全局 64 步上限；`agent.chat` 新增可选 `max_model_steps`，缺省不限；workbench flow 三次 `agent.chat` 显式传 64。普通 UI 会话行为不变。

### 前端与规范

- `workbench.css` 只使用 `--wx-*` 设计 token；新增 `workbench-tokens.css`（`tokens.generated.css` 的只读拷贝）并在页面加载；移除 `!important` 与硬编码颜色/字号。新增 `workbench-routes.mjs` 路由表、`workbench-view.mjs` 视图层、`workbench-theme.mjs` 系统主题同步；`workbench.js` 只保留控制器/状态；状态文案复用 `STATUS_LABELS`。

## 验证

- plugins：`cargo test`（webxui）166 passed；`cargo test workbench::tests` 24 passed（新增 `decisions_auto_resolve_and_suggest`、`artifacts_stale_propagation_graph_and_reconcile`、`agent_execution_watch_creates_and_applies_interaction_decision`、流程 fixture 断言）；agent `cargo test --bin agent` 167 passed（新增 `chat_max_model_steps_is_opt_in_and_aborts_a_tool_loop`）；agent-core 全部测试通过。
- plugin-manager：`cargo test --bin svcd` 2181 passed；`cargo test permissions` 11 passed；`daemon::tests::bridge` 20 passed；`daemon::flow_runtime` 59 passed；`cargo check --all-targets` 通过（WSL 预提交检查也通过）。`tests/http/composite.rs` 有一个未改动基线上也复现的既有失败（MCP tools/list 缺 `demoapp.dep-a.echo`），与本修复无关。
- 本机部署：宿主 0.2.15（含 gui/flow/http）、webxui 0.3.94、agent 0.41.128；`flow validate` 通过；`webxui.workbench.pipeline` 启动同步含 `start` 节点与 feedback 默认值；`wb_diagnostics` required 全过。
- 实机验证：`start_stage` 条件边分别以缺省/requirement/prototype/development 启动，节点跳过行为符合预期（临时 flow 已删除）；受限安装 flow target 以非允许路径运行返回失败且审计 `flow_install_denied`（临时 flow 已清理）；浏览器工作台冒烟 11/11 通过；workbench-ui-test 8 passed、editor 4 passed。
- 前端验证：`node --check` 全部新/改 JS 模块通过；tokens 拷贝与源文件逐字节一致；无 `--wb-*`、硬编码颜色/字号、`!important` 或 `#project=` 路由字面量。

## 已知限制

- 原先记录的限制仍存在：零依赖零 flow 应用导出清单、旧 catalog 包 effect、真实远程 store 发布、工作区发布 UI 按钮、审批 Decision 的浏览器专项实测、通用人工表单字段映射与 agent 模型输出随机性。
- 受限安装的 workspace 根来自 webxui 工作台项目注册表；未新增用户可配置安装根列表。
- auto resolver 的建议来源是调用方提供的 `ai_recommendation` 或 rule 确定性缺省项，领域层不直接调用模型。
- 旧版 agent 会话在升级前已受 64 步限制；升级后默认不限，仅 workbench flow 显式传入 64。
- webxui 插件页面是独立静态页（不带框架构建），无法直接 import 框架仓 `src/router`；票 15 把 hash 解析/生成收敛到页面内共享路由表 `workbench-routes.mjs`，待插件 UI 接入打包管线后再替换为框架路由。
