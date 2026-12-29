# ADR-0128：自动待发布记录必须在开发完成后出现

## 背景与事实

- 原型阶段打开工作台“发布”页时，界面显示“共 0 个版本 · 1 条待发布”，待发布行是 `5935c67 · 14 个提交`。
- `plugins/webxui/package/payload/web/workbench.js` 在加载项目时无条件调用 `wb_releases_list`，把返回的 pending 行显示为“待发布”。`wb_releases_list` 与 `wb_release_prepare` 都会调用 `release.rs::ensure_pending_record`。
- `ensure_pending_record` 只比较 git HEAD 与最近已发布记录的 `gitHead`，把所有新提交写入 `<workspace>/releases/pending.json`；没有检查需求阶段、G3/开发完成或票据状态。当前项目从未发布过，因此初始化、需求创建、打开/解决 Decision 等 14 个 `chore:` 提交全部被当成待发布；`D:\test\releases\pending.json` 的 `baseCommit` 为 null，HEAD 为 `5935c67`，`commits` 全是工作台管理提交。
- `wb_progress_get` 已从开发工件/票据派生 `gates.G3`，其中 `development_done = artifacts.dev || (tickets.total > 0 && tickets.done == tickets.total)`；原型阶段该值为 false。
- 发布页的“+ 手动发布”走 `wb_release_prepare` + `publish_workspace`，其语义是构建当前工作区快照、等待/不等待未完成票据由既有手动发布规则决定，不应被自动待发布的阶段门禁破坏。

## 决策

1. 自动待发布记录只在项目开发完成（`wb_progress_get.gates.G3 === true`）后创建/刷新；原型、需求、规格以及仍有未完成实施票的开发阶段返回无待发布记录，不展示自动 pending 行。
2. 检查放在 `ensure_pending_record` 内部，使 `wb_releases_list` 和 `wb_release_prepare` 共用同一规则；若已有 `publishing` 记录则保留供进行中发布继续，其它预开发阶段的历史 pending 记录不展示（不主动删除文件，后续 G3 时按同一 HEAD/提交规则刷新）。
3. 手动发布入口保持原语义：`wb_release_prepare` 仍可返回工作区和票据摘要，`publish_workspace` 仍可手动构建；本改动只约束“自动待发布记录”。
4. 不改变已发布记录、发布按钮执行、附件、HEAD/tracked 干净校验与 git 提交范围；不新增阶段字段到发布记录。

## 取舍与边界

- “开发完成”沿用项目级 G3 现有派生口径（dev 工件或全部实施票完成），不另造一套 readiness 状态；混合阶段项目中只要项目级 G3 成立，已有开发成果可进入待发布，未完成的新增需求继续走门禁。
- 原型阶段仍可手动发布当前工作区快照（原产品能力），但不会再出现自动“1 条待发布”的假象。
- 若 tracker 不可用导致无法计算 G3，自动 pending 暂不生成；手动发布不受影响。

## 验证方式

- 新增后端回归：原型项目无发布记录且有 git 提交时 `wb_releases_list` 无 pending；为项目补齐 G3（dev 工件或已完成票据）后同 HEAD 能生成 pending；`wb_release_prepare` 在原型阶段仍返回工作区和票据信息但 `pending_release` 为空。
- 调整既有待发布/发布校验用例，在创建 pending 前建立开发完成事实；WebXUI 串行全量通过；前端 `workbench-ui-test.mjs` 与构建通过；实际 `D:\test` 的发布 tab 在原型阶段不再显示自动待发布。
- 验证结果（2026-12-30）：`pending_release_is_hidden_until_development_completes` 通过（原型有提交且已有旧 `pending.json` 时 `wb_releases_list`/`wb_release_prepare` 均不返回 pending；补齐 dev 工件后同一项目的 pending 出现）；既有待发布发布与脏工作区发布校验用例通过；WebXUI 串行全量 **195 passed**；`workbench-ui-test.mjs` 33 passed；`git diff --check` 通过；已重新构建并替换安装 WebXUI 0.3.211（安装二进制 SHA-256 与构建产物一致）。
