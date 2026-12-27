# ADR-0074：槽位约束硬提示与错误修复提示加固

- 状态：Accepted（2026-12-28；实施票 #173）
- 关联：WebXUI 源码 `src/edit-core/prompts/express.ts`、`src/edit-core/prompts/ops.ts`、`src/edit-core/prompts/request.ts`、`tests/editor-component-guide.test.ts`、ADR-0073

## 背景

ADR-0073 已把 catalog 的 `slotAccepts` 自动写进组件指南，并修正了 Button/Approve 的错误说明；但用户反馈同类 `cardCircle 的 child 槽位不接受 Row` 仍可能出现。说明只把契约放在很长指南的每个组件 slots 行里，模型仍容易在长上下文中忽略；错误重试提示 `refineRepair` 也没有直接重申槽位允许清单。

## 事实

- Express/ops 系统提示非常长（22/20 条硬约束 + 组件指南 + skill）；`componentUsageGuide` 现在每个受限槽位带 `（只接受 …）`，但位置在组件条目中，模型仍可能在生成 `Row` 后才发现。
- `refineRepair` 的 express 版本列出了很多修复条件，但没有槽位接收清单/Button-Aprrove 的 inline 限制提示；ops 版本同样没有。
- 校验器本身正确，问题在生成前提示与失败后修复提示的可发现性。

## 决策

1. Express 硬约束第 6 条（槽位）补充：受限槽位以指南 slots 行括号里的「只接受 …」为准；Button/Approve child 只接受 inline 内容、不能放 Row/Column；复杂布局放外层容器。
2. Ops 硬约束第 13 条同步同一规则。
3. `refineRepair`（express 与 ops）追加槽位允许清单与 Button/Approve inline 限制提示，保证重试时模型直接看到正确约束。
4. 新增组件指南/提示测试断言 express/ops/refineRepair 均包含该硬提示；重建 edit-core/editor 并同步，发布 webxui 新版本。

## Implementation

- `src/edit-core/prompts/express.ts` 第 6 条、`ops.ts` 第 13 条追加「受限槽位还必须遵守 slots 行括号里的「只接受 …」清单...」硬提示。
- `src/edit-core/prompts/request.ts` 的 express/ops `refineRepair` 追加 Button/Approve child inline 限制与槽位清单提示。
- `tests/editor-component-guide.test.ts` 新增硬提示与重试提示断言。

## 取舍

- 不改 `slotAccepts` 数据本身；只增加高信号提示，减少长上下文中的遗漏。
- 仍保留校验器作为最后防线；即使模型偶发违规，也有明确错误与重试提示。

## Verification

- `pnpm vitest run tests/editor-component-guide.test.ts tests/editor-express.test.ts tests/editor-refine-chat.test.ts`：**29 passed**。
- 已重建 edit-core/editor 并同步；发布 webxui v0.3.210 并部署。

