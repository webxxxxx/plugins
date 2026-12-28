# 0106 删除需求时显式关闭关联未完成实施票

## 背景与事实

- `wb_requirements_delete` 当前在需求有未完成实施票时拒绝删除，提示“需求 req-0009 还有未完成实施票，不能删除：7、8、9、10、11”；删除本身只删除工作台需求记录和关联会话/执行，不删除 deck 历史。
- deck 宿主能力没有 issue_delete；有 `issue_patch`（close/comment），deck 票是历史记录，硬删除也不符合可追溯。
- 前端 `deleteRequirement` 只做一次确认并调用 `wb_requirements_delete`；遇到拦截只能显示错误，用户只能手动逐张处理票。

## 决策

- 后端 `wb_requirements_delete` 增加可选 `close_tickets: boolean`（默认 false）：
  - 默认行为不变：存在未完成实施票时拒绝；
  - `close_tickets=true`：对每个未完成实施票调用 tracker `issue_patch` 关闭并写评论 `需求已删除，关闭关联实施票`，全部成功后继续删除需求，返回 `closed_tickets`。
- 前端删除需求：
  1. 首次按默认调用；若失败且错误含“未完成实施票”，弹二次确认，明确说明将关闭这些票、deck 历史保留；
  2. 用户确认后带 `close_tickets:true` 重试；取消则不做任何修改。
- 不删除 deck effort/spec/历史票，不新增硬删除能力；流程中/阻塞依赖的拦截继续保留。

## 验证

- Rust 测试：默认拦截；`close_tickets=true` 关闭票并删除成功，票状态变 resolved 且评论写入，需求被删除；
- 插件构建安装/前端保留现有确认弹窗。
