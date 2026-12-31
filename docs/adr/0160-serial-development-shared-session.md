# ADR-0160：工作台串行开发——同一需求共用一个 worktree 与会话

- 状态：Accepted（2026-12-31）
- 相关：ADR-0015（工作台 UI）、ADR-0075（标准 spk 工程）、ADR-0157（worktree 清理自愈）

## 背景与当前事实

- 用户要求：`webxui` 增加一个配置，支持串行开发，在同一个 Agent 会话中处理所有 ticket。
- 配置事实：
  - `plugins/webxui/src/workbench_config.rs` 的 `WorkbenchConfig` 目前只有 `max_model_steps`；解析顶层 `refine`/`workbench`，未知键报错。
  - `plugins/webxui/package/config/config.json` 的 `workbench` 只有 `max_model_steps: 64`；`config.schema.json` 的布尔字段类型是 `bool`。
  - `Workbench::max_model_steps()`（`src/workbench/tasks.rs`）每次读取 `active_config_path`，失败时记 warning 并回退默认；`README.md` 记录了配置语义。
- 调度事实：
  - `src/workbench/dev.rs::dev_tick_for` 会遍历 effort 下所有 `todo`/`doing` 且 ready 的票据，逐张调用 `dispatch_ticket`；并发只由 agent 的 `max_concurrent_sessions` 限制。每张票一个 execution，各自创建会话。
  - `ticket_start` 使用 `worktree::prepare(project.slug, effort, ticket_id)`，一票一个 worktree（分支 `ticket/<key>`），幂等键为 `dev:<effort>:<ticket>`，每次执行 `agent::execution_open` 创建独立 Agent 会话。
  - `agent::execution_open` 已支持显式传 `session_id` 和 `workspace`：有 `session_id` 时不调用 `session_new`；会话 workspace 在创建时固定。
- 收尾事实：
  - `finish_ticket` 会提交 worktree 改动、合并票据分支到主分支、推送、关闭 deck issue、提交主工作区 `chore: complete ticket N`，随后立刻 `worktree::cleanup_if_safe` 删除 worktree 和分支。
  - `cleanup_worktree_for_session` 与 `agent::find_by_session` 当前按 session 只取一条 execution；同会话多 execution 时，清理结果、审批/提问回调和失败 Decision 都可能落到旧记录。
  - `dev_run` 完成时有 `cleanup_finished_worktrees` 补扫，但只处理每条记录仍标记未清理的 worktree。
- 提示词事实：`package/prompts/dev-ticket.md` 与 `dev-ticket-headless.md` 写明“当前票据的独立 git worktree”“清理 worktree/分支”“下一张票由工作台 dev_run 自动调度”，串行模式需改为共享 worktree 与同会话说明；现有测试断言这些模板包含 `svelte_build`、`workspace/scope`、决策分流和无页面约束等固定文案。

## 决策

1. **新增布尔配置 `workbench.serial_development`，默认 `false`**
   - `WorkbenchConfig` 增加 `serial_development: bool`，`Workbench::serial_development()` 与步数上限一样每次读取活动配置；读取/解析失败回退 `false` 并记 warning。
   - 配置模板、`config.schema.json`（`type: bool`）和 README 同步；非法类型/未知键继续由配置校验拒绝。
   - 配置在每次新派发时读取；已有 execution 的重试沿用记录中的模式，不因中途切换配置而破坏当前 worktree。建议在“实施需求”前设置；中途切换只影响之后的新派发，不迁移旧会话。
2. **串行 = 每需求一条共享 worktree + 一个 Agent 会话**
   - 串行的新票据复用同一 project/effort/requirement 下最近的开发 execution（`serial_session: true`、有 `session_id`/`worktree_path`/`worktree_branch`/`worktree_key`、`worktree_removed != true`）的会话与 worktree。
   - 第一条票据没有可复用记录时，用固定键 `worktree_key(project.slug, effort, "serial-session")` 创建共享 worktree（项目级 effort 为 `.worktrees/serial-session`，其它需求为 `.worktrees/<effort>-serial-session`），分支 `ticket/<key>`，并创建新会话。
   - 每张票仍是独立 execution 记录，保留各自的 `ticket_id`、幂等键、验证与集成结果；记录额外写 `serial_session: true`，并共享同一 `session_id` 与 worktree。后续票首次派发使用 `chat` 追加新票提示（不是 `retry_turn`），同一票重试仍按原规则用 `retry_turn`。
   - `execution_open` 接受并持久化 `serial_session`；其它模式记录不新增字段。
