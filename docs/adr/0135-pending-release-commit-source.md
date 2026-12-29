# ADR-0135：开发完成后刷新待发布记录，并按记录的 commit 构建发布

## 背景与事实

- 用户报告“开发完成还是未生成待发布记录”，并要求“发布记录只记录当前完成的 commit，发布里根据它 download 原码编译打包”。
- 真实项目 `D:\test`（`proj-36c45b3695d9`）在 2026-12-30 07:30 左右的状态：`wb_tickets_list` 返回 7 张实施票且全部 `status=done`；需求 `req-0001` 状态 `completed`，effort 为 `todo-req-0001`；`gates.G2=true`。
- 同一时刻 `wb_progress_get` 却返回 `tickets.total=0`、`tickets.done=0`、`gates.G3=false`。原因：`plugins/webxui/src/workbench/progress.rs` 调用 `tracker::ticket_rows_from(&snapshot, &project)`，该函数只按 `project.slug`（`todo`）读取 effort；多需求项目的实施票实际在 `<slug>-req-<n>`（`todo-req-0001`）下。`wb_tickets_list` 按 snapshot 的所有 effort 遍历，所以两边结果不一致。
- `release.rs::ensure_pending_record` 只有 `development_complete` 为真（`gates.G3=true`）才生成 `<workspace>/releases/pending.json`。G3 被错误算成 false，所以即使开发完成，列表/准备接口也不会生成新 pending；磁盘上的旧 pending 仍是 05:44 的旧记录，并在 G3=false 时被列表隐藏。
- `ensure_pending_record` 只在 `wb_releases_list` 和 `wb_release_prepare` 调用；开发完成事件本身不会主动刷新 pending 文件。即使后端稍后能算出 G3，若工作台页面一直打开且没有重新拉起发布列表，用户仍看不到新记录。
- 现有待发布发布路径：`begin_pending_publish` 校验 pending id、`HEAD == pending.headCommit` 和 tracked 工作区干净，然后 `publish_workspace` 走标准 Svelte 发布，调用 `publish_app(projectDir=project.workspace)`。`publish_app` 让 `standard_project::prepare_build` 和 `template.build` 直接在当前工作区构建。该实现没有从记录的 commit 检出源码；untracked 文件、未提交改动和构建期间对工作区的临时写入都可能进入验证/构建输入，不能保证“构建的就是 pending 记录中的 commit”。
- 真实项目当前有未提交的 `.scratch/todo-req-0001/spec.md`（spec 关闭状态）。在旧语义下这会阻塞 pending 发布，即使发布源码应从 commit 检出。
- 手动发布（`wb_release_prepare` + `publish_workspace` 不带 pending）在 ADR-0028/0128 中定义为当前工作区快照；本票只改变自动待发布记录的生成与“按待发布记录发布”的源码来源。

## 决策

1. **项目级进度统计所有需求 effort 下的实施票**
   - `tracker` 增加按 snapshot 遍历所有 effort 的票据汇总入口；`progress.rs` 用它计算 `tickets.total/done/doing/blocked/todo` 与 G3。
   - 保持单需求项目和 `wb_tickets_list` 行结构不变；进度只修计数来源，不改变票据字段。
2. **开发完成路径主动刷新 pending**
   - `wb_dev_ticket_finish` 在最后一张实施票完成（进度 `tickets.all_done=true`）后调用 `ensure_pending_record`；`wb_dev_run` 在 `done=true` 的完成路径再调用一次。
   - 写入失败只记录 warning，不回滚已完成的票据或阻塞 flow；`wb_releases_list`/`wb_release_prepare` 的现有 ensure 保留作兜底。
   - 工作台切到发布 tab 时在后台重新加载所选项目，避免已打开页面保留旧 pending；不改变发布 tab 的事实来源。
3. **待发布发布从记录的 commit 检出隔离源码**
   - 新增待发布源码检出：读取 pending 记录的 `headCommit`，校验 commit 存在，用 `git worktree add --detach <temp> <commit>` 在 `SVCD_TEMP_DIR` 下生成只含该提交 tracked 内容的临时工作区；发布结束后强制移除并 `git worktree prune`。
   - `publish_workspace` 的已登记复杂项目标准分支：存在 `pending_id` 时用该临时工作区作为 `publish_app` 的 `projectDir`；发布元数据仍写到真实项目的 `releases/`，`gitHead`/`sourceRevision` 写 pending 的 commit。`pending_id` 存在但无法匹配已登记复杂项目时返回错误，不回退旧装配。
   - 移除 `begin_pending_publish` 对 tracked 工作区干净的拒绝：源码来自不可变的 commit 快照，工作区未提交文件不再进入构建；仍要求 `HEAD == pending.headCommit`，HEAD 变化必须先刷新 pending。
   - pending 的 `commits[]` 继续记录上次已发布 gitHead 到当前 HEAD 的提交；`headCommit` 是本次构建的提交。未提交/untracked 文件不属于记录，也不进入待发布构建。
