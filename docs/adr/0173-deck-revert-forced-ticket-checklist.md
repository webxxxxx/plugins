# ADR-0173：撤回已完成 deck ticket 正文清单的强制全勾，恢复按正文真实状态显示

- 状态：Accepted（2026-12-31）
- 取代：ADR-0172 中「`detail.isOpen === false` 时 `forceTaskChecked: true`」的决策
- 相关：ADR-0172（已完成 ticket 正文清单按已勾选显示，已被本 ADR 撤回）
- 关联代码：`plugins/deck/package/payload/web/{deck-markdown.js,deck-panel.js}`、`plugins/deck/tests/markdown.test.mjs`、`plugins/deck/README.md`

## 背景与用户决定

ADR-0172（#257）为了让已关闭 ticket 的正文验收清单显示为已完成，在 ticket 详情渲染时按 `detail.isOpen === false` 强制把所有任务项渲染为 checked。用户随后追问：如果任务只开发了一部分，是否也会全部显示完成。核对后确认该方案存在误标风险：票状态只能说明 ticket 是否关闭，不能证明正文每一条清单项都已完成；关闭状态还包括取消或不修复等情况。用户明确要求撤掉“关闭即全部勾选”。

## 当前事实（2026-12-31）

- ADR-0172 的实现使用 `renderMarkdown(source, { forceTaskChecked: true })`，在 `deck-panel.js` 中仅对 ticket 详情正文、且 `detail.isOpen === false` 时传入；因此任何已关闭 ticket 的所有 `- [ ]` 都会被显示为已勾选，即使实际只完成一部分，或关闭原因是 cancelled / wontfix。
- DSH deck 中看到的“完成部分会更新”实际是 `deck_issue_patch` 的 `progress: {percent, note}` 写入票面 `## 进度` 区（`- 进度：X%（时间）：说明`），以及 Agent 在关闭前把真实状态写进正文；DSH 的 Markdown 渲染器仍按原文 `- [x]` 决定 checkbox，不会把 `- [ ]` 自动改成 `- [x]`。本机工作区带进度记录的 DSH ticket 中，checkbox 仍为 0 个 `[x]`；进度区与逐项 checkbox 没有对应关系。
- svcd deck 面板的 ticket 详情正文由 `markdownNode(detail.body)` 渲染，正文包含 `## 进度` 区；只要 Agent 在正文写入 `- [x]` 或进度记录，开发中/已关闭 ticket 都会按原文显示（进度区不会被隐藏）。
- 测试项目 `D:\test\.scratch\todo-req-0001` 的 7 张已关闭 ticket 正文仍各有 7–9 个 `- [ ]`、0 个 `[x]`；撤掉强制全勾后它们会如实显示未勾选，票级完成仍由列表/详情顶部绿色对勾和“已完成”状态体现。

## 决策

1. 删除 `deck-markdown.js` 的 `forceTaskChecked` 选项及 `parseList` / `renderBlocks` 的透传参数；`renderMarkdown` 恢复为只按正文 `- [x]/[X]` 决定 checkbox 状态。
2. `deck-panel.js` 的 `markdownNode(source, extraClass = '')` 去掉渲染选项；ticket 详情正文恢复为 `markdownNode(detail.body)`，评论与正文均按原文显示，不再读取 `detail.isOpen` 来改写 checkbox。
3. 保留任务清单复选框的 `disabled` 语义与无多余空格的输出；不修改票面 Markdown、后端能力、进度区语义、ticket 状态或其他 UI；本次不新增改写票面的写入功能，也不改开发流程提示词。
4. 更新 `markdown.test.mjs`：移除 `forceTaskChecked` 相关断言，保留默认渲染对普通/嵌套/引用块任务项与已勾选状态的覆盖；更新 README/ADR/runbook；真实面板验证已关闭 ticket 中混合的 `- [ ] / - [x]` 不被强制统一。

## 取舍与边界

