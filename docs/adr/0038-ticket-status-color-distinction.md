# ADR-0038：区分票据“实施中”和“待实施”状态颜色

- 状态：Accepted（2026-12-27；实施票 [#136](https://github.com/webxxxxx/plugins/issues/136)，已本地与真实宿主验证）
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

- 实施分支 `fix/136`（#136），WebXUI 0.3.174（仅前端资产）。
- `workbench-model.mjs` 新增 `ticketStatusTone(status)`（todo→warning、doing→pending、blocked→danger、done→done、其它→pending）。
- `workbench-workitems.mjs` 开发 tab 列表、`workbench-details.mjs` 票据详情状态行、`workbench-view.mjs` 需求内嵌票据行统一改用它；`workbench.css` 两处徽标样式都补 `.wb-badge.warning { color: var(--wx-color-warning); }`。
- `scripts/workbench-ui-test.mjs` 新增 `ticketStatusTone` 断言（18 项通过）。

## Verification

- `node scripts/workbench-ui-test.mjs`：**18 passed**（新增状态颜色映射测试）；`node --check` 四个修改的 mjs 通过；`workbench.css` 两处警告色规则确认。
- webxui 全量 `cargo test`：**232 passed**（本轮无 Rust 改动）。
- 真实宿主（2026-12-27；webxui 0.3.174）：包已安装并启动，安装目录 `payload/web/workbench.css` 含两处 `.wb-badge.warning` 规则，`workbench-model.mjs`/`workbench-workitems.mjs`/`workbench-details.mjs`/`workbench-view.mjs` 已打包；重启后 dev-run 恢复线程仍正常恢复当前 run（`bg-1798371040470-1` running）。页面目视由用户刷新确认（当前无自动化浏览器截图测试）。
