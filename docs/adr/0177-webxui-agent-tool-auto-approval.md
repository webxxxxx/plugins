# ADR-0177：WebXUI 复杂项目的 Agent 工具调用自动审批

- 状态：Accepted（2026-12-31）
- 关联 issue：#262
- 关联 ADR：ADR-0176（项目级自动审批；本 ADR 修订其“工具审批不变”的边界）
- 关联代码：`plugins/webxui/src/workbench/{store.rs,mod.rs,agent.rs}`、`plugins/webxui/package/manifest.json`、`plugins/webxui/package/payload/web/{workbench.html,workbench.js,workbench-model.mjs}`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景与用户决定

用户要求 WebXUI 复杂项目调用 Agent 时传参数自动审批工具调用。当前项目级自动审批只覆盖 G1/G2/G4 流程门和 question，工具审批仍由 Agent 的全局/会话 `auto_approve` 与权限模式决定。

本次边界：

- 仅对 WebXUI 创建/复用的 Agent 会话生效；不修改 Agent 全局 `auto_approve`，不影响用户手工会话或其他插件。
- 项目设置新增独立开关，默认关闭；开启后由 WebXUI 调用 Agent 的会话选项接口传 `auto_approve: true`。
- 不修改 Agent 工具安全规则、`read_only` 等权限模式；Agent 仍按自身规则执行。
- 不改 Agent 的 `chat` 协议；工具自动批准通过 Agent 已有的 `session_set_options` 传入。

## 当前事实（main `2ccf98c`）

- Agent `chat` 接受 `prompt`、`steer`、`attachments`、`interaction_responses`、`session_id`、`max_model_steps`、`notify`、`callbacks`、`mode`、`provider`、`model`、`reasoning_effort`，不接受 `auto_approve`。
- Agent `session_set_options` 接受可选 `auto_approve`（布尔或 `null`），写入会话级覆盖并同步审批策略；会话正在运行时允许修改该开关。
- WebXUI 的所有阶段/开发 Agent 会话都经 `wb_agent_execution_open` 创建或复用；flow 的 `agent.chat` 节点和后续 question 回写都复用该执行记录的 `session_id`。
- 复杂项目自动审批设置当前只有 `gates`（G1/G2/G4）与 `questions`（阶段列表、mode），存宿主数据 `workbench/projects.json`；没有工具字段。默认全关。

## 决策

1. 自动审批设置新增可选项 `tools.auto_approve`（布尔，默认 `false`），仍使用 version 1；旧数据缺省按 `false` 读取。`wb_project_auto_approval_get/set` 与 `wb_project_get` 返回该字段。
2. 当 `tools.auto_approve=true` 时，WebXUI 在 `wb_agent_execution_open` 确定/创建 session 后调用 Agent `session_set_options({session_id, auto_approve: true})`。该执行后续的 flow `agent.chat`、question 回写和开发调度自然继承会话级自动审批，不需要在每个 chat 节点重复参数。`wb_agent_execution_open` 显式传入 `session_id` 时只接受同项目已有 WebXUI execution 记录引用的会话；否则返回错误，防止通过该入口接管用户手工会话并写入项目策略。
3. 当 `tools.auto_approve=false` 时不调用该接口，沿用 Agent 自身全局/会话策略；不强制写入 `false`，避免覆盖用户由 Agent UI 设置的会话策略。
4. 自动批准只修改会话级 `auto_approve`，不修改 Agent 工具安全规则、工具权限模式或 `read_only` 限制。工具调用仍由 Agent 自身审批桥/审计链路处理；开启后 Agent 可能不再生成待审批 Decision。
5. 设置变更不追溯当前正在运行的会话；在之后每次 WebXUI `wb_agent_execution_open`（新建执行记录或复用已有执行记录）时按当前项目设置应用。若此时为 `true`，对应会话即设为 `true`；若为 `false`，不写 `false`，此前已由项目或 Agent UI 开启的会话保持原值，直到在 Agent 侧修改。
6. 工作台“自动审批”对话框新增“Agent 工具调用”复选框（默认不勾选），说明只影响 WebXUI 创建/复用的会话，不修改 Agent 全局设置；同时更新 WebXUI README、技能参考、runbook 和 ADR-0176 的边界说明。

## 取舍与边界

- 开启后，WebXUI 会话中的写文件、命令执行等工具会跳过 Agent 审批，安全边界与 Agent 全局 `auto_approve=true` 相同；因此必须显式勾选且默认关闭。
- Agent `session_set_options` 调用失败时，`wb_agent_execution_open` 返回错误，不静默降级为人工审批；避免用户以为项目已开启自动批准而实际没有。
- 不把该开关做成 Agent 全局配置，也不把项目设置写入工作区 `.workbench/project.json`；不随 `.wxui` 导出。
- 候选 `session_id` 必须已属于本项目的 WebXUI 执行记录（串行开发复用已有 execution 会话时满足）；外部 Agent 手工会话即使存在也拒绝绑定，因此不会被项目自动审批策略修改。
- 不新增决策模型调用，不改 G1/G2/G4 流程门、question 推荐回答或工具安全规则。
- 不修改 Agent `chat` 的 `auto_approve` 参数能力；如果未来需要单次调用覆盖，可再扩展 Agent 协议。

## 验证方式

- Rust：项目设置默认值/类型校验/持久化含 `tools.auto_approve`；`wb_agent_execution_open` 在开关开启时调用 Agent `session_set_options(auto_approve=true)`，关闭时不调用；执行记录复用仍返回原 session；显式复用同项目 WebXUI 会话成功，外部手工会话被拒绝且不调用设置接口；失败时返回错误；相关现有测试不回归。
- 注意：`wb_agent_execution_open` 发生在执行记录创建或重新打开时，不是每次 `agent.chat` 前；已运行中的会话不会因中途改设置而被改写。`agent.chat` 本身仍未增加 `auto_approve` 参数。
- JS：`autoApprovalSettings` 载荷含 `tools.auto_approve`；工作台弹框有开关；保存源码断言和 `workbench-ui-test.mjs`。
- 真实宿主：构建安装 WebXUI 后，用临时复杂项目开启工具开关，打开 WebXUI Agent 会话并核对 Agent `session_status.session_auto_approve=true`；关闭开关的新会话不强制开启；确认 Agent 全局 `auto_approve` 与活动会话保持不变；清理临时项目、执行记录和会话。可选额外用一次真实工具调用确认无需人工审批。
