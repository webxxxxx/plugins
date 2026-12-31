# ADR-0174：Agent 会话切换保留主聊天历史位置

- 状态：Superseded（2026-12-31，由 ADR-0175 撤回）
- 撤回说明：用户反馈会话切换后的历史滚动卡顿，并明确要求还原上次更改；已由 ADR-0175 撤回实现，下文保留当时记录与验证证据。
- 关联 issue：#259
- 关联代码：`plugins/agent/package/payload/web/agent.js`、`plugins/agent/package/payload/web/agent-scroll-state.js`、`plugins/agent/tests/ui-dom.test.mjs`、`plugins/agent/tests/agent-scroll-state.test.mjs`、`plugins/agent/README.md`

## 背景与用户要求

用户在 Agent 会话里向上查看历史消息，切换到另一个会话后再切回来，期望继续停在原来的查看位置，而不是被带回消息底部。用户进一步要求切换过程不要出现明显的跳转感。

## 当前事实（main `971f4a0`）

- Agent 消息区是虚拟列表，滚动位置由 `view.followBottom` 和每个消息块的估算/实测高度共同决定；同一会话内的 main、子会话、文件页签已经用 `view.tabScroll` / `view.fileScroll` 保存位置，但没有任何按会话 id 保存主聊天位置的状态。
- `applyState(data)` 检测到会话 id 变化时，将 `view.followBottom` 强制设为 `true`，清空 `view.childTabs`、`view.fileTabs`、`view.fileScroll` 和 `view.tabScroll`，并把 `activeTab` 重置为 `main`；因此切回原会话时之前的主聊天位置已经丢失。
- `session_state` 只返回当前会话最近的尾部消息窗口，并带 `messages_offset`、`messages_total`、`user_turns_before`。更早历史需要前端用 `session_view` 按 `offset`/`limit` 分页读取；前端现有 `loadOlderMessages` 每次最多向前取 80 条。
- 会话切换链路是 `switchSession` → `session_switch` → `session_state` → `applyRefreshState`。`applyRefreshState` 当前先 `applyState` 再 `paintMessages`，之后才等待页头/导航等异步任务完成。
- 虚拟列表锚点 `virtualAnchorFor` 当前记录 `{index, turnNumber, userTurn, firstMessage, offset}`。`firstMessage` 是消息对象引用，会话重新加载后失效；长回合会被 `splitLargeTurnBlock` 拆成首块（`userTurn` 为该回合号）和后续 continuation 块（`userTurn: null`），仅靠 `turnNumber + userTurn` 无法可靠恢复 continuation 块内的位置。
- 当前 `renderMessages` 只在保存的 `blockLayout.keys` 与当前所有消息块完全等长时复用高度缓存。若切回时消息窗口多出尾部新消息或历史前缀，已测量的高度会被全部丢弃。

## 决策

1. 在 `agent.js` 的 `view` 中增加仅驻留内存的 `sessionScroll`（`Map<sessionId, state>`），只保存主聊天（`main`）的历史位置；子会话 tab、文件 tab 的关闭语义不变，不持久化到 localStorage/后端，页面刷新或插件重启后从头开始。
2. 离开会话时先捕获位置再清理当前会话 tab 状态：当前停在 main 时直接捕捉滚动容器、虚拟列表锚点、保存的布局高度和 `mainMessagesOffset`；当前停留在文件/子会话 tab 时使用 `tabScroll` 中已有的 main 位置。位置保存格式继续复用现有 `{top, followBottom, anchor, layout}`，并补充 `messagesOffset`。
3. 切回目标会话前，先判断目标是否有保存的位置并且 `followBottom === false`。若目标当前返回的 `messages_offset` 比保存窗口更靠后，则在修改任何页面状态、重绘消息之前，按每页最多 80 条通过 `session_view` 预取更早消息，直到窗口起点回到保存的 `messagesOffset`，并把结果合并进待应用的 state payload。这样旧会话视图保持到数据准备完毕，不会先显示目标会话尾部再跳到历史位置。
4. 数据准备好后，按目标保存的布局缓存和锚点在同一轮同步绘制并设置滚动位置：`followBottom === true` 的会话继续跟随最新底部；查看历史的会话保持 `followBottom === false` 并恢复到锚点（块内偏移也保留）。只有当恢复后确实位于底部时才继续跟随。
5. 扩展虚拟列表锚点为 `{turnNumber, turnBlockIndex, userTurn, ...}`：`turnBlockIndex` 表示该块在同 `turnNumber` 中的序号，优先按 `turnNumber + turnBlockIndex` 匹配，解决会话重新加载后对象引用失效以及长回合 continuation 块 `userTurn: null` 无法匹配的问题；保留 `firstMessage` 快速匹配与旧的 `turnNumber + userTurn` 回退。
6. 布局缓存允许前缀复用：保存的块 key 序列是当前块 key 序列的前缀时，复用已保存块的高度/测量标记，新增块使用估算值。块 key 加入 `turnBlockIndex`，避免同一回合多个 continuation 块 key 碰撞。这样切回时只要看到的消息没有在离开期间被改写，虚拟列表总高度与各块偏移保持离开前一致，恢复不需要后续“跳一下再对齐”。
7. 把虚拟列表锚点、布局匹配、滚动状态捕获/恢复和历史窗口预取提取到独立模块 `agent-scroll-state.js`，保持 `agent.js` 只负责页面状态接入；不修改后端接口、不新增插件能力。更新 Agent README 和 runbook 记录行为、边界与验证方式。

## 取舍与边界

