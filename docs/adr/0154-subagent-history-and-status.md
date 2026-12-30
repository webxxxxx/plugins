# ADR-0154：子代理会话补齐全历史并正确识别已完成状态

- 状态：Accepted（2026-12-31）
- 相关：ADR-0046（子会话运行状态与图标）、ADR-0153（无页面应用提示词）

## 背景与当前事实

- 用户反馈两个子代理展示问题：子代理第一轮应显示派发给它的用户任务，但打开子会话后看不到；已经结束的子会话却显示“已中断”。
- 真实数据（当前 agent 插件数据目录）：
  - 根会话 `session-1798648759725936901` 的子会话 `session-1798649393757146703`：`session_view` 返回 `messages_total=117`、`messages_offset=84`，返回的 33 条消息第一条是 tool；其日志第 1 条记录是用户任务“只读调研，不要修改任何文件。目标仓库：https://github.com/sai2fast/zword…”。另一个子会话 `session-1798648803268614802` 为 `messages_total=80`、`messages_offset=49`，同样首轮不在返回帧中。
  - 两个子会话的日志末尾都是 `message_blob`（role=assistant，如 40,611 B / 40,280 B）加 `usage`；`agent.subagent_children` 实际返回两者 `status: "interrupted"`、`error: null`。它们不是运行中，而是正常结束。
- 首轮缺失根因：后端 `session_view` 按响应帧预算返回最近一段消息，并带 `messages_offset`。主会话 UI 的 `loadOlderMessages`/`ensureHistoryForTurn` 会按 offset 继续向前加载，但 `agent.js::loadChildSession` 只调用一次 `session_view` 并直接使用 `data.messages`，忽略 offset；子会话标签页也没有补载历史的路径。
- 状态误报根因：`JsonlSessionStore::read_recent_records` 返回原始记录，未展开 `MessageBlob`；`child_session_status` 遇到 `MessageBlob` 直接返回 `"interrupted"`。当最后一条 assistant 文本超过 blob 阈值（当前真实会话即如此）时，即使正常结束也会被判中断。`read_recent_records` 目前只有子代理状态收集和 core 日志测试在用。
- UI `subagentStatusLabel` 已有 failed→失败、interrupted→已中断、running→运行中，done 没有文案；即使后端修正为 done，列表也不会明确显示“已完成”。
- `plugins/agent/package/payload/web/agent.js` 已超出文件行数预算，当前 `tools/size-lint.mjs` 报告其为存量违规；本次不得继续增大该文件，需把子会话历史加载逻辑抽到新模块。

## 决策

1. **子会话按页加载完整历史**
   - 新增 `agent-child-session.js`，导出可单测的 `completeChildHistory`、`mergeChildMessages` 与 `createChildSessionLoader`；把 `agent.js` 中的 `loadChildSession` 迁移过去，只在 `agent.js` 保留创建 loader 的少量代码和 import。
   - 首次打开/刷新子会话：先请求最新帧（`session_view` 无 offset/limit），若 `messages_offset > 0`，以每页 80 条向前调用 `session_view(offset, limit)`，直到 `messages_offset == 0` 或达到 200 页上限；将每页前面拼接，保留首轮用户任务。
   - 已有完整历史后的刷新：只取最新尾帧，用 `mergeChildMessages(previous, latest)` 按 `messages_offset` 替换尾部；当最新 total 小于缓存长度（rewind/清空）、最新 offset 大于缓存长度（出现缺口）或无法合并时，回退到完整重载。
   - 全量补齐只在首次加载或回退时发生；子会话运行中的 `subagent_progress` 刷新复用完整历史并合并尾帧，避免每事件重新拉全部页面。
   - 读取失败沿用现有 `读取子会话失败` 提示；返回第一页尚未到达 offset 0 时不标记 complete，下次刷新继续尝试。
2. **尾记录先展开 Blob 再判定状态**
   - `read_recent_records` 对每条记录调用 store 的 `hydrate_record`，使 `MessageBlob` 变为带完整 `Message`（包括 `tool_calls`）的记录；若 blob 读取失败，保留原始记录，避免单个损坏 blob 让整个子代理列表失败并继续按 interrupted 保守处理。
   - `child_session_status` 无需改变判定规则：展开后的末尾 assistant 且无 tool_calls 判 done，带 tool_calls 或错误仍判 interrupted/failed；保留 `MessageBlob` 兜底分支。
   - 增加 core 测试：写入一个超过 blob 阈值的 assistant 消息记录，确认 `read_recent_records` 返回展开后的 `Message`；并保留子会话状态现有测试。
