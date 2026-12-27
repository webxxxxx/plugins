# ADR-0045：详情页“返回”按来源回退；票据评论去掉背景色

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/package/payload/web/{workbench.html,workbench.js,workbench-model.mjs,workbench.css}`、`scripts/workbench-ui-test.mjs`

## 背景

用户反馈两处详情 UI 问题：所有详情页顶部按钮写“返回列表”，但票据可从需求详情进入，应该“从哪进来的返回哪去”并统一叫“返回”；票据评论（尤其完成评论）有卡片背景/绿色底色，用户不想要这种背景颜色。

## 事实

- `workbench.html` 详情顶部 `#wb-detail-back` 文案/aria-label 都是“返回列表”。
- `workbench.js`：`state.detail` 只保存当前详情；`backFromDetail` 直接 `state.detail=null; loadSelected()` 回项目列表；`openRequirementDetail`、`openTicketDetail`、release 行点击都直接覆盖 `state.detail`，不记录来源。需求详情的相关 ticket 通过 `openTicketDetail` 进入，返回会跳过需求详情直接回列表。
- `workbench.css` 中 `.wb-comment` 用 `--wx-color-surface-2` 背景+边框；`.wb-comment.completion` 用 `--wx-color-success-soft` 背景+绿色边框。评论完成高亮已有“完成”绿色标签与 `isCompletionComment` 判定。

## 决策

1. **详情栈**
   - `state.detailStack` 记录进入当前详情前的详情（只保存详情 key：`{type,id,effort?}`）。
   - 打开详情（requirement/ticket/release）时：若当前没有详情，清空栈；若当前详情与即将打开的不同，先 push 当前详情；重复打开同一详情不 push。点击项目/切换项目/清空详情/删除当前需求时清空栈。
   - 返回按钮：优先从栈 pop 上一个详情并恢复渲染；栈空才回项目列表（`state.detail=null; loadSelected()`）。详情栈只保留在页面内存，刷新页面仍从列表/当前无详情开始。
   - 按钮文案/aria-label 统一改为“返回”（不再写“返回列表”）。
   - 抽纯函数 `sameDetail(detail, other)`、`pushDetailStack(stack, current, next)`、`popDetailStack(stack)` 放 `workbench-model.mjs`，`workbench.js` 复用，便于单测。
2. **评论样式**
   - `.wb-comment` 去掉背景色/卡片边框/圆角，改为普通列表行（保留间距和底部分隔线；最后一条无底线）；删除 `.wb-comment.completion` 的绿色背景/边框规则。
   - `isCompletionComment` 与“完成”绿色文字标签保留，继续在头部右侧标记完成评论；其余作者/时间/正文样式不变。
3. **测试与发布**
   - `workbench-ui-test.mjs` 增加 sameDetail/pushDetailStack/popDetailStack 断言；更新测试数。
   - WebXUI 只升版本并部署；页面刷新后从列表进需求进票据再返回应回需求详情，再返回回列表；评论无背景色。

## 取舍

- 不把详情写入 hash 路由（现有项目路由只有 project）：保持现有路由，来源用内存栈；刷新/直接打开时没有来源，只能回列表。
- 评论仍保留完成标签高亮，但不再使用背景/边框色块，满足“不需要这种背景颜色”。

## Implementation

- 实施分支 `feat/143`（#143）；WebXUI 0.3.180（仅前端资产）。
- `workbench-model.mjs` 新增 `sameDetail`、`pushDetailStack`、`popDetailStack`；`workbench.js` 增加 `state.detailStack` 与 `beginDetail`，requirement/ticket/release 打开时压入来源；`backFromDetail` 先 pop 恢复上一详情，栈空才回项目列表；切换项目/无项目/删除需求清空栈。
- `workbench.html` 返回按钮 aria-label 与文案改为“返回”。
- `workbench.css` 评论行去掉背景/卡片边框，改普通列表行（保留间距与底部分隔线），删除 `.wb-comment.completion` 绿色背景/边框；完成标签与作者/时间/正文不变。
- `workbench-ui-test.mjs` 新增详情栈纯函数断言（**22 passed**）。

## Verification

- `node scripts/workbench-ui-test.mjs`：**22 passed**；`node --check` model/js/requirements 通过。
- WebXUI 全量 `cargo test`：**238 passed**（本轮仅前端资产）。
- 真实宿主（2026-12-27，webxui 0.3.180）：安装目录静态检查确认返回按钮文案/aria 为“返回”、model 含 sameDetail/pushDetailStack/popDetailStack、JS 含 detailStack 与 beginDetail、CSS 评论行 `background: transparent` 且无 `.wb-comment.completion` 绿色背景规则；页面从列表→需求→票据→返回→需求→返回→列表由用户刷新目视（无自动化浏览器截图测试）。
- 限制：详情来源栈仅存内存，刷新/直接打开详情无来源时回列表；评论完成仍以“完成”绿色标签标记。
