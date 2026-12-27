# ADR-0038：区分票据“实施中”和“待实施”状态颜色

- 状态：Proposed（2026-12-27；实施票待开）
- 关联：`plugins/webxui/package/payload/web/workbench-{workitems,details,view,model}.mjs`、`workbench.css`

## 背景

用户截图指出开发 tab 的票据列表里，“实施中”（doing）和“待实施”（todo）显示为同一种蓝色圆点/文字，无法一眼区分。需要区分这两个状态的颜色，且列表、详情、需求内嵌票据行保持一致。

## 事实

- `workbench-workitems.mjs`：状态徽标写死 `item.status === "done" ? "done" : "pending"`，`todo` 与 `doing`、`blocked` 都落到 `pending`。
- `workbench-details.mjs::renderTicketDetail`：状态行同样是 `item.status === "done" ? "done" : "pending"`。
- `workbench-view.mjs` 需求详情内嵌票据行：`ticket.status === "done" ? "done" : "pending"`。
- `workbench.css` 当前只有 `.wb-badge.done`（绿）、`.wb-badge.pending`（蓝）、`.wb-badge.danger`（红）；design tokens 已有 `--wx-color-warning`（琥珀）和 `--wx-color-success/danger/primary`。
- `workbench-model.mjs` 的 `TICKET_STATUS_LABELS`（需求内嵌行）和 `workbench-workitems.mjs`/`workbench-details.mjs` 各自维护票据状态标签；无统一的状态→色调纯函数。

## 决策

1. 在 `workbench-model.mjs` 新增纯函数 `ticketStatusTone(status)`：
   - `todo` → `warning`（待实施，琥珀）
   - `doing` → `pending`（实施中，沿用蓝色主色）
   - `blocked` → `danger`（被阻塞，红）
   - `done` → `done`（已完成，绿）
   - 其它/未知 → `pending`
2. 三个渲染点（`workbench-workitems.mjs` 开发 tab 列表、`workbench-details.mjs` 票据详情状态行、`workbench-view.mjs` 需求内嵌票据行）统一使用 `ticketStatusTone`；需求 tab 自身的需求状态色调不变（本次只动票据状态）。
3. `workbench.css` 增加 `.wb-badge.warning { color: var(--wx-color-warning); }`；继续使用现有 `pending/done/danger` 类，不引入新颜色 token。
4. 测试：`workbench-ui-test.mjs` 增加 `ticketStatusTone` 对 todo/doing/blocked/done/未知的断言；必要时补渲染回归。版本只升 WebXUI。

## 取舍

- 选择“待实施 warning（琥珀）+ 实施中 pending（蓝）”：符合现有视觉 token，已完成绿、被阻塞红与现有语义一致；没有改变徽标形状/圆点或文案，仅换色，风险最小。
- 不修改后端状态、不改变需求状态颜色、不改 `blocked` 的红色。

## Implementation

待实施后回写。

## Verification

待实施后回写。