3. **done 显示“已完成”**
   - `subagentStatusLabel('done')` 返回“已完成”；failed/interrupted/running 现有文案不变。更新 UI DOM 测试与 state 单测。
4. **回归与验证**
   - JS：新增子会话历史 loader 的 Node 测试，覆盖：尾帧 offset>0 时补齐到首轮用户消息、已有完整历史刷新只合并尾帧、缺口/回退时触发全量重载。运行 `node --check`、相关 Node 测试和 agent UI DOM 子代理用例。
   - Rust：core 日志测试与 agent 全量测试；`tools/size-lint.mjs` 不新增违规，`agent.js` 行数不增加。
   - 安装后真实验证：打开 `zword` 根会话的子会话，首条消息是用户任务；`agent.subagent_children` 两个已结束子会话返回 `status:"done"`，列表显示“已完成 · read”。

## 取舍与边界

- 子会话首次打开需要多几次 `session_view` 请求；只对打开/刷新的子会话发生，且最多 200 页（80 条/页）。超出上限的极端会话不会显示最早期历史，不静默伪装成完整。
- `session_view` 返回的单条消息仍受帧预算裁剪；历史加载是多页拼接而非绕过预算。主会话原有按需加载逻辑不变。
- blob 读取失败时回退 raw 记录，状态保守显示 interrupted；这不会修复缺失/损坏的 blob 文件，但不会阻断子会话列表。
- 已有进行中的旧子会话标签页需刷新/重新打开；本轮不改历史日志内容。
- `agent.js` 迁移 loader 后行数应净减少；新增模块符合 ≤700 生产行预算。

## 验证结果（2026-12-31）

- Rust：agent core 全量 **416 passed / 0 failed**（含新增 `recent_records_expand_message_blobs_for_child_status`；该测试同时验证正常 blob 展开为 `Message` 和 blob 缺失时保留原始 `MessageBlob` 的兜底）；agent 插件全量 **213 passed / 0 failed**。原有 `child_session_status_uses_tail_outcome` 通过。
- JS：`node --check` 检查 `agent.js`、`agent-child-session.js`、`agent-session-state.js` 通过；新增 `agent-child-session.test.mjs` 的三组断言通过（尾帧 offset=84 时经两页补齐 117 条且首条是用户任务、尾帧合并与缺口检测、首次全量加载后刷新只请求尾帧）；`session-state.test.mjs` 的 `done → 已完成` 断言通过。
- 文件预算：`agent.js` 迁移 loader 后 size-lint 统计生产/总行数由 **9901 → 9874**，净减少 27 行；新增 `agent-child-session.js` 120 行，低于新文件预算。`tools/size-lint.mjs` 仍只报告仓库原有的 5 条/4 个文件违规，本次没有新增违规。
- 安装：重建 agent 0.41.153 SPK（12,316,160 B，SHA-256 `8c1f363e...f392cc9`），PID **18656**；安装的 `agent.js`、`agent-child-session.js`、`agent-session-state.js` 均与源码 SHA-256 一致。
- 真实 API：`agent.subagent_children(session_id=1798648759725936901)` 返回两条子会话 `session-1798649393757146703`、`session-1798648803268614802` 均为 `status:"done"`、`error:null`。
- 真实 UI（headless Edge，插件真实数据）：打开活动根会话后，子会话列表两行均显示“已完成 · read”；点击“zword 全部能力可发现性调研 #2”打开子会话标签，滚动到顶部可见首条用户消息“只读调研，不要修改任何文件…”，页面无 JS 错误；首条用户任务完整出现，后续消息也可继续浏览。
- 已知既有测试问题：`agent/tests/ui-dom.test.mjs` 在无关的 `running state sync` 用例因 `data-runstate="false"` 失败。已在未含本次改动的 `main` 临时 worktree（commit `6d38d37`）复跑，同一位置同样失败，确认不是本次子会话修复引入。
