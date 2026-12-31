# ADR-0176：WebXUI 项目级自动确认流程门与按推荐自动回答 question

- 状态：Accepted（2026-12-31）
- 关联 issue：#261
- 修订：ADR-0177（2026-12-31）新增可选项目级 `tools.auto_approve`，在保留“不改 Agent 全局设置与工具安全规则”的前提下，把“项目设置不影响工具审批”的边界扩展为“仅 WebXUI 创建/复用的 Agent 会话可由项目显式开启会话级自动审批，默认关闭”。本 ADR 其余决策继续有效。
- 关联代码：`plugins/webxui/src/workbench/{store.rs,mod.rs,dev.rs,source_baseline.rs,agent.rs,decisions.rs}`、`plugins/webxui/package/manifest.json`、`plugins/webxui/package/payload/web/{workbench.html,workbench.js,workbench-model.mjs}`、`plugins/agent/src/interactions/question.rs`、`plugins/agent/src/plugin/session_index.rs`、`plugins/agent/package/payload/web/extensions/question/index.js`、`plugins/agent/package/payload/web/agent-extensions.json`、`plugins/agent/package/payload/skills/matt-pocock-skills/productivity/grilling/SKILL.md`
- 相关：ADR-0174（会话滚动位置保持，已由 ADR-0175 撤回）；本 ADR 不依赖它。

## 背景与用户决定

用户要求给 WebXUI 增加项目级自动审批，并逐步确认了边界：

- Agent 工具审批已经有开关，不需要新增项目级工具审批策略；继续沿用现有 Agent 安全规则与全局/会话开关。
- 流程门支持自动确认，**原型 G2 也要支持自动确认**。
- question 自动回答先按推荐答案；推荐答案缺失、非法或不完整时转人工。
- **决策模型先不做**：不调用 `intern` 或任何额外模型，不增加模型/API 配置。
- 实现后必须安装到真实宿主，并在安装后做真实生产链路验证。

## 当前事实（main `080f144`）

- `plugins/webxui/package/workbench-flows/workbench.pipeline.json` 中人工门只有 `gate1`（需求确认 G1）和 `gate4`（发布确认 G4），它们通过 `flow.on_pause` 调用 `wb_decisions_open`，当前 `resolver` 是 `human/auto=false`。G3 是规则门，规格阶段没有独立人工门。
- 原型 G2 是逐页确认 + 源码 hash + 截图校验 + 需求级确认快照，不是 Decision；`proto_check` 返回 `confirmed=true` 时流程直接进入规格阶段，否则停在 `proto_edit_wait` 等待 `prototype.confirmed`。
- `agent_rules.rs` 已经自动放行只读工具和工作区内普通写入，其余工具审批转 Decision；本次不修改该规则和 Agent 工具审批开关。
- Agent question 当前协议只有 `id/title/description/multiple/options`，每个选项只有 `id/label`，没有推荐字段；WebXUI `interaction_check` 把同一轮所有待答 question 聚合成一个 `agent.question` Decision，当前固定 `human/auto=false`。Decision 领域已有 `resolver.kind=rule/ai/capability`、`auto`、`ai_recommendation` 与自动定案基础能力，但 question 创建路径尚未提供推荐答案。
- 项目元数据在宿主插件数据 `workbench/projects.json` 注册表和项目工作区 `.workbench/project.json`。工作区文件可被 Agent 写入，且会随项目源码流转；因此自动审批策略不能放进工作区文件。
- 工作台项目头部当前只有“升级为复杂项目”操作，没有项目级自动审批设置入口。

## 决策

1. **宿主侧项目级设置**：在 WebXUI 插件数据的工作台项目注册记录中按 `project_id` 保存 `auto_approval`，不写入 `.workbench/project.json`，不随 `.wxui` 导出导入。默认全部关闭。结构版本 1：
   - `gates`: `G1`、`G2`、`G4` 三个布尔值；
   - `questions`: `stages`（`requirement` / `prototype` / `spec` / `development` / `complete`）和固定 `mode: "recommended"`。
   新增 `wb_project_auto_approval_get` / `wb_project_auto_approval_set`；`wb_project_get` 返回该设置。设置入口放在复杂项目工作台头部的“自动审批”对话框，只由人操作。
