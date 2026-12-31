# ADR-0172：已完成 deck ticket 的正文任务清单按已勾选显示

- 状态：Superseded（2026-12-31，由 ADR-0173 撤回强制全勾决策）
- 相关：ADR-0015（工作台 UI）、ADR-0170（deck 面板完成态派生）、ADR-0173（本 ADR 的撤回）
- 关联代码：`plugins/deck/package/payload/web/{deck-markdown.js,deck-panel.js}`、`plugins/deck/tests/markdown.test.mjs`

> 注：本 ADR 的 `forceTaskChecked` 强制勾选实现已被 ADR-0173 撤回；ticket 详情 checkbox 恢复按 Markdown 原文显示。以下保留历史背景、决策与验证记录。

## 背景与用户问题

用户问：“deck ticket已完成的票，票内容中check不会勾选上吗”。

核对后的事实：票的完成状态与票正文中的 Markdown 任务列表 checkbox 是两个独立来源。Agent 关闭 ticket 时只改 `status` / `isOpen`，不会把正文里的 `- [ ]` 改写为 `- [x]`，因此面板按原文渲染时已完成的票仍显示未勾选。

## 当前事实（2026-12-31）

- `plugins/deck/package/payload/web/deck-markdown.js` 的 `parseList` 用 `^\[([ xX])\]\s+(.*)$` 识别任务项；生成的禁用 `<input type="checkbox" disabled>` 仅在原文标记为 `x` / `X` 时带 `checked`。`renderMarkdown(source)` 不接收任何展示选项。
- `deck-panel.js` 的 `markdownNode(source, extraClass = '')` 直接调用 `renderMarkdown(source)`；ticket 详情正文调用 `markdownNode(detail.body)`，评论调用 `markdownNode(comment.body, 'deck-comment-body')`，两者共用同一渲染器。
- `test` 项目 `D:\test\.scratch\todo-req-0001` 的 7 张 ticket 均为 `status: closed`（`isOpen=false`），正文分别有 7–9 个 `- [ ]`、0 个 `- [x]`；面板详情因此把验收清单全部显示为未勾选。
- DSH deck 的渲染同样按 Markdown 原文决定 checkbox 状态，关闭票不会改写正文；在 svcd deck 面板读取路径无法拦截 DSH 的写票动作。票面 Markdown 是用户内容，不应在展示时写回。

## 决策

1. 给 `renderMarkdown(source, options = {})` 增加 `forceTaskChecked` 选项，并沿 `renderBlocks` / `parseList` 的嵌套调用传递；当 `forceTaskChecked === true` 时，所有任务列表项（包括嵌套列表和引用块内的列表）都生成 `checked` 的禁用 checkbox，不再依赖原文的 `[ ]` / `[x]`。
2. 只在 ticket 详情的**正文**渲染中传入该选项：`detail.isOpen === false` 时传 `forceTaskChecked: true`。未完成票保持原文勾选状态；评论保持原文状态；标题、状态徽标、筛选、计数和其他入口不变。
3. 不修改 Markdown 票面、不修改后端接口、不在读取时写回 `[x]`；票被重新打开后，下次渲染自然恢复按原文显示。禁用 checkbox 仍不可编辑。
4. 补 `markdown.test.mjs` 覆盖默认渲染与 `forceTaskChecked`（普通列表、嵌套列表、已勾选/未勾选混排），真实面板验证已关闭 ticket 的正文 checkbox 数量与 `checked` 状态。

## 取舍与边界

- 展示层按 ticket 完成状态统一勾选，优点是不改用户数据、也适用于所有历史已关闭票；代价是其他读取 Markdown 原文件的工具仍会看到 `- [ ]`，原始任务项没有真正被勾选。若未来要求源文件也同步，需要改负责关闭票的写入链路（DSH deck 侧的 `deck_issue_patch` / body 写入），不在本插件展示修复范围内。
- 只对 ticket 详情正文生效；评论中的任务清单仍按评论原文显示。未完成票和没有任务的正文不受影响。

## 验证方式

- Node：`plugins/deck/tests/markdown.test.mjs` 断言默认渲染的未勾选/已勾选状态，以及 `forceTaskChecked` 对普通、嵌套、引用内任务项全部勾选；相关 JS `node --check`、`git diff --check`。
- 真实宿主：构建并替换安装 deck，打开已完成的 `test` ticket 详情，断言正文所有 `input[type=checkbox]` 均 `checked` 且 `disabled`，未完成票（临时 fixture 或无 tasks 的票）保持原文状态；评论 checkbox 不受影响（如有）。
- 合并后 main 重建安装并记录版本、哈希、进程号；更新 ADR / runbook 后推送、关票、清理 worktree。

## 实施与验证结果（2026-12-31，#257）

- 实现：`deck-markdown.js` 的 `parseList` / `renderBlocks` 增加并透传 `forceTaskChecked`；`renderMarkdown(source, options)` 在选项为 true 时让所有任务项（含嵌套列表、引用块内列表）生成 `checked` 的禁用 checkbox，并顺手统一为 `<input type="checkbox" disabled>` / `disabled checked>` 无多余空格输出。`deck-panel.js` 的 `markdownNode` 接受选项，ticket 详情正文仅在 `detail.isOpen === false` 时传 `forceTaskChecked: true`；评论仍调用默认渲染。
- 自动验证：`markdown.test.mjs` 通过（默认勾选状态、嵌套/引用内任务项、`forceTaskChecked` 全部勾选、显式 `forceTaskChecked: false` 保持原文）；`model.test.mjs` 通过；Deck Rust **84 + 4 passed**；相关 JS `node --check`、`git diff --check` 通过。既有 deck UI DOM harness 仍在其既有「tracker worktree root」场景失败（与本改动无关，基线已在 ADR-0171 / runbook 记录）。
- 真实宿主（分支安装）：Deck 0.2.45 PID **18500**；Edge CDP **4 项全部通过**、无运行时错误：`D:\test` 的已完成 ticket `01-state.md` 正文 9 个 checkbox 全部 `checked` 且 `disabled`；临时 open fixture 正文 2 个 checkbox 保持原文（1 勾选、1 未勾选）；临时 closed fixture 正文 3 个 checkbox 全部勾选且 `disabled`，同票评论中的任务项仍为未勾选。临时 fixture 已删除，不影响用户项目。
- 分支包：Deck SPK **4,506,624 B**（sha256 `00d9fd57…ea0f803a`），安装二进制 `a461c299…ecc2afa7` 与分支 `target/x86_64-pc-windows-msvc/release/deck.exe` 一致。
- 边界：仅展示层按 `isOpen=false` 强制勾选，票面 Markdown 仍保留原始 `- [ ]`，其他直接读取 Markdown 的工具/DSH deck 面板仍会看到原文；开发中途（票仍 open）不会因进度字段、评论或状态变化自动改 checkbox，需要逐项进度时由 Agent/开发者改正文 `- [x]`；评论清单不受影响。
- 合并后 main（`8bbeaba`）：重建并安装 Deck 0.2.45 SPK **4,506,624 B**（sha256 `0bc7d73b…f315f060`），安装二进制 `7ca9ff4e…d76c024e` 与 main `target/x86_64-pc-windows-msvc/release/deck.exe` 一致，Deck PID **19448**；安装后的 `deck-markdown.js`（SHA-256 `0192586d…d71e9fac`）与 `deck-panel.js`（SHA-256 `abfd117e…937ec301`）与已做真实 Edge 面板验证的分支文件完全一致。
