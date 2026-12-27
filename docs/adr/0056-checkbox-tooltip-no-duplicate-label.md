# ADR-0056：勾选项 tooltip 去掉重复的选项名括号

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/package/payload/web/projects/app.js`、`plugins/webxui/package/payload/web/workbench.html`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景

用户反馈新建项目勾选项的 `?` tip 里还有括号重复显示选项名（如“跳过原型/G2（无页面应用）”“跳过完成核对与 code review（快速交付）”）。

## 事实

- ADR-0054 加 hint 时为了脱离标签也能读懂，把 label 再写进 hint 括号；label 已是“无页面应用”“快速交付”，tip 因此重复。
- `projects/app.js` 新建/重命名字段 hint 与 `workbench.html` 两个 title/aria-label 都是带重复括号的文案；`workbench-ui-test.mjs` 断言也按旧文案写的。

## 决策

1. `projects/app.js` hint 改为：`跳过原型/G2`、`跳过完成核对与 code review`（不含括号重复标签）。
2. `workbench.html` 两个 label 的 title 与 `?` span 的 title/aria-label 同步改为上述说明。
3. `workbench-ui-test.mjs` 更新断言（hint 不含“（无页面应用）”“（快速交付）”，且保留说明关键词）。
4. 只升 WebXUI 0.3.190。

## Implementation

- 实施分支 `fix/155`（#154 票）；WebXUI 0.3.190。
- `projects/app.js` 新建/重命名字段 hint 改为 `跳过原型/G2`、`跳过完成核对与 code review`。
- `workbench.html` 两个 label 的 title 与 `?` 的 title/aria-label 同步去掉重复括号。
- `workbench-ui-test.mjs` 断言更新（匹配短 hint 且断言不含旧重复文案）。

## Verification

- `workbench-ui-test.mjs`：**28 passed**（更新断言后通过）。
- 真实宿主（2026-12-27，webxui 0.3.190 运行中）：安装资产 `projects/app.js` 的 hint 为“跳过原型/G2”“跳过完成核对与 code review”，不再含重复括号标签。
