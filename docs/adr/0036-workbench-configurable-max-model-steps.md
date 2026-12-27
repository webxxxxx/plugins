# ADR-0036：WebXUI 工作台 max_model_steps 可配置（默认 64，0 不限）

- 状态：Accepted（2026-12-27；实施票 [#134](https://github.com/webxxxxx/plugins/issues/134)，已本地与真实宿主验证）
- 关联：ADR-0024/0025（workbench 显式传 64 的步数预算）、ADR-0035（重试复用 retry_turn）、`plugins/webxui/package/config.schema.json`、`docs/workbench-runbook.md`

## 背景

用户询问 `max_model_steps: 64` 在哪里配置、能否不限制或“从当前会话开始计数”。核对后确认 64 是 WebXUI 写死的单回合模型请求步数上限，不是项目累计；用户在会话里只发过两条用户消息但 turn-2 有 64 次模型调用（一条 `/implement` 消息内模型反复调用工具），所以 64 步会在合理的长任务中触发。用户选择：**改成可配置上限（默认 64，可设不限），并要求计数准确**。

## 事实（当前代码与本次真实运行）

- 64 的硬编码位置：
  - `plugins/webxui/package/workbench-flows/workbench.pipeline.json`：`req_chat`、`proto_chat`、`spec_chat` 的 `agent.chat` 节点 `in.max_model_steps=64`；启动/实施时由 `workbench::flows::sync_directory` 原样注册进宿主。
  - `plugins/webxui/src/workbench/dev.rs`：`ticket_start.agent_call_hint`、`work_item_implement`、`dispatch_ticket`（#133 后由 `call_agent_turn` 统一）传 `max_model_steps: 64`。
  - `plugins/webxui/src/workbench/agent.rs`：交互响应回写调用 `agent.chat` 时传 `max_model_steps: 64`。
- 配置机制：WebXUI 只有一个 `refine_config.rs`，读 `Context::config_path()`（`--check-config` 用 `SVCD_CONFIG`），`RefineConfig::parse` 拒绝除 `refine` 外的根键；`package/config/config.json` 只有 `refine` 段，`config.schema.json` 也只有 `refine` 字段。`Workbench` 结构体没有 config path。
- **现场发现的活动配置路径事实**：宿主 `supervise/ops/slot/commands.rs::plugin_child_env` 会移除 `SVCD_CONFIG` 且不向插件服务注入，运行中的 WebXUI `Context::config_path()` 为空；真实调用 `webxui.get_refine_config` 返回默认 `maxRounds=8,maxDurationMs=90000`，而活动文件 `d:/svcd/data/plugins/webxui/config` 是 `maxRounds=20,maxDurationMs=300000`。活动配置实际位于插件安装目录（`SVCD_PLUGIN_DIR`，可能是插件根或版本目录的父级）下的 `config`；不补这一回退，新增 `workbench` 配置在真实插件服务里不会生效。
- 计数口径：agent-core `plugins/agent/core/src/session/run.rs::run_turn` 每次回合进入时 `model_steps=0`，循环顶部 `model_steps += 1`，超过传入的 `max_model_steps` 才以 `CoreError::Model(ModelError::Protocol("turn exceeded max model steps (...)"))` 中止；不传（`None`）即不限制（普通 UI 会话默认不限）。`retry_last_step` 透传上限（ADR-0035），每个 retry 回合也是新回合、从 0 计数。因此**不存在按项目累计**；一条用户消息内每次工具调用后的模型请求都会加 1。
- 用户会话 `session-1798320430142436702` 的 transcript 实测：`usage` 记录 turn-1=1、turn-2=64；turn-2 `assistant=64`、`tool=77`；`user_prompts` 只有两条（首次 + 重试，重试重复消息已由 #133 修）。这证明 64 是单回合模型步数，而不是用户消息数或项目累计。
- 配置生效面：dev/重试/交互响应可直接在每次调用读配置；pipeline 阶段 chat 的 64 存在已注册的 flow 定义里，`sync_directory` 目前无配置参数；启动线程与 `requirements::implement` 是现有同步入口。
- 宿主能力 `agent.chat`/`agent.retry_turn` 的 `max_model_steps` 都是可选整数，缺省不限（agent 0.41.141 manifest 已声明）。

## 决策

1. **新增 WebXUI 配置段 `workbench.max_model_steps`**：
   - 默认 `64`；取值整数 `0..=100000`，`0` 表示不限制（内部 `None`）；非法值在 `--check-config` 报错；运行期读取失败时记录 warning 并回退默认 64（不让一条坏配置阻断工作台）。
   - `package/config/config.json` 增加 `"workbench": {"max_model_steps": 64}`；`config.schema.json` 增加 `workbench` object 字段（中文标签/说明：单回合模型请求次数，每个回合从 0 开始，不是用户消息数或项目累计，0 表示不限）。
   - 新增 `plugins/webxui/src/workbench_config.rs` 负责解析/加载/summary 与 `active_config_path(context)`（优先 `Context::config_path()`，否则解析插件安装目录的 `config`，兼容根目录与版本目录父级）；`main.rs` 与 `Workbench::new` 使用该解析结果；`refine_config.rs` 允许 `workbench` 兄弟键；`--check-config` 同时校验 refine 与 workbench；模板解析测试保持默认。
2. **Workbench 读取配置**：`Workbench` 增加 `config_path: Option<PathBuf>`（生产 `Workbench::new` 从 `Context::config_path()` 获取，测试为 None），新增 `max_model_steps() -> Option<usize>`（每次调用读取 config；错误回退默认并 warning）。
3. **所有工作台 agent 调用统一使用该值**：
   - `dev.rs::call_agent_turn` 与 `ticket_start.agent_call_hint`：Some 时带 `max_model_steps`，None 时省略该键（chat 与 retry_turn 同样处理）。
   - `agent.rs` 交互响应回写 `agent.chat` 同样按配置带/省略。
   - pipeline 阶段 chat：`flows::sync_directory_with_limit(host, dir, limit)` 在注册前遍历 flow 定义 `graph.nodes`，对 `uses` 以 `agent.chat@` 开头的节点设置（Some）或删除（None）`in.max_model_steps`；现有 `sync_directory` 保留为默认 64 的组合，主启动同步与 `requirements::implement` 改用带配置的版本（实施前会重新同步，配置改动对下一次实施生效；已启动 run 按宿主已注册定义运行，变更在下次 sync/重启后生效）。
4. **计数口径不变、保持准确**：不在 agent、WebXUI 做跨回合/跨会话/项目累计；`run_turn` 每回合从 0 计数，`max_model_steps=0` 表示调用时不传该参数（`None`）。文档与配置说明明确“单回合模型请求次数”，并在验证中用已有 transcript 计数与后端单测证明。
5. **测试**：
   - `workbench_config` 单测：默认 64、显式 10、0→None、非法类型/负数/超上限/未知键、缺失文件默认、坏文件报错、模板解析。
   - `refine_config` 既有测试仍通过（允许 workbench 键），`--check-config` 逻辑校验两段。
   - webxui 测试：Workbench 配置 0 时 chat/retry_turn/hint 都不带 `max_model_steps`；配置 10 时带 10；默认仍 64；flow sync 的 Some/None 对 `agent.chat` 节点 `in.max_model_steps` 的 patch 断言（保留打包 JSON 默认 64 测试）。
   - agent 既有 `chat_max_model_steps_is_opt_in_and_aborts_a_tool_loop` 与 ADR-0035 retry 透传测试继续通过；不改 core 计数。
   - 真实部署后验证 `get_refine_config`/`--check-config`/新配置下工作台阶段 chat 参数与 workbench 会话行为；清理临时文件。

## 取舍

- 选择 WebXUI 插件配置而非 flow 输入/agent 全局配置：用户明确要工作台可调，且 stage/开发/交互都在 WebXUI 侧；agent 保持通用（缺省不限）。
- 上限设 100000 只作防呆，0 才是明确“不限”；默认仍 64 保留既有护栏，避免旧安装行为突变。
- 改配置后 pipeline 阶段 chat 需要重新同步 flow（下次实施/重启），不引入配置热监听；dev/重试/交互响应即时读取。
- 不改变 64 步错误文案（仍为 `模型提供方协议错误：turn exceeded max model steps...`），不改变 agent core 计数逻辑。

## Implementation

- 实施分支 `feat/134`（#134），仅 WebXUI 0.3.172；agent 0.41.141 不变（`chat`/`retry_turn` 已支持可选 `max_model_steps`）。
- 配置：`package/config/config.json` 与 `config.schema.json` 增加 `workbench.max_model_steps`（0..=100000，默认 64，0 不限）；新增 `src/workbench_config.rs`（默认 64、解析、`0→None`、路径错误/未知键/范围校验、模板与部分配置测试、`resolve_config_path` 回退测试）；`refine_config.rs` 允许 `workbench` 兄弟键，`--check-config` 同时校验 refine/workbench 并输出两段 summary；运行中的 `main.rs`/`Workbench` 通过 `active_config_path(context)` 解析插件安装目录 `config`（修复插件服务拿不到 `SVCD_CONFIG` 导致既有 refine 配置也回落默认的问题）。
- Workbench：`tasks.rs` 新增 `config_path: Option<PathBuf>`（生产从 `Context::config_path()`；测试构造为 None）、`max_model_steps() -> Option<usize>`（每次读配置；损坏时 `log_warn!` 回退默认 64 并返回 64）及测试用 `set_config_path`；`Workbench::new` 初始化。
- 调用点：`dev.rs` 用 `agent_turn_arguments(retry, session_id, prompt, max_model_steps)` 统一 chat/retry_turn 参数（None 时省略键），`ticket_start.agent_call_hint` 同步实际能力/参数；`agent.rs` 交互响应 chat 也按配置写入/省略 `max_model_steps`。
- flow 同步：`flows.rs` 新增 `apply_model_step_limit` 与 `sync_directory_with_limit(host, dir, limit)`，对 `graph.nodes` 中 `uses` 以 `agent.chat@` 开头的节点设置（Some）或删除（None）`in.max_model_steps`；`sync_directory` 保留为默认 64 包装；主启动同步与 `requirements::implement` 改用配置版；无配置热监听，pipeline 阶段下次实施/重启生效。
- 计数：agent-core `run_turn` 每回合 `model_steps=0` 与既有上限判断不改；0 时 WebXUI 不传 `max_model_steps`，agent 按缺省不限。用户会话 transcript 计数事实（turn-1 usage=1、turn-2 usage=64、user_prompts=2）已写入 ADR-0035。
- 测试：`workbench_config::tests` 5 项（默认/10/0/上限、非法、配置路径回退、文件、模板）；`workbench_max_model_steps_config_controls_dispatch_and_retry`（配置 10 与 0 下 chat/retry_turn/hint 参数）；`flow_sync_applies_and_removes_configured_model_step_limit`（阶段 chat 节点 patch Some/None）；`refine_config` 既有 4 项回归通过。

## Verification

- webxui 全量 `cargo test`：**231 passed**（含新增 7 项）；`refine_config` 4 passed；打包 pipeline fixture 断言仍为默认 64（`packaged_pipeline_flow_fixture_declares_stages_gates_and_registers`）。
- `--check-config`（worktree 构建 `out/webxui.exe`）：`{"refine":{"max_rounds":3},"workbench":{"max_model_steps":10}}` 输出 `refine.format=express; refine.max_rounds=3; ...; workbench.max_model_steps=10` 且退出 0；`max_model_steps=0` 输出 `workbench.max_model_steps=unlimited`；`max_model_steps:"x"` 退出 1 并报 `workbench.max_model_steps 必须是非负整数`。
- 真实宿主（2026-12-27；webxui 0.3.172）：
  - 活动配置原始无 `workbench` 段：`get_refine_config` 现返回活动值 `maxRounds=20,maxDurationMs=300000`（证明配置路径回退生效）；`data/flows/webxui.workbench.pipeline.json` 的 `req_chat_init/req_chat_add/proto_chat/spec_chat` 均为 `max_model_steps=64`。
  - 写入 `workbench.max_model_steps=10` 并重启 webxui：四个 `agent.chat` 节点全部变为 `10`。
  - 写入 `max_model_steps=0` 并重启：四个节点全部删除 `max_model_steps`（配置为不限，agent 缺省不限）。
  - 恢复原始配置并重启：四个节点回到 `64`，`get_refine_config` 仍返回活动 refine 值；临时配置备份已删除，活动配置已还原；当前插件运行 0.3.172。
- 计数口径：core 未改；transcript 实测 turn-1 usage=1、turn-2 usage=64，用户消息 2 条（见 ADR-0035），证明单回合模型请求次数而不是用户消息/项目累计。
- 既有基线：未新增 agent/host 变更；UI DOM md/size-lint 基线失败同 ADR-0034。
