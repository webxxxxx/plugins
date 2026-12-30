# ADR-0157：Windows 下 ticket worktree 清理失败的自愈与开发完成补扫

- 状态：Accepted（2026-12-31）
- 相关：ADR-0078（工作台复杂项目）、ADR-0152（复杂项目默认页迁移）、ADR-0156（无页面项目入口）

## 背景与当前事实

- 用户反馈：需求已经结束，但 `D:\learn\harmess_workspace\plugins\plugins\zword\.worktrees\` 下仍留有 `zword-req-0001-5`、`zword-req-0001-8` 两个 ticket worktree 目录。
- 现场核对（2026-12-31）：
  - `git -C zword worktree list --porcelain` 只有主工作区 `master`；`.git/worktrees/` 为空，两个残留目录内也没有 `.git`，即它们已不是 Git 注册的 worktree。
  - 两个残留目录各有 31 个 `webxui/...` 文件；逐个用 `git hash-object --path` 与 `ticket/zword-req-0001-5`、`ticket/zword-req-0001-8` 的对应 blob 比对，**mismatches=0**；`merge-base --is-ancestor ticket/... master` 均为 true。当前未发现这些文件被独占打开。
  - 本地分支 `ticket/zword-req-0001-5`、`ticket/zword-req-0001-8` 仍然存在；对应执行记录 `exec-1ae47852f524`（ticket 5）、`exec-1ae47b52f524`（ticket 8）的 `worktree_removed=false`、`worktree_cleanup.reason=cleanup_error`。
  - `D:\svcd\logs\webxui.log` 在 2026-12-30T17:18:48Z 与 18:00:52Z 分别记录：
    `票据 5/8 已集成但 worktree 清理未完成：… git worktree remove … 失败：error: failed to delete '…': Directory not empty`。
  - 同一 execution 记录集合里 `D:\test\.worktrees` 也有 5 个 `todo-req-0001-*` 残留，均为相同 `cleanup_error`；说明是 Windows 下重复出现的平台问题，不是 zword 单例。
- 代码事实：
  - `plugins/webxui/src/workbench/worktree.rs::cleanup_if_safe` 在确认 worktree clean、分支已合入后只调用一次 `git worktree remove <path>`；命令失败直接返回 `cleanup_error`，不会重试，也不会尝试清理已被 Git 部分删除/注销后留下的目录；后续 `git branch -d` 因此被跳过，ticket 分支残留。
  - `dev.rs::finish_ticket` 在票据集成后调用 `cleanup_if_safe`，失败只 `log_warn!` 并写入执行记录；`wb_dev_run` 全部完成时只刷新待发布记录，没有重试所有已完成 ticket 的 worktree 清理。
  - 残留路径仍位于主工作区 `.worktrees/` 内；没有 `.git` 时 `worktree_clean(path)`（`git -C path status --porcelain`）会向上解析到主仓库，或直接报错，旧清理逻辑无法判定和删除这种 orphan 目录。
  - 两个残留目录的文件时间均为对应 worktree 创建时刻（ticket 5 为 01:11:10，ticket 8 为 01:45:50），文件内容与分支提交一致；结合 `Directory not empty`，直接原因是 Windows 删除过程中文件/目录仍被占用导致 `git worktree remove` 部分失败。

## 决策

1. **worktree 清理改为可重试、可清理 orphan 目录**
   - `cleanup_if_safe` 仍先做安全检查：注册 worktree 必须 `git status --porcelain` 干净且分支已合入基分支；不满足继续保留并返回 `worktree_dirty`/`unmerged_commits`。
   - 如果路径存在但 `.git` 文件已不存在，只在它位于 `<workspace>/.worktrees/` 下且对应分支已合入（或分支已不存在）时，按 orphan 残留目录处理；不在该目录下的一律拒绝清理。
   - 删除阶段带退避重试（最多 5 次，约 1.5s）：仍用 `git worktree remove` 注销；若命令已把 worktree 注销但目录仍有残留，尝试删除该目录；之后执行 `git worktree prune`。只有路径确实消失后才删除本地 ticket 分支；否则返回 `cleanup_error` 并保留分支。
   - orphan 目录只有在分支已合入/已不存在时才删除；未合入时有未提交风险，保持原样。
2. **清理结果持久化**
   - `cleanup_worktree_for_session` 在成功时写 `worktree_removed: true` 并清除 `cleanup_error`，失败时继续记录错误，使后续补扫能区分已完成项。
3. **开发完成时补扫**
   - `wb_dev_run` 在全部票据完成（`done:true`）时，对本项目/effort/requirement 的开发执行记录再跑一次 worktree 清理，结果放入任务结果 `worktree_cleanup`；日志记录仍未清理项，不覆盖主流程的完成结果。
   - 不自动扫描其他项目/其他需求的记录；已有 `D:\test` 残留不因本次启动自动删除。
4. **验证**
   - 新增 worktree 单元测试：已合并的 orphan 残留目录可被清理并删分支；未合入的 orphan 被保留并保留分支；原有的 dirty/unmerged 保护继续成立。
   - 新增/扩展工作台测试：`wb_dev_run` 完成补扫会清理已完成 ticket 留下的 orphan 目录与分支，并写入执行记录。
   - WebXUI Rust 全量测试、重新构建安装插件；对当前 zword 的两个残留做实际清理并核对目录/分支消失、master 与待发布状态不受影响。

## 取舍与边界

- 直接原因是 Windows 删除时的文件占用；重试只能覆盖短暂占用。若目录长期被外部进程锁住，仍会保留并记录 `cleanup_error`，等待下次清理/补扫，不会误删未合并分支。
- 已经失去 `.git` 的 orphan 目录无法再验证工作区是否有未提交改动；因此只在位于受管 `.worktrees/` 且对应分支已合入或已删除时删除，避免触碰用户任意目录或未合并提交。
- 补扫在 `wb_dev_run` 的 `done` 分支执行；失败/取消流程仍依赖既有的取消/停止/删除路径。插件启动不主动全量扫描历史执行记录。
- 不清除 `D:\test` 等其他项目的现有残留；本轮只验证并清理用户截图对应的 zword 残留。

## 验证结果（2026-12-31）

- Rust 定向：`worktree::tests` **7 passed**（新增已合并 orphan 清理、未合并 orphan 保留、受管 `.worktrees/` 外目录拒绝清理；原有 dirty/unmerged 与正常清理用例全通过）。
- 新增工作台测试 `dev_run_completion_retries_leftover_worktree_cleanup` 通过：`wb_dev_run` 完成时任务结果包含 `worktree_cleanup[0].cleanup.removed=true`，orphan 目录与已合入分支删除，执行记录 `worktree_removed=true`、`branch_removed=true`。
- WebXUI Rust 全量：**240 passed**（126.11 s）。
- 插件构建（分支验证用）：`webxui-0.3.211-x86_64-pc-windows-msvc.spk` **14,251,520 B**、SHA-256 `5841b245...802cf3dd`；替换安装并启动 PID **9416**，安装二进制与分支 `out/webxui.exe` SHA-256 一致（`94d44243...a3cab645`）。
- 真实 zword 自愈：以 `wb_dev_run`（project `proj-755a00e15aed`、effort `zword-req-0001`、不传 requirement_id）触发完成补扫，任务 `bg-1798656368508-1` 状态 `completed`、`done=true`。任务结果 `worktree_cleanup` 两条均为 `removed=true, branch_removed=true`（ticket 5 session `session-1798650670407766503`、ticket 8 session `session-1798652750830981124`）；执行记录 `exec-1ae47852f524`、`exec-1ae47b52f524` 均更新为 `worktree_removed=true`、`cleanup_error` 清空。`.worktrees` 下两个目录消失，`git worktree list` 仅剩主工作区，`ticket/zword-req-0001-5`、`-8` 分支消失。
- 无副作用：zword `master` 仍为 `e2a5aa4`；发布列表 `total=2, pending=null, latest=0.1.1, gitHead=e2a5aa4`；`D:\test` 的同类残留未触碰（见边界）。
- 合并后 main 重建：同一源码在 main 路径重建产出 spk **14,233,088 B**、SHA-256 `4e7267bf...3be087a6`；替换安装并启动后运行 PID **6556**，安装二进制与 main `out/webxui.exe` SHA-256 一致（`be458e3d...c9cf2e3e`）；重启后 zword `.worktrees` 仍为空、ticket 分支不存在、`pending=null`、`latest=0.1.1` 保持。
