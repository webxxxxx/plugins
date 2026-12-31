# ADR-0168：Agent 后台任务数量按后台作业总数统一计算

- 状态：Accepted（2026-12-31）
- 相关：ADR-0067（后台任务面板标题去重）、ADR-0167（Agent 移动端顶栏入口）
- 关联代码：`plugins/agent/package/payload/web/{agent.js,agent-task-summary.js}`、`plugins/agent/src/plugin/jobs.rs`、`plugins/agent/tests/ui-dom.test.mjs`

## 背景与用户要求

- 用户反馈 Agent 顶栏“后台任务”数字不对：截图里角标是 `3`，后台任务面板有 7 行（主会话状态 1 行 + 2 个运行中的 subagent 作业 + 4 个已结束 exec 作业）。
- 用户追问合理的修复方式。讨论后确认采用“后台任务数只算后台 jobs，主会话状态单列，数字始终为总数，运行中状态用圆点”的口径；不该让同一个数字在“运行中数量”和“列表总数”之间随状态切换。

## 当前事实（2026-12-31）

- 后端 `background_tasks_value`（`plugins/agent/src/plugin/jobs.rs`）返回：
  - `tasks`：主会话回合运行中时的状态行（`kind: "session"`, `status: "running"`）；
  - `jobs`：本会话的进程作业与自动转后台的调用作业（含 `running`/`stopping`/已结束/失败/中断，直到清空）；
  - `running_count`：当前把主会话状态行与 jobs 中活跃项一起统计，前端未使用。
- 前端 `renderMobileMoreMenu()`（`agent.js` 约 1440 行）与 `updateHeaderControls()`（约 1561 行）各自复制同一逻辑：有运行中条目时显示运行数，否则显示 `tasks.length + jobs.length`。因此普通对话运行中、没有任何后台作业时也会显示 1；所有作业结束后又跳成总数，口径不稳定。
- 后台任务弹窗本身仍展示主会话状态行和全部 jobs；`subagent` 自动转后台后也会作为 `kind: "call"` / `tool: "subagent"` 的 job 出现，这是既有设计，不在本票隐藏。

## 决策

1. **数字只统计后台 jobs 总数**：`total = jobs.length`；主会话当前回合状态行继续在弹窗顶部展示，但不计入“后台任务”数字。这样普通主回合运行且没有后台作业时角标为 0，不会凭空显示 1。
2. **数字不随运行状态切换含义**：有任意 job 处于 `running` 或 `stopping` 时只显示运行中圆点，数字始终为 jobs 总数（含已结束/失败/中断，直到用户清空）。清空已完成 jobs 后总数下降。
3. **单一汇总实现**：新增纯函数模块 `agent-task-summary.js` 的 `summarizeBackgroundTasks(tasks, jobs)`，返回运行中数与总数；桌面顶栏与移动端“更多”菜单共同使用它，避免两处再次漂移。后端不新增接口，弹窗列表继续使用原有 `view.tasks` / `view.jobs`。
4. **不混入其他产品决策**：本次不隐藏 `subagent` 调用作业，也不改变“子会话”入口或侧栏 `子会话 N` 的统计；如果后续要把 subagent 作业从后台任务列表隐藏，必须同时把停止/输出控制移到子会话面板，数量自然按剩余可见 jobs 计数。
5. **测试与文档**：新增纯函数测试覆盖空、仅有主会话运行、运行中/停止中/已结束混合、异常输入；UI DOM 覆盖桌面角标、移动端菜单、主会话-only 不计数、清空后数字下降；同步 README、ADR 与 runbook。不提升插件版本，不修改服务端数据格式。

## 取舍与边界

- 已完成的后台作业在清空前继续计入，和弹窗列表保持一致；用户若只看“当前活跃”，可用运行中圆点判断。
- 数字固定为 jobs 总数后，主会话运行状态不再通过这个数字表达；主会话状态由顶栏状态、消息区运行中状态和弹窗状态行承担。
- 自动后台化的 `subagent` 作业仍同时出现在“子会话”和“后台任务”两个视图，这是既有产品取舍；本次只修正计数，不改变控制能力。
- 不改后端 `running_count` 的返回字段，避免影响未知消费者；前端明确只从 jobs 计算后台任务汇总。

## 验证方式

- Node 纯函数单测：空数组、仅主会话 `tasks`、jobs 中 running/stopping/settled/interrupted 混合、非数组输入。
- Agent 真实浏览器 UI DOM 用例：桌面顶栏“后台任务”角标/圆点；移动端“更多”菜单显示总数；主会话-only 不显示 1；清空已完成 jobs 后总数下降。
- 回归：相关 JS `node --check`、Agent `tests/ui-dom.test.mjs` 的本次新增用例与既有 job popover/call jobs 用例；`size-lint`/`git diff --check`；真实宿主安装分支包后检查界面元素与资源。合并 main 后重建安装并复验。

## 实施与验证结果（2026-12-31，#253）

- 新增 `agent-task-summary.js`（20 行）与 `summarizeBackgroundTasks(tasks, jobs)`；`updateHeaderControls()` 与 `renderMobileMoreMenu()` 改为共用它。顶栏数字固定为 `jobs` 总数，`running`/`stopping` 才点亮运行中圆点，主会话状态行不计入；`agent.js` 行数 9811→9809。
- 自动化：`node plugins/agent/tests/task-summary.test.mjs` 通过（空、仅主会话、running/stopping/settled/interrupted 混合、空值、数组不修改）；目标 UI DOM 用例通过：主会话+2 jobs 角标为 2 且有点、清空后角标降为 1、仅有已结束 job 时角标 1 且无点、仅有主会话时角标 0 且无点同时弹窗仍显示状态行、移动端“更多”菜单 `后台任务（2）`；既有 job popover、call jobs、job settled 用例通过。完整 Agent UI 套件仍受 main 既有基线失败影响（ADR-0034），本次相关用例单独运行通过；`node --check` 与 `git diff --check` 通过；`size-lint --report`：`agent.js` **9809**、新增 `agent-task-summary.js` **20** 行，无新增违规文件。
- 真实宿主（分支）：Agent 0.41.153 PID **2212**；当前活动会话 `background_tasks` 返回 `tasks=[] / jobs=[] / running_count=0`，页面显示角标 `0`、无运行中圆点、弹窗 `jobRows=0/statusRows=0` 且标题“后台任务”、空态“暂无后台任务”；页面可取得含 `summarizeBackgroundTasks` 的新模块，无运行时错误。分支 Agent SPK **12,322,304 B**（sha256 `428eb54d…7b50407a`），安装二进制 `938be48d…09f32847`。
- 合并后 main（`0195482`）：重建并安装 Agent SPK **12,319,744 B**（sha256 `6e1b71bf…1d0ca872`）；安装二进制 `a9477abf…77976555` 与 main `target/x86_64-pc-windows-msvc/release/agent.exe` 一致（本次只改前端 payload，可执行文件哈希未变），Agent PID **1920**；安装后的 `agent-task-summary.js` 含 `summarizeBackgroundTasks` 与 `total: jobList.length`。