3. **严格串行调度**
   - 串行模式下 `dev_tick_for` 只处理票据顺序中的第一张未完成票：
     - 若已有任何活动 execution，或上一张票的 Agent 回合仍在运行/收尾（`session_running`/`session_pending`），本轮不派发；
     - 若第一张未完成票是 `todo` 但未 ready、`blocked`，或 `doing` 且 execution 已 failed/completed，本轮停止，不跳过后面的票；
     - 否则只派发这一张，派发后立即结束本轮，绝不并发第二张。
   - 当前票失败后 `wb_dev_ticket_fail` 会将其标 blocked 并打开失败恢复 Decision；串行 dev_run 保持等待语义，解决为 retry 后仍从该票继续。第一张票未完成前，手动 `wb_dev_ticket_start`/`wb_work_item_implement` 也不能越过后面的票。
   - `dev_tick_for` 的返回继续保留 `sessions`、`active`、`dispatched`、`stalled` 等字段，并让串行等待失败 Decision 的状态可被现有 `awaiting_failure_decision` 识别。
4. **共享 worktree 在全部票据完成后才清理**
   - `finish_ticket` 对 `serial_session` 记录先按现有流程提交/合并/推送/关票/提交主工作区；若该 effort 下仍有未完成票据，则不删除共享 worktree/分支，记录 `worktree_cleanup.reason = "serial_session_waiting"`、`worktree_removed = false`，不记“清理未完成”warning。
   - 最后一张票据完成（或该 effort 已无未完成票）时沿用 `cleanup_if_safe` 清理；清理结果批量写回同一会话/同一 worktree 的所有 execution 记录，避免旧记录残留 `worktree_removed=false`。
   - `cleanup_worktree_for_session` 改为按 session 找到所有记录，只对实际 worktree 执行一次安全清理，并把结果同步到共享该 worktree 的记录；`find_by_session` 改为稳定返回最新 execution，避免同会话多记录时清理/回调归属旧票。
   - 串行 dev_run 同步 execution 时，同一 session 只同步最新记录，避免旧票收尾时再次处理新票的审批/提问并误取消新 Decision。
   - 完成补扫按 `(session_id, worktree_path)` 去重；共享 worktree 失败仍保留 `cleanup_error`，由后续补扫按原有安全规则重试。
5. **提示词按模式切换措辞**
   - `dev_prompt` 增加 `worktree_kind`、`workspace_rule`、`finish_cleanup`、`next_ticket_rule` 变量；默认模式保持现有“独立 git worktree / 清理 worktree 与分支”语义，串行模式明确“共享 worktree / 同一会话 / 全部票据完成后统一清理 / 下一张票由工作台在同一会话自动派发”。
   - `render_text_for_project` 对 `dev-ticket` 的这四项在调用方未提供时补默认并发模式措辞，兼容 `wb_prompt_render` 的直接旧调用；`dev_prompt` 始终显式传入按 execution 模式生成的值。
   - 保留现有 `svelte_build`、`workspace/scope`、`tdd`、`code-review`、question/fail 分流等固定指令和 headless 约束，模板变量全部在 `dev_prompt` 中填齐，渲染结果不得残留 `{{...}}`。

## 取舍与边界

- 串行模式不改变 deck tracker、票据顺序、依赖门禁、每票验证、分支合并和推送流程；只改变 worktree/会话复用与调度并发度。
- 不使用主工作区作为 Agent workspace，保留现有 worktree 隔离、合并和清理保护；不修改宿主 agent 插件。
- 中途从并发切到串行（或反向）时，已存在的 execution 不会被迁移；旧票据完成后的新票据才按新配置派发。串行记录在中途关闭配置后仍会保护其共享 worktree，直到 effort 全部完成并由最后一张票或完成补扫清理。
- 本 ADR 不处理跨项目共享、跨需求共享会话，也不支持同一 effort 同时开启多个串行会话。

## 验证方式