4. **保持的边界**
   - 手动发布仍构建当前工作区快照，不套用 pending 的提交隔离；其 UI 文案保持不变。
   - 不重写 Git 历史，不自动提交真实项目中用户未提交的文件，不改变旧发布记录格式；已发布版本记录继续保留 `gitHead/sourceRevision/commits`。
   - 不改变 `wb_releases_list` 的 G3 门禁口径；修复的是 G3 的票据计数和完成后的主动刷新。

## 取舍与边界

- 构建 commit 快照需要临时 worktree 与依赖安装（`pnpm install`/Cargo 依赖），比直接使用当前工作区的 `node_modules` 慢；这是保证源码等于记录提交的必要成本。
- pending 发布不再因工作区脏文件阻塞，因为这些文件不会进入构建；如果用户要发布未提交改动，应使用手动发布或先提交。
- 临时 worktree 位于宿主临时目录而不是项目 `.worktrees/`，不占用票据 worktree 命名空间；清理失败会留下临时目录/注册项并记录错误，但不改写项目文件。

## 验证方式

- Rust 回归：进度统计需求 effort 下的票据并得到 G3=true；最后一张票完成/dev-run 完成主动写出 pending；`materialize_pending_source` 检出的文件内容等于提交内容，不包含 tracked dirty 修改或 untracked 文件；begin pending 允许脏工作区但拒绝 HEAD 变化。
- 前端：发布 tab 切换会后台刷新；现有请求/参数测试与 `workbench-ui-test.mjs` 全量。
- 全量 Rust、`git diff --check`；构建安装 WebXUI。
- 真实 `D:\test`：加载发布 tab 后 `releases/pending.json` 出现且 `headCommit` 为当前完成提交、`completedTicketCount=7`；在保留未提交 spec 修改的情况下执行一次真实待发布发布，确认构建来自快照且生成发布记录。若真实发布受宿主构建环境阻塞，记录明确边界，不冒充成功。

## 验证结果

- WebXUI 全量 Rust **204 passed**；前端 `workbench-ui-test.mjs` **45 passed**；`git diff --check` 通过。新增回归覆盖：需求 effort 下票据进入项目进度和 G3；`wb_dev_run` 完成不经过 releases 列表也写出 pending；pending 源码快照只含 commit 的 tracked 内容，排除 dirty 修改和 untracked 文件，析构后临时目录删除；HEAD 变化仍被拒绝；脏工作区不再阻塞 commit 快照发布；发布 tab 切换后台刷新。
- 构建并替换安装 WebXUI 0.3.211（PID 29944，running）；安装后的 `workbench.js` 含发布 tab 刷新接线。
- 真实项目 `D:\test`：安装后 `wb_progress_get` 返回 `tickets.total=7`、`done=7`、`G3=true`。通过 Edge/CDP 打开工作台并点击发布 tab，页面显示“共 0 个版本 · 1 条待发布”，行内容为 `95d9d4d · 60 个提交`；`releases/pending.json` 为 `status=pending`、`headCommit=95d9d4d0deca39964c60fa87abbcbf65c649d386`、`completedTicketCount=7`、`openTicketCount=0`。本次刷新同时触发 #210 的旧 pending 忽略迁移，提交 `95d9d4d` 含 `.gitignore`、取消跟踪的 `releases/pending.json` 与原先未提交的 `.scratch/todo-req-0001/spec.md` 关闭状态。
- 通过宿主 API 使用 pending 的 platform/mode/packaging/target 执行真实待发布发布：任务 `bg-1798588047837-1` 状态 completed；发布期间 `git worktree list` 显示 `D:/svcd/data/temp/pending-source-29944-1798588047905  95d9d4d (detached HEAD)`，pending 状态为 publishing；完成后生成 `D:\test\releases\0.1.0.json`，`status=published`、`gitHead/sourceRevision/headCommit` 均为 `95d9d4d…`、`completedTicketCount=7`、`openTicketCount=0`，附件 `todo-0.1.0-x86_64-pc-windows-msvc.spk` 808448 字节、sha256 `fb827bdf84aa7a4e16d7bf42b401093b4b7b8ad473e0608e613fac1c066bc89a`、已签名；pending 文件已删除，临时 worktree 与 `pending-source-*` 目录已清理。
- 真实项目发布后 `git status` 显示未跟踪的 `.webxui/` 与 `releases/`（仓库原发布目录语义），没有协议文件改动。
