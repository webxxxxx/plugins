# ADR-0061：运行中工具卡片实时回填输出

- 状态：Accepted（2026-12-27；实施票 [#158](https://github.com/webxxxxx/plugins/issues/158)）
- 关联：ADR-0007、`plugins/agent/package/payload/web/agent.js`、`plugins/agent/tests/ui-dom.test.mjs`

## 背景

用户在 agent UI 的“思考过程”里看到工具卡片展开后只有“输入”和参数，没有“输出”；此时会话仍在运行（`agent.session_state.running=true`）。历史回合结束后重绘可以显示输出，但运行中看不到命令执行结果。

## 事实

- 实时路径：`tool_call_finished` 事件进入 `appendStreamingTool`，只调用 `appendToolCard` 渲染“输入”；`tool_call_completed` 事件只包含 `tool_call_id`、`tool_name`、`success`、`kind`、`duration_ms`，不含结果正文。
- 工具结果正文在 `commit_tool_outcome` 中先发 `tool_call_completed`，再经 `record_tool_result`（spill/prune 后）写入 transcript 的 `role=tool` 消息；`appendToolOutput` 只在历史重绘（`turn_done`/`state`）时按 `tool_call_id` 挂到卡片。
- 因此运行中的实时工具卡片只有输入；回合结束或刷新历史后才有输出。截图对应会话 `session-1798383165229844600` 仍为 `running=true`，transcript 已有对应 tool 消息。
- 该行为不是本次模块拆分引入；拆分前后实时路径相同。

## 决策

1. 不改 core 事件协议，也不在 `tool_call_completed` 里塞结果正文；前端在收到 `tool_call_completed` 后用 `session_state` 按 `tool_call_id` 取已落盘的 `role=tool` 消息并回填到当前 live 卡片。
2. 实时卡片按 `tool_call_id` 建立映射（`view.liveToolCards`）；`tool_call_finished` 保留事件 `id`。回填只对可见卡片执行，每个 id 最多一次；`session_state` 未命中时短暂重试一次，失败保留 `turn_done` 历史重绘兜底。
3. 输出段落渲染抽到 `payload/web/agent-tool-output.js`（`appendToolOutputSection` + `findLatestToolResult`），`agent.js` 只保留卡片挂载与回填调用，避免文件继续增长。
4. 回归测试：UI DOM 测试模拟运行中会话的 `tool_call_finished` → `state` 含 tool 结果 → `tool_call_completed`，展开卡片断言“输出”和正文出现，且不依赖 `turn_done`。

## 取舍

- 每次可见工具完成多一次 `session_state` 请求；换来不升事件帧、不改 core、不回传大结果正文，并展示 spill/prune 后的最终文本。
- 首次请求若早于 `record_tool_result` 落盘，靠一次重试兜底；极端失败仍由回合结束重绘保证最终可见。

## Implementation

- 实施分支 `fix/158`；新增 `plugins/agent/package/payload/web/agent-tool-output.js`（`appendToolOutputSection`、`findLatestToolResult`、`hydrateLiveToolOutput`），`agent.js` 导入并保留卡片挂载与回填调用。
- `view.liveToolCards` 按 `tool_call_id` 记录实时卡片；`tool_call_finished` 传 `id`；`tool_call_completed` 调用 `session_state` 回填（150ms 重试一次）；`renderMessages` 清空映射。
- UI DOM 测试桩支持 `__stateOverride` 覆盖 `session_state`，新增运行中工具输出可见性用例。

## Verification

- 新增 UI DOM 用例 `ui-dom live tool output test passed`；原有相关过程分组、后台运行指示、子代理状态用例通过（全量仍有既有 `md`/`filehidescomposer`/`trimpreview` 失败，待单票处理）。
- `node --check` 通过；`agent.js` 保持 9883 行（≤ 固定点）；`size-lint` 无新增违规。