- 位置只在当前页面会话内保存，不跨刷新/重启；这是为了不引入存储迁移和跨端一致性问题，符合本次用户场景。
- 只保留主聊天；切换会话仍关闭子会话/文件 tab，避免恢复已释放的文件 URL 或子会话状态。
- 目标会话若要恢复的窗口不在 `session_state` 尾部，会先多发若干次 `session_view`；这是避免可见跳转的必要代价。预取失败时不阻塞会话切换，回退到目标会话尾部并提示，不保留半恢复状态。
- 离开期间如果目标会话被回退、压缩或改写，保存的锚点/布局可能不再存在；此时优先按可匹配的锚点恢复，匹配不到则回退到已保存的 top（并遵守当前布局边界），不修改历史内容。
- 仍不保存输入草稿之外的其它会话 UI 状态；不改变消息发送、流式输出、turn rail 跳转和“回到底部”按钮的既有行为。

## 验证方式

- 新增纯逻辑测试覆盖：锚点跨对象引用按 `turnNumber + turnBlockIndex` 恢复（含 continuation 块）、布局前缀复用、保存状态捕获、历史窗口预取的分页/边界。
- 在 `plugins/agent/tests/ui-dom.test.mjs` 的 headless Edge 真实页面 harness 中覆盖：
  - 两个长会话：A 上滚到中间 → 切 B（在底部）→ 切回 A，A 保持离开前位置且不是底部；A 滚到底后再切走切回仍跟随底部。
  - 分页历史：A 已加载更早历史并停在较早位置 → 切 B → 切回 A，先等待必要的 `session_view` 历史分页，再一次性显示 A 并保持位置；验证没有先出现尾部再跳转。
- 运行 Agent 相关 Node 测试、`node --check`、`git diff --check`，检查 `tools/size-lint.mjs` 不新增违规；构建并安装分支 Agent，在真实宿主 Edge 中验证会话切换位置保持和无明显跳转，再合并 main、重建安装、记录版本/哈希/进程号。

## 实施与验证结果（2026-12-31，#259）

- 实现：`agent-scroll-state.js` 提供虚拟块 key/锚点、布局前缀匹配、滚动状态捕获/恢复和历史窗口预取；`agent.js` 增加按会话 id 的 `sessionScroll` 映射，在会话变化时先保存离开会话的主聊天位置，切回时在 `applyState`/绘制之前按保存的 `messagesOffset` 预取更早历史，再复用布局并同步恢复锚点。`applySavedScrollState` 继续用于同会话 tab 切换；`virtualBlockKeys`/`virtualAnchorFor`/`virtualAnchorIndex` 加入 `turnBlockIndex`，支持长回合 continuation 块和对象引用失效后的恢复。`agent.js` 生产行数从 **9809** 降到 **9807**，没有增加既有超预算文件的规模。
- 自动验证：`agent-scroll-state.test.mjs` 通过（continuation 块锚点、布局前缀、捕获/恢复、历史窗口分页与无操作边界）；`session-state.test.mjs`、`agent-child-session.test.mjs` 等相关 Node 测试通过；`node --check`、`git diff --check` 通过。
- UI DOM（headless Edge 真实页面）：新增「session mid-history round trip」和「session paged history restore」通过；自动加载更早历史、滚动到底部按钮、deep file tab scroll exact restore、轻量切换、turn rail/older history 共 5 个相关场景通过。完整 `ui-dom.test.mjs` 在当前 main 基线同样会先于 `runstate`（`data-runstate=false`）失败；隔离确认 `markdown preview` 与 `file tab scroll memory` 在 main 同样失败，与本次改动无关。
- 真实宿主（分支，Agent 0.41.153 PID **12940**）：Edge CDP 8 项检查全部通过。会话 A「5 保存失败路径…」初始底部 `scrollTop=698` / `maxScroll=698`，加载更早历史后 `scrollHeight=3118`（尾部窗口为 1264），定位 `scrollTop=60`；切到会话 B「查询有哪些逆向工具」（`maxScroll=1481`、底部）再切回 A：在人为延迟 `session_view` 600ms 期间界面仍停留在 B，观察到 `session_view(session_id=session-1798586296811766405, offset=0, limit=14)`，随后 A 恢复 `scrollTop=60`、`scrollHeight=3118`、更早内容可见、回到底部按钮可见且不在底部。A 回到底部后切走再回，最终 `scrollTop=698` / `maxScroll=698` 且按钮隐藏。页面无脚本异常；唯一 404 为宿主既有 `favicon.ico`。
- 分支包：Agent SPK **12,336,128 B**（sha256 `e48d28f2…b4772b99`），安装二进制 `019bf48f…83ac02d3` 与分支 target release 一致；安装后的 `agent.js`/`agent-scroll-state.js` 与分支源文件 SHA-256 一致。
- 边界：仅保存当前浏览器页面内的主聊天位置，不跨刷新/重启；底部会话优先继续跟随最新消息，不再保留之前加载的更早窗口；子会话/文件 tab 仍随会话切换关闭。
- 合并后 main（`f53edfa`）：重建并安装 Agent 0.41.153 SPK **12,326,400 B**（sha256 `63c01940…3debc933`），安装二进制 `326a40e7…5af5f64d` 与 main target release 一致，Agent PID **10152**；安装后的 `agent.js`/`agent-scroll-state.js`/`index.html` 与 main 源文件哈希一致。main 安装后再次运行同一真实宿主 Edge 8 项检查全部通过，唯一 404 仍为 `favicon.ico`，活动会话仍为原来的 `session-1798586296811766405`。
