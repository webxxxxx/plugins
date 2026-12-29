# Agent 对话导航条：按用户消息定位并串行加载历史

- **Date:** 2026-12-30
- **Status:** accepted
- **Related:** [plugins#190](https://github.com/webxxxxx/plugins/issues/190)

## Context

右侧导航条（`plugins/agent/package/payload/web/agent.js` 的 turn rail）用 `history_turns` 生成刻度，点击刻度应跳到对应用户消息的开头。当前实现有两个可复现的问题：

1. `handleTurnMarkClick` 和 `locateSearchMatch` 检查目标是否已加载时同时接受 `block.userTurn === turnNumber` 与 `block.turnNumber === turnNumber`。但 `groupMessagesIntoBlocks` 在消息窗口从回合中间开始、或一个回合被 `splitLargeTurnBlock` 拆成多个块时，会产生 `userTurn: null`、只有 `turnNumber` 的续块。当前会把续块误判成已加载目标，跳过 `ensureHistoryForTurn`；随后 `scrollToTurn` 只能滚到续块顶部，落到 assistant 消息而不是用户消息开头。
2. `ensureHistoryForTurn` 没有与 `loadOlderMessages` 共用加载锁，也没有检查会话/历史 generation。快速连续点击多个尚未加载的刻度会并发请求同一段旧历史，两个响应都可能 `prepend` 到 `view.mainMessages`，造成重复消息和回合编号偏移；点击本身也会出现“已经点过但没有跳到正确位置”的表现。

当前会话的真实数据也落入该条件：消息窗口从一条 assistant 消息开始（`messages_offset=5`、`user_turns_before=3`），而导航条包含更早的 17 个回合。

3. 2026-12-30 真实页面复测发现上述修复仍不够：后端 `session_view` 分页把 `user_turns_before` 算成 `会话总 user 消息数 - 当前页帧保留下来的 user 消息数`。该公式只对一直读到会话末尾的尾部帧成立；`session_view offset=0, limit=5` 在 18 个用户回合的会话里返回 15（正确应为 0）。前端加载旧消息后用错误值覆盖 `mainUserTurnsBefore`，把已加载消息整体编号后移，导致导航刻度找不到目标用户锚点、点击无响应或定位不准。

## Decision

- 导航“目标已加载”和虚拟列表定位只认真正的用户消息块：`block.userTurn === turnNumber`；非虚拟列表只认 `[data-agent-turn="${turnNumber}"]` 的用户消息锚点。续块不能代替用户消息锚点。
- `scrollToTurn` 在找不到用户消息锚点时返回失败而不是退化到续块/块容器；点击和搜索跳转在加载历史后再按用户消息锚点定位。
- `ensureHistoryForTurn` 复用 `view.historyLoading` 做加载互斥，并增加单飞 in-flight 请求：已有 ensure 或普通旧消息加载进行时，后续点击等待它完成后再重新检查目标；请求完成后若会话/`historyGeneration` 已变化，丢弃结果且不写回 `view.mainMessages`。`loadOlderMessages` 与 ensure 不再同时修改消息窗口。
- 存储层 `MessageSlice` 携带稳定消息序号之前的 `user_messages_before`：完整段累加 manifest 的 `user_messages`，起始段按记录索引统计。插件分页改为 `user_turns_before = slice.user_messages_before + 本页帧裁剪丢弃的 user 数`，不再用会话总 user 数倒减本页保留数。
- 不改变 `history_turns` 的返回形状、导航条渲染和普通旧消息分页语义；不新增顶层工具或后端接口。

## Verification

- UI DOM 回归：
  - 消息窗口从回合中间开始时，点击该回合刻度会调用 `session_view` 加载更早消息，并把用户消息锚点定位到滚动容器顶部 16px，活动刻度同步；
  - 连续点击两个尚未加载的刻度只发起一次旧历史加载，消息不重复、最终定位到后点击的回合；
  - 既有 turn rail 滚动/点击、搜索定位与旧消息加载测试继续通过。
- `node plugins/agent/tests/ui-dom.test.mjs`；`cargo test --offline`（`plugins/agent`）；`node tools/size-lint.mjs`；`git diff --check`。
- 后端回归：core `read_messages` 覆盖任意偏移/页尾的 `user_messages_before`；插件 `session_view` 覆盖 `offset=0/3/4/尾后` 的 `user_turns_before`，并验证真实 18 回合会话页 `offset=0, limit=5` 返回 0。

## Verification results（2026-12-30）

- 本机 Edge 的 `--dump-dom` 无标准输出，改用临时 CDP 驱动执行 `ui-dom.test.mjs` 的导航条测试段：既有 3 条（滚动活动刻度、点击定位、旧历史保持视口）与新增 2 条（回合中间窗口、快速连续点击）共 5 条全部通过；临时驱动文件已清理，正式回归仍留在 `ui-dom.test.mjs`。
- `plugins/agent`：`cargo test --offline` 197 项通过。
- `node tools/size-lint.mjs`：既有 5 项存量违规未变化；`agent.js` 本次增加 43 行（仍为既有 `agent.js` 超预算项）。
- `git diff --check` 通过；`node --check` 对 `agent.js` 与 `ui-dom.test.mjs` 通过。

## 追加根因与修复结果（2026-12-30）

- 首次修复后真实页面复测仍失败，定位到后端 `session_view` 分页字段：`user_turns_before` 曾按“会话总 user 数 - 本页保留 user 数”计算，分页场景错误（`offset=0,limit=5` 返回 15，正确为 0）。加载旧消息后前端回合编号整体后移，导致导航刻度找不到用户锚点。
- 修复提交 `7293dc2`：`MessageSlice` 增加 `user_messages_before`（完整段累加 manifest 的 `user_messages`，起始段按记录索引统计），插件改为 `页前 user 数 + 本页帧裁剪丢弃的 user 数`。
- 部署后真实接口核对：`offset=0/3/5/8/30/50/56` 的 `user_turns_before` 为 `0/2/3/4/15/17/18`；真实部署页面在 webxui 会话逐一点击全部 18 个刻度，18/18 均出现目标用户锚点、位置 `16px`、活动刻度一致。
- 验证：`plugins/agent/core` 全量通过（新增 core 分页 `user_messages_before` 断言）；`plugins/agent` 198 项通过（新增插件分页 `user_turns_before` 测试）；size-lint 既有 5 项存量违规未变化；`git diff --check` 通过。