- 已关闭但正文仍写 `- [ ]` 的 ticket 会再次显示未勾选。这是准确反映票面真实逐项状态的结果；如果希望已完成项显示勾选，应在开发过程中由 Agent/开发者把对应项改为 `- [x]`（并由 Agent 在收尾时核对），或在后续单独设计写入链路。面板不再替 Agent 推断。
- 进度区（DSH 的 `## 进度`）继续按正文 Markdown 显示；它表示百分比/说明，不映射到 checkbox，不能据此推断某一条验收项是否完成。
- 不自动修改用户票面，不恢复已删除 worktree，不改 `test` 项目待办应用或其他插件。

## 验证方式

- Node：`markdown.test.mjs` 断言默认渲染下未勾选/已勾选状态、嵌套与引用块任务项按原文显示；相关 JS `node --check`、模型测试、`git diff --check`。
- 真实宿主：构建并替换安装 deck，打开 `D:\test` 已完成 ticket `01-state.md`，断言正文 9 个 checkbox 仍为 `disabled` 且**全部未勾选**（与原文一致）；用临时 fixture 验证一张已关闭 ticket 中 `1 勾选 + 1 未勾选` 不会被强制统一；无运行时错误。
- 合并后 main 重建安装并记录版本、哈希、进程号；更新 ADR/runbook、推送、关票、清理 worktree。

## 实施与验证结果（2026-12-31，#258）

- 实现：从 `deck-markdown.js` 删除 `forceTaskChecked` 参数及 `parseList` / `renderBlocks` 透传，`renderMarkdown(source)` 恢复按原文 `- [x]/[X]` 决定 checkbox；`deck-panel.js` 的 `markdownNode(source, extraClass = '')` 去掉渲染选项，ticket 详情正文恢复 `markdownNode(detail.body)`，不再读取 `detail.isOpen` 改写 checkbox。保留禁用的 checkbox 输出与进度区 Markdown 渲染；未改票面、后端、进度能力与提示词。`deck/README.md` 同步恢复说明，ADR-0172 标记为 Superseded。
- 自动验证：`markdown.test.mjs` 通过（默认未勾选/已勾选状态，嵌套与引用块按原文显示）；`model.test.mjs` 通过；相关 JS `node --check`、`git diff --check` 通过；Deck Rust **84 + 4 passed**。代码与测试中已无 `forceTaskChecked` 引用。
- 真实宿主（分支安装）：Deck 0.2.45 PID **10700**；Edge CDP **3 项全部通过**、无运行时错误：`D:\test` 已完成 ticket `01-state.md` 正文 **9 个 checkbox 全部未勾选**（与原文一致）；临时 closed fixture 正文 **2 个 checkbox 保持 1 勾选 / 1 未勾选**，且 `## 进度` 区 `进度：50%…只完成第一条的验证` 正常显示。临时 fixture 已删除。
- 分支包：Deck SPK **4,506,624 B**（sha256 `2dfa326f…ddca43e9`），安装二进制 `347be62e…81473622` 与分支 `target/x86_64-pc-windows-msvc/release/deck.exe` 一致。
- 边界：已关闭但正文仍写 `- [ ]` 的票会按原文显示未勾选；票级完成仍由列表/详情顶部绿色对勾和“已完成”状态显示；逐项完成需要 Agent/开发者写入 `- [x]`，本次不新增写入逻辑或提示词变更。
- 合并后 main（`81c74de`）：重建并安装 Deck 0.2.45 SPK **4,506,624 B**（sha256 `968aa119…3decbfc7`），安装二进制 `7ca9ff4e…d76c024e` 与 main `target/x86_64-pc-windows-msvc/release/deck.exe` 一致，Deck PID **12012**；安装后的 `deck-markdown.js`/`deck-panel.js` 与已做真实 Edge 面板验证的分支文件 SHA-256 完全一致，且 `deck-panel.js` 已恢复到 #257 前内容。