- `workbench_config` 单测：默认 false、true 解析、非布尔类型拒绝、模板兼容、summary 兼容。
- Rust 调度测试：3 张票 serial=true 时，首轮只派发第 1 张、仅 1 次 `session_new`；第 1 张 finish 后共享 worktree 仍在且 `serial_session_waiting`；模拟 Agent 回合结束后派发第 2 张，execution 不同但 `session_id`/worktree 相同；第 3 张完成才删除 worktree/分支，三条记录都标记已清理。
- 串行失败测试：第 1 张失败并 blocked 后不派发第 2 张；串行提示词包含共享 worktree/同会话/最后统一清理语义且不含未替换变量。
- 运行 WebXUI 全量 Rust 测试（共享 `CARGO_TARGET_DIR`，避免新 worktree 重复编译 C++ 工具链）、`workbench-ui-test.mjs`（如触及 UI/schema）、分支构建并替换安装验证；合入 main 后重建安装并记录最终哈希/PID。
- 文档回写 ADR/runbook 验证结果，GitHub issue 关闭并推送 main。

## 验证结果（2026-12-31）

- 配置：`workbench_config` 测试 6 passed；`--check-config` 对 `{"workbench":{"max_model_steps":10,"serial_development":true}}` 输出 `workbench.max_model_steps=10 workbench.serial_development=true` 并退出 0；`serial_development:"true"` 报“必须是布尔值”并退出 1。
- 调度与清理：串行测试 3 passed。3 张票 serial=true 首轮只派发第 1 张，仅 1 次 `session_new`；Agent 回合未结束时下一轮不派发；第 1 张完成后共享 worktree 保留且 `worktree_cleanup.reason=serial_session_waiting`；第 2/3 张 execution_id 不同但 `session_id`、worktree 相同；最后一张完成才删除 worktree/分支，三条 execution 记录均 `worktree_removed=true`；第 1 张失败后第 2/3 张保持 todo 且不派发。
- WebXUI Rust：功能分支全量 **245 passed / 0 failed**（`--skip` 两个后台时序用例）；两个跳过的 `dev_run_wakes_on_ticket_completion_before_fallback_interval`、`dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat` 单独运行各 **1 passed**。未跳过的全量运行中这两个用例在全量并行下超时，主分支基线同样 `241 passed / 2 failed` 且是同样两项，确认不是本功能引入；其余 245 项通过。
- JS：`node --check workbench-details.mjs` 通过；`workbench-ui-test.mjs` **54 tests passed**。
- 分支构建安装（验证用）：`webxui-0.3.211-x86_64-pc-windows-msvc.spk` **14,329,856 B**、SHA-256 `8670932b...0a16745f`；替换安装并启动 WebXUI 0.3.211，PID **948**；安装二进制与分支 `out/webxui.exe` 哈希一致（`1fe0bdad...83a974e6`）。安装的 `config.schema.json`、`config/config.json`、两份 `dev-ticket*.md` 与分支源文件哈希一致，均含 `serial_development`/串行提示词变量；安装 UI 文件未变。
- 合并后 main 重建：同一 WebXUI 源码在 main 路径重建产出 spk **14,311,424 B**、SHA-256 `7cafc372...a0b6c28d`；替换安装并启动后 PID **10168**，安装二进制与 main `out/webxui.exe` SHA-256 一致（`0ab318fc...622f4fb4`）；安装的 config/schema、两份提示词与 UI 文件均与 main 源文件哈希一致，串行配置字段与提示词变量存在。

## 修订（2027-01-01，ADR-0181 / #266）

- 后续票首次派发仍使用 `agent.chat` 追加新票提示；Agent 的普通 chat 回合开始在 TurnStarted 后推送权威 transcript，客户端的 WebXUI 外部 user 消息无需刷新或等 `turn_done` 即显示。
- 串行 worktree 的 `webxui.publish_workspace`/`publish` 和 `publish_plan` 通过 `.workbench/project.json`/git common-dir 解析到已登记 complex 项目；源码取 worktree，发布记录写回项目主工作区。`self_hosted_ui` 项目没有 Svelte 页面不再被 0 页检查阻断。

## 修订（2027-01-01，ADR-0182 / #267）

- 项目极速模式（`Project.fast_mode`）在每次开发派发时强制启用现有串行车道：`ticket_start` 与 `dev_tick_for` 的串行判定为 `workbench.serial_development() || project.fast_mode`。同一需求/effort 共用 worktree 与 Agent 会话、一次只派发一张票；不修改全局配置，也不新增跨需求队列。

## 修订（2027-01-01，ADR-0183 / #268）

- `ensure_serial_start_allowed` 不再信任 execution 文件里的 `session_running`/`session_pending`（完成记录可能残留陈旧 true），改为读取 Agent 实时会话状态：其它记录仍 `execution_active` 时阻塞；实时 `Busy`/`Unknown` 阻塞；实时 `Idle`/会话已删除（`Missing`）允许下一票。
