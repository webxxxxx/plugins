# ADR-0067：Agent 后台任务面板标题去重

- 状态：Accepted（2026-12-28；实施票 [#166](https://github.com/webxxxxx/plugins/issues/166)）
- 关联：`plugins/agent/package/payload/web/agent.js`、`plugins/agent/tests/ui-dom.test.mjs`

## 背景

用户截图反馈 Agent 的“后台任务”面板顶部出现两次“后台任务”标题。

## 事实

- `renderHeaderPopover()` 始终创建 `.agent-popover-head > .agent-popover-title`，`tasks` 页签文案为“后台任务”。
- 同一个 `tasks` 页签在 `jobs.length > 0` 时又追加一个 `.agent-popover-title`，文案同样是“后台任务”；因此有进程/调用作业时标题重复。
- 该面板同时展示 `view.tasks`（子代理任务）与 `view.jobs`（进程 job / 调用作业）；后半段标题的作用是区分作业列表。

## 决策

- 保留顶部面板标题“后台任务”，把 `jobs` 子列表标题改为“执行作业”（与后台任务中的进程 job/调用作业语义一致），不再重复“后台任务”。
- 更新 ui-dom 回归断言：有 jobs 时 popover 中“后台任务”标题只出现 1 个，且存在“执行作业”子标题。

## 取舍

- 不删除子标题，保留 tasks/jobs 两组的分组；只改文案避免与面板标题重复。

## Verification

- `node tests/ui-dom.test.mjs`：`ui-dom call jobs share background tasks popover test passed`（新增标题唯一 + “执行作业”断言）；其余用例中既有 md 断言失败（与本改动无关，此前已存在）。

