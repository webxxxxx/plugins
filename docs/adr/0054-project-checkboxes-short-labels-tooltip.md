# ADR-0054：新建项目勾选项使用短标签，说明移入 tooltip

- 状态：Proposed（2026-12-27；实施票待开）
- 关联：`plugins/webxui/package/payload/web/projects/app.js`、`plugins/webxui/package/payload/web/projects/app.css`、`plugins/webxui/package/payload/web/workbench.html`

## 背景

新建项目弹窗两个勾选项当前标签为“无页面应用（跳过原型/G2）”“跳过完成核对与 code review（快速交付）”，横向拥挤。用户要求标签改成“无页面应用”“快速交付”，其余说明放到 `?` tooltip 里。

## 事实

- `projects/app.js::formDialog` 渲染 checkbox 时只输出 `<label><input><span>{label}</span></label>`，不支持 hint。
- `newProject()` 字段 label 为长文案；`renameComplexProject()` 也使用长文案。
- 工作台侧 `workbench.html` 创建表单同样有两个长标签 `#wb-headless`、`#wb-skip-review`。
- 项目行为由 `headless`、`skip_review` 布尔值控制，label 文案不影响逻辑。

## 决策

1. `formDialog` checkbox 支持 `hint`：标签显示短 label；若提供 `hint`，在 label 后渲染 `<span class="field-hint" title="{hint}" aria-label="{hint}">?</span>`，并给 label 加 title。
2. `projects/app.js` 新建/重命名项目：
   - `无页面应用`（hint：`跳过原型/G2（无页面应用）`）；
   - `快速交付`（hint：`跳过完成核对与 code review（快速交付）`）。
3. `workbench.html` 两个勾选项同步短标签 + `<span class="wb-hint-tip" title="...">?</span>`；`projects/app.css` 增加 `.field-hint` 样式。
4. 测试：workbench-ui 增加 HTML 短标签/hint 静态断言；只升 WebXUI（0.3.188）。

## Implementation

待实施后回写。

## Verification

待实施后回写。
