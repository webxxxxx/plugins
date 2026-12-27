# ADR-0065：工作台详情评论 Markdown 渲染

- 状态：Accepted（2026-12-27；实施票 [#163](https://github.com/webxxxxx/plugins/issues/163)）
- 关联：`plugins/webxui/package/payload/web/workbench-details.mjs`、`workbench-markdown.mjs`、`workbench.css`

## 背景

Bug #6 详情里 `workbench diagnosis` 评论显示成原始 Markdown（`> ## …`、`**`、反引号等），用户指出“bug 详情里 md 没渲染”。

## 事实

- `workbench-details.mjs::commentItem` 把评论正文放进 `<p class="wb-comment-body">` 并用 `body.textContent = comment.body`，没有经过 `renderMarkdown`；`.wb-comment-body` 还设置了 `white-space: pre-wrap`。
- 工作台已有 `wb-markdown` 样式与 `renderMarkdown`，但 `renderMarkdown` 对 quote 块只把去掉 `> ` 的行当作纯文本行，不会递归解析引用内的标题、列表、粗体等。
- 诊断评论为了避免 deck 的 `##` 截断，正文逐行写成 `> …` 引用块，因此只给评论加 `renderMarkdown` 仍会把引用内的 `##`/列表当普通文本。

## 决策

1. `commentItem` 改为 `div.wb-comment-body.wb-markdown`，调用 `renderMarkdown(body, comment.body || "")`；`.wb-comment-body` 去掉 `white-space: pre-wrap`（Markdown 渲染后按块布局）。
2. `renderMarkdown` 的 quote 分支递归调用 `renderMarkdown(blockquote, block.lines.join("\n"))`，让引用内的标题、列表、行内样式正常渲染；`parseMarkdownBlocks` 的 AST 契约不变。
3. 测试：workbench-ui 静态断言评论使用 renderMarkdown / wb-markdown、quote 递归渲染、CSS 不再对评论 pre-wrap；实际构建验证 bug #6 评论渲染。

## 取舍

- 历史纯文本评论也按 Markdown 渲染；普通文本不受影响，`#`/`*` 等 Markdown 字符会按语法展示。不引入新渲染依赖，沿用现有安全 DOM 渲染器。

## Implementation

- 实施分支 `fix/163`；`workbench-details.mjs` commentItem 使用 `div.wb-comment-body.wb-markdown` + `renderMarkdown`；`workbench-markdown.mjs` quote 分支递归 `renderMarkdown` 解析引用内块；`workbench.css` 评论 body 改 `white-space: normal`。
- workbench-ui 增加评论 Markdown/引用递归/CSS 静态断言。

## Verification

- webxui 全量 `cargo test`：**251 passed**；workbench-ui：**31 passed**。
- 部署 webxui 0.3.199 后确认安装资产包含评论 Markdown 渲染与引用递归逻辑，刷新 bug #6 详情即可看到渲染后的诊断评论。

