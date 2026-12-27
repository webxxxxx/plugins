# ADR-0073：槽位接收契约进入 AI 组件指南并修正 Button 说明

- 状态：Accepted（2026-12-28；实施票 #172）
- 关联：WebXUI 源码 `src/edit-core/component-guide.ts`、`src/editor/component-notes.ts`、`tests/editor-component-guide.test.ts`、ADR-0068、ADR-0072

## 背景

用户反馈 AI refine 仍经常出现：

`候选 p1 / 条目 i1：cardCircle 的 child 槽位不接受 Row；允许：Text、Icon、Image、Badge、Avatar、Spinner`

## 事实

- catalog 的 `slotAccepts` 明确约束：Button/Approve 的 `child` 只接受 INLINE_CONTENT（Text/Icon/Image/Badge/Avatar/Spinner）；Field 只接受表单控件；Empty/Result action 只接受 Button/Link/GoBack 等。
- `componentUsageGuide` 的 `slotText` 只打印槽名与槽类型（如 `child:child`），**没有打印 `slotAccepts`**，AI 看不到允许清单，只能等生成后被校验器拒绝。
- `component-notes.ts` 的 Button 说明反而写着「图标+文字用 child 槽放一个 Row/Text/Icon 组合」，与 `slotAccepts` 直接矛盾；AI 按指南生成 Row，必然被编辑器命令层拒绝。Approve 的 child 说明也笼统写“提示内容”，未提示 inline 限制。
- 自动 refine 重试的 `refineRepair` 只给通用错误，不会把槽位允许清单直接补进系统提示。

## 决策

1. `componentUsageGuide` 输出 `slotAccepts`：每个受限槽位形如 `child:child（只接受 Text/Icon/Image/Badge/Avatar/Spinner）`，与 catalog 同源、随 catalog 自动更新；未声明 `slotAccepts` 的槽位保持原样。
2. 修正 `component-notes.ts`：Button 明确 child 只接受 inline 内容，不接受 Row/Column 等布局容器；复杂布局放 Button 外层；图标+文字用 label 加 child=Icon/Text，或使用外层 Row/自定义组件；Approve 的 child 说明同步为 inline 内容限制。
3. 新增组件指南测试：断言 Button 的 slots 行包含 `slotAccepts` 允许清单、Button 说明不再出现 Row/Column 组合、Approve 的 inline 限制可见。
4. 重新生成 edit-core 与 editor 并同步插件，发布 webxui 新版本。

## 取舍

- 不改 `slotAccepts` 本身（Button 内嵌 Row 会产生交互元素嵌套/HTML 语义问题）；改为让契约对 AI 可见并纠正错误说明。
- 不把全部 slotAccepts 展开成超长独立段落，只在对应组件 slots 行附允许清单，保持指南可读。
