# ADR-0041：工单评论补时间与票据详情评论区

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/deck/src/{domain.rs,markdown.rs,markdown_write.rs,local_markdown.rs,agent_tools.rs,hosted_issues/}`、`plugins/webxui/src/workbench/{tracker.rs,dev.rs}`、`plugins/webxui/package/payload/web/{workbench-details.mjs,workbench.js,workbench-model.mjs,workbench.css}`

## 背景

用户要求票据详情展示完成票据的 deck 评论，并给评论补时间（图 3）。当前 deck 评论有作者/正文但没有时间戳，历史评论也无时间；`wb_work_item_get` 只返回评论数量，票据详情没有评论区。

## 事实

- deck `domain::Comment { id, author: Option<String>, body: String }`（serde camelCase）；`agent_tools::issue_get` 的评论数上限来自参数 `comments`，默认 0，返回 `comments:[{author,body}]`；`commentCount` 为总评论数。
- 本地 markdown 评论格式：`## 评论`/`## Comments` 下 `### <作者>` 或 `### comment N`，正文段落；`markdown.rs::extract_comments` 解析出 Comment，旧评论无时间；`markdown_write.rs::append_comment(text, body, author)` 写入；`local_markdown.rs` 多处调用（issue_patch 理由/评论、comment_add 等）。
- 远端 hosted issues 评论来自 provider API，`parse_comment` 只取 id/author/body，未读 `created_at`；`conventions::comment_from_api(id, author, body)` 构造 Comment。
- WebXUI `PeerTrackerHost::issue_get` 调用 deck `issue_get` 未传 `comments`；`wb_work_item_get` 只把 detail 的 body 合并进票据，评论仍为列表投影的 `comments` 数量；`workbench-details.mjs::renderTicketDetail` 无评论区；`workbench.js` 详情请求 `wb_work_item_get` 后 `mergedDetailTicket` 用列表行覆盖详情。
- 当前真实票据评论示例：`workbench failure ...`、`verified`、`workbench verification: build_ok=true, tests_ok=true; ...`。

## 决策

1. **deck 评论时间模型**
   - `Comment` 增加 `at_ms: Option<u64>`（serde camelCase `atMs`，None 时跳过序列化）；旧评论保持 `None`。
   - 本地 markdown 新评论在标题后写入一行 `<!-- deck:at_ms=<毫秒时间戳> -->`，随后空行和正文；`extract_comments` 识别并剥离该行、解析 `at_ms`；无该行的旧评论 `at_ms=None`。`append_comment` 签名增加 `at_ms: Option<u64>`，本地写入统一传 `Some(now_ms())`。
   - `comment_add` 返回带 `at_ms` 的评论；自动写入（关闭理由、workbench failure/verification 等经 local_markdown 的评论）也都带当前时间。
   - 远端评论若 provider API 返回 `created_at`/`createdAt` 等可解析 RFC3339 时间则映射到 `at_ms`；否则为 `None`。不伪造/不回填旧评论时间；UI 对 `None` 显示“时间未知”。
2. **deck API**
   - `issue_get` 的 comments 数组每项增加 `atMs`（可选）；`commentCount` 仍为总数；`comments` 上限参数保持，最大 200。
3. **WebXUI 数据通路**
   - `PeerTrackerHost::issue_get` 请求带 `"comments": 200`；
   - `wb_work_item_get` 保留列表兼容的 `comments` 数量（或原字段），新增 `comment_items`（数组，元素 `{author, body, atMs}`）和 `comment_count`；详情中的 comment_items 不被列表投影覆盖（`mergedDetailTicket` 保留详情 comments）。
   - 列表行不改；仅详情需要评论。
4. **票据详情 UI**
   - 所有票据详情都显示“评论”区（不只已完成），按 deck 返回顺序显示作者（缺失显示“未知作者”）、本地时间（有 `atMs` 用本地到秒格式，否则“时间未知”）、正文（纯文本保留换行）；空时显示“暂无评论”。
   - `verified` 与包含 `workbench verification` 的评论标记为完成评论并高亮（徽标“完成” + 背景/边框提示）；评论较多时区域内部滚动。
   - 不改 Markdown 渲染（避免评论里的命令/路径变形），新增 CSS 使用现有 tokens。
5. **版本与测试**
   - 同时升 deck 与 WebXUI；deck 测试覆盖新评论写/读时间、旧评论 None、远端 created_at 映射、issue_get 返回 atMs；WebXUI 覆盖 work_item_get comment_items 与 UI 纯函数/渲染；真实票据 #1 旧评论显示“时间未知”，新评论带时间。

## 取舍

- 用 HTML 注释元数据行保存时间：不破坏评论标题/正文与旧解析，旧评论不变；历史评论不回填（git 时间不可靠、不同后端无统一来源）。
- 保留 `comments` 数量字段兼容现有 UI/调用方，新加 `comment_items`；后续可评估是否统一为数组。
- 评论正文保持纯文本换行，不启用 Markdown 渲染。

## Implementation

- 实施分支 `feat/139`（#139）；deck 0.2.43 + WebXUI 0.3.177。
- deck：`domain::Comment` 新增 `at_ms`（camelCase `atMs`，None 跳过）；本地 markdown 写入 `<!-- deck:at_ms=... -->`，解析时识别/剥离并设置 at_ms；`append_comment` 增加时间参数，`local_markdown.rs` 的 issue_patch/close/comment_add 等写入统一 `Some(now_ms())`；`comment_from_api` 增 at_ms 参数，hosted provider 从 `created_at/createdAt/created` 解析时间；`agent_tools::issue_get` 评论项输出 `atMs`。
- WebXUI：`PeerTrackerHost::issue_get` 请求 `"comments": 200`；`wb_work_item_get` 新增 `comment_items`（author/body/atMs）与 `comment_count`，保留原 `comments` 数量；`workbench-model.mjs` 新增 `commentTimestamp`/`isCompletionComment`；`workbench-details.mjs` 所有票据详情新增“评论”区（作者/时间/正文、空态、完成评论高亮/徽标、滚动）；CSS 使用现有 tokens；`workbench-ui-test.mjs` 增补 20 passed；FakeTracker 支持 detail comments 并在 `work_item_get` 测试断言 `comment_items/comment_count/atMs`。
- 测试：deck 全量 **82 passed**（含新评论写/读时间与旧评论 None 的断言）；webxui 全量结果待回填；真实宿主验证待发版后补。

## Verification

- deck `cargo test`：**82 passed**。
- WebXUI `workbench-ui-test.mjs`：**20 passed**；webxui 全量 `cargo test`：**237 passed**；work_item_get 评论通路测试通过。
- 真实宿主（2026-12-27，deck 0.2.43 + webxui 0.3.177）：临时 git 项目创建 bug 票并调用 `wb_dev_ticket_fail` 写 workbench failure 评论，随后 `wb_work_item_get` 返回 `comments:1`（兼容计数）、`comment_count:1`、`comment_items:[{author:null, atMs:1798374859686, body:"workbench failure: ..."}]`；临时项目/目录已清理。旧评论 atMs=None / “时间未知”由 deck 解析测试与 UI 纯函数测试覆盖；完成评论高亮由纯函数 + 静态资产检查覆盖，页面目视由用户刷新确认。
- 限制：旧评论不回填；远端仅当 API 提供可解析创建时间才显示；评论正文纯文本换行不渲染 Markdown；评论多时区域内部滚动。