2. **G1/G4 自动确认**：`wb_decisions_open` 包装层识别 `source=flow.on_pause`、有效 `run_id`/`wait_id` 以及 G1/G4。对应 gate 的策略开启时，把本次 Decision 的 resolver 改为 `rule/auto=true`，G1 默认答案 `approve`，G4 默认答案 `publish`。生产宿主不能在 on_pause 回调内同步 `flow_run_submit`（flow 引擎在等待回调返回，会与提交互等），因此自动门先落盘 resolved，再由后台任务用 `flow_run_submit` 短间隔重试，直到 flow 接受答案；测试替身没有宿主 peer 时仍同步走 `sync_flow_decision`。策略关闭或 gate 未知时保持人工。G4 单独开关且默认关闭。
3. **G2 自动确认**：在原型阶段 `wb_stage_check` 执行时，若策略开启、项目非 headless、需求尚无 G2 快照，并且该项目/需求最近的 prototype execution 当前 Agent 会话空闲且没有 pending approval/question，才对该需求名下页面自动执行现有“构建 → 截图 → 校验 → 逐页确认 → 需求级 G2 快照”路径；自动路径不额外投递 `prototype.confirmed` 信号，`stage_check` 直接返回 `confirmed=true` 让 flow 走向规格阶段。任一页面构建或截图失败则保持未确认，由人工处理；页面保存时不触发自动确认。
4. **question 推荐协议**：Agent question 可选增加 `recommendation: {selected: [option_id, ...]}`（单选恰好一个，多选可多个，必须都是当前题目选项 id）。畸形推荐只被忽略，不让整道题消失。该字段写入会话索引和 `pending_interactions`，并更新 Agent 扩展语法与 grilling 技能提示，要求模型在生成 question 时给出推荐选项。
5. **question 自动回答**：WebXUI `interaction_check` 将推荐字段复制到 Decision 的 `questions`。若项目策略允许当前执行阶段、且**所有**问题都有合法推荐，则构造 `ai_recommendation.answer.answers`（每题 key + selected），使用现有 `resolver.kind=ai/auto=true` 自动定案并走 `agent.chat interaction_responses` 回写；缺推荐、推荐非法或不能完整回答整组问题时保持 `human/auto=false` 的人工待办，不调用任何模型。自动定案后唤醒 watcher 以便及时回写。
6. **工具审批不变**：不改 `agent_rules.rs`、Agent 全局/会话 `auto_approve` 开关或审批事件链路。项目级自动审批只处理流程门和 question。（由 ADR-0177 修订：新增默认关闭的 `tools.auto_approve`；开启时仅对 WebXUI 创建/复用的会话下发会话级 `auto_approve=true`，不改全局设置和安全规则。）
7. **UI 与文档**：工作台项目头部新增“自动审批”按钮和对话框，包含 G1/G2/G4 勾选、question 阶段勾选和固定说明“按推荐答案，推荐缺失/非法转人工；工具审批不受影响”。项目元信息和弹框保留设置值；G4 明确标注会自动通过发布门（不会自动执行发布），G2 明确标注会自动确认页面。更新 WebXUI/Agent README、runbook、ADR，并补充 Rust/Node/Agent UI 测试。（由 ADR-0177 修订：对话框新增 Agent 工具调用自动审批开关及“只影响 WebXUI 会话、不修改 Agent 全局设置”的说明。）

## 取舍与边界

- G2 自动确认绕开人工逐页确认，必须仍占用现有构建、截图、hash、commit 和快照链路，不提供“跳过校验只写状态”的捷径；失败、headless、页面不存在或仍有 Agent 待办时都不自动确认。
- G4 自动确认会产生发布确认动作，单独开关、默认关闭；不会因为开启了其他 gate 而自动打开。
- 推荐来自提问 Agent 本身，不是独立第二意见；推荐格式错误或缺失一律转人工。不接决策模型，不新增 API 密钥、模型选择或额外 token 成本。
- 策略只在新创建/新对账的 Decision 上生效；已经 pending 的 G1/G4/question Decision 不会因为后来打开开关而追溯自动处理。G2 在开启后下一次原型阶段检查（且满足空闲条件）时生效。
- 设置存宿主插件数据，不随项目导出；同一项目在其他机器/宿主上默认关闭。项目简单类型不显示自动审批入口；升级为复杂项目后可设置。
- 不修改 Agent 工具审批规则或 Agent 全局 `auto_approve`，不恢复 ADR-0174 的会话滚动记忆。

## 验证方式

- Rust：项目 auto_approval 默认值/合法性/持久化、不在 `.workbench/project.json`、能力读写；G1/G4 自动定案与延迟 flow 提交、关闭时保持人工；question 全部有合法推荐时自动定案并由 watcher 回写、缺推荐/非法推荐保持人工；G2 自动确认在策略关闭、Agent 非空闲（含 pending question）、headless、构建/截图失败时保持人工，成功时生成 G2 快照；pipeline/flow 断言不回归。
- Agent：question 解析/索引透传推荐、畸形推荐不丢题、扩展语法 prompt 与 grilling 提示断言；现有扩展问句 UI 不因 `recommendation` 字段失效。
- JS：Agent question 扩展解析/展示推荐（或忽略非法推荐）测试；WebXUI 工作台 UI 自动审批对话框字段/保存请求断言；相关 `node --check`、`git diff --check`。
- 安装与生产测试：分别在分支和合并后的 main 构建安装 Agent 与 WebXUI，核对安装二进制与源构建哈希；启动真实宿主后用临时 WebXUI 复杂项目验证项目设置持久化、G1/G4 自动定案、G2 自动确认（真实构建/预览/截图路径）、带推荐的 Agent question 自动回答与无推荐时人工待办；全部临时项目/会话/文件清理，恢复用户原活动会话，记录版本/哈希/PID 和结果。
