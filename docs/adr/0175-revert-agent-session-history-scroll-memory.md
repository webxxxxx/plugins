# ADR-0175：撤回 Agent 会话切换主聊天历史位置保持

- 状态：Accepted（2026-12-31）
- 关联 issue：#260
- 取代：ADR-0174（Agent 会话切换保留主聊天历史位置）
- 关联代码：`plugins/agent/package/payload/web/agent.js`、`plugins/agent/tests/ui-dom.test.mjs`、`plugins/agent/README.md`、`docs/workbench-runbook.md`

## 背景与用户决定

ADR-0174 / #259 在 main 合入并安装后，用户反馈“现在滚动感觉卡卡的”，随后明确要求“agent还原上次更改”。本次以用户决定为准：撤回会话切换后按会话恢复历史位置的改动，恢复切换会话后回到消息底部的原行为，不对该功能继续做风险较高的滚动优化。

## 当前事实（main `5c8180c`）

- 当前 main 的 `agent.js` 引入 `agent-scroll-state.js`，在 `view.sessionScroll` 中按会话保存主聊天滚动位置、`followBottom`、锚点、布局和 `messagesOffset`；切回会话时会在首次绘制前通过 `session_view` 预取更早历史，并复用保存的布局高度。
- 该实现会在切回时保留用户之前加载过的更大历史窗口；滚动时需要重新挂载、测量这些之前未挂载的消息块。用户反馈的实际滚动体验因此变差或不符合预期。
- 撤回前的代码与文档由提交 `f53edfa`（实现、测试、README、ADR-0174、runbook §139）和 `5c8180c`（main 验证文档）引入；两者都已推送到 `origin/main`。
- 撤回前的基线 `971f4a0` 中，会话切换时 `applyState` 会清空当前会话的 tab 滚动状态并设置 `followBottom=true`，因此切换后回到最新消息底部。
- 本次只撤回 Agent 的主聊天会话历史位置保持；不影响 deck、WebXUI、Agent 后端能力、消息发送/流式输出、turn rail 或同会话内文件/子会话 tab 的既有行为。

## 决策

1. 将 `plugins/agent/package/payload/web/agent.js`、`plugins/agent/package/payload/web/agent-scroll-state.js`、`plugins/agent/tests/ui-dom.test.mjs`、`plugins/agent/tests/agent-scroll-state.test.mjs` 和相关 README 说明恢复到 ADR-0174 之前的基线内容；删除新增模块和新增测试。
2. 保留 ADR-0174 与 runbook §139 作为历史记录，将 ADR-0174 标记为 Superseded，并新增本 ADR；runbook 追加本次撤回记录。
3. 不修改 commit 历史，不强制推送；用新的 revert 提交合入 main，避免影响已推送历史和其他分支。
4. 不修改 main 上用户已有的 `zword` / WebXUI 未提交文件及已有 worktree。
5. 若未来还要保留会话历史位置，应另开 issue，先验证滚动性能、历史窗口大小和消息块挂载策略，再重新设计实现。

## 取舍与边界

- 恢复旧行为后，切换会话再回来会回到消息底部，不再保留之前的查看位置；这是本次用户明确选择的取舍。
- 撤回只恢复 Agent 前端和相关测试/README；不删除历史 ADR、runbook 记录，也不改写共享插件或后端。
- 不尝试通过保留新功能同时做性能补丁来“折中”；用户要求的是还原上次更改。

## 验证方式

- 确认 `agent.js`、`ui-dom.test.mjs` 与基线 `971f4a0` 的对应文件哈希一致；新增模块和新增测试已删除；代码中不再引用 `agent-scroll-state.js`、`sessionScroll`、`pendingSessionScroll`。
- 运行相关 Agent Node 测试、`node --check`、`git diff --check`；构建并替换安装 Agent，确认安装包与 main 源文件哈希一致。
- 真实宿主 Edge：验证切换会话再切回回到消息底部，页面不再请求 `agent-scroll-state.js`，无页面脚本异常，并恢复原活动会话；合并后 main 重建安装并再次核对。

## 实施与验证结果（2026-12-31，#260）

- 实现：`agent.js`、`ui-dom.test.mjs`、Agent README 已与基线 `971f4a0` 对应文件 SHA-256 一致；删除 `agent-scroll-state.js` 与 `agent-scroll-state.test.mjs`。`plugins/agent` 内已无 `agent-scroll-state`、`sessionScroll`、`pendingSessionScroll` 引用。保留 ADR-0174 / runbook §139 并标记 ADR-0174 Superseded，新增 ADR-0175 与 runbook §140。
- 自动验证：相关 Agent Node 测试全部通过；`agent.js`、`ui-dom.test.mjs` 的 `node --check`、`git diff --check` 通过。
- 真实宿主（分支，Agent 0.41.153 PID **11816**）：Edge 检查 5 项全部通过。长会话 A 设置 `scrollTop=60`、加载后 `scrollHeight=2434`，切到 B 再切回 A 后为 `scrollTop=1603`（`maxScroll=1603`）、`scrollHeight=2169`、位于底部且回到底部按钮隐藏，旧位置未保留；`performance` 资源中没有 `agent-scroll-state.js`；无页面脚本异常；活动会话恢复为 `session-1798562620331270203`。分支 SPK **12,328,960 B**（sha256 `05b4c17e…6cc5646a3`），安装二进制 `95572d9f…800a5da2` 与分支 target release 一致；安装后的 `agent.js` 哈希 `86cb72ce…19709ce` 与基线一致，`agent-scroll-state.js` 不存在。
- 合并后 main（`23015d1`）：重建并安装 Agent 0.41.153 SPK **12,319,744 B**（sha256 `851fb28b…75f6b10f`，与改动前基线包一致），安装二进制 `326a40e7…5af5f64d` 与 main target release 一致，Agent PID **15660**；安装后的 `agent.js` 与 main 源文件哈希一致，`agent-scroll-state.js` 不存在。main 安装后再次运行同一真实宿主 Edge 5 项检查全部通过，无页面脚本异常，活动会话恢复为原值。
