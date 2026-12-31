# ADR-0133：手动发布按已登记复杂项目走标准 Svelte 发布

## 背景与事实

- 用户在工作台点击手动发布后，后台任务失败，错误为“工作区发布检查未通过：项目没有可导出的页面：请先新建页面”。
- 真实项目 `D:\test` 是已登记的复杂项目 `proj-36c45b3695d9`，`webxui/pages/home.svelte` 存在；但 `D:\test\webxui\current.json` 是标准工程脚手架保留的旧格式文件，其中 `pages` 为 `[]`。标准 Svelte 工程的页面源是 `webxui/pages/*.svelte`，不依赖该文件里的页面清单。
- `plugins/webxui/package/payload/web/workbench.js` 的手动发布按钮 `#wb-release-run` 调用 `publish_workspace` 时只传 `workspace/platform/mode/packaging/target`，没有传 `project_id`。同一文件的待发布发布函数 `publishPendingRelease` 传了 `project_id`。
- `wb_release_prepare` 返回 `project_id`、`workspace` 等准备数据；前端保存为 `state.releasePrepare`，因此手动发布具备直接传 `project_id` 的数据条件。
- `plugins/webxui/src/main.rs::publish_workspace` 只有存在 `project_id`、项目为 `complex` 且项目工作区等于传入 workspace 时，才走标准 Svelte 发布：调用 `publish_app(projectDir=project.workspace)` 并写发布元数据。否则落入旧 `workspace_publish::read_workspace` 装配。
- 旧装配在 `workspace_publish.rs::assemble` 调用 `publish::plan(&workspace.file, ...)`；该计划从 `current.json` 的 `pages` 取页面，空数组必然报“项目没有可导出的页面”。这条错误与 `webxui/pages/home.svelte` 是否存在无关。
- 以上问题导致手动发布和直接 `publish_workspace({workspace})` 调用都可能误走旧装配；待发布路径因为显式传了 `project_id`，不受这个问题影响。

## 决策

1. **前端手动发布显式传项目 id**
   - `#wb-release-run` 的 `publish_workspace` 参数增加 `project_id: state.releasePrepare.project_id || state.selected`。
   - 仍以 `releasePrepare.workspace` 作为发布工作区，不修改 `current.json`，不伪造页面清单。
2. **服务端按工作区反查已登记复杂项目**
   - 新增可测的项目解析入口：显式 `project_id` 时读取该项目并校验其工作区；未提供 `project_id` 时从项目索引中查找 `kind=complex` 且规范路径匹配的工作区项目。
   - 路径比较优先使用规范化后的路径（处理 Windows 大小写、尾分隔符和 `\\?\` 前缀），避免同一个工作区因路径写法不同绕过标准发布。
   - 解析到匹配的已登记复杂项目时统一走现有标准 Svelte 发布分支。显式 id 不匹配、未登记工作区或 simple 项目仍保持旧 `workspace_publish` 兼容路径，不改变其语义。
3. **不修的边界**
   - 不把 `current.json` 的 `pages` 补成页面清单；标准工程页面发现仍以 `webxui/pages/*.svelte` 为准。
   - 不改变 `workspace_publish::assemble` 对旧工作区的支持，也不把旧装配提升为复杂项目的主发布路径。

## 验证方式

- 前端静态测试：手动发布请求必须包含 `project_id: state.releasePrepare.project_id || state.selected`。
- Rust 测试：覆盖无 id 时按工作区反查到复杂项目、显式 id 匹配、工作区不匹配和未登记路径返回 None；现有项目/发布/工作台全量回归。
- 运行 `workbench-ui-test.mjs`、`git diff --check`，构建并替换安装 WebXUI；在真实 `D:\test` 工作台上重新执行手动发布，确认不再出现“没有可导出的页面”，并生成发布记录。

## 验证结果

- Rust 全量 **201 passed**；新增 `publish_project_lookup_uses_registered_workspace_without_project_id` 覆盖无 id 按工作区反查、显式 id、尾分隔符、工作区不匹配返回 None；前端 `workbench-ui-test.mjs` **42 passed**，新增手动发布请求带 `project_id` 的源码断言；`git diff --check` 通过。
- 构建并替换安装 WebXUI 0.3.211（PID 33472，running）；安装后的 `payload/web/workbench.js` 已包含 `project_id: state.releasePrepare.project_id || state.selected`。
- 真实项目 `D:\test` 通过宿主 API 验证无副作用路由：不传 `project_id`、传 `packaging=composite` 调用 `publish_workspace`，任务失败原因是“复杂项目当前使用标准 Svelte 工程打包，不能切回旧 composite 装配”，说明已进入已登记复杂项目的标准 Svelte 分支，而不是旧装配的“项目没有可导出的页面”。本轮没有正式发布新版本。

## 修订（2027-01-01，ADR-0181 / #266）

- 项目解析追加 linked git worktree：已登记 complex 项目的主工作区和同仓库 worktree 都走标准 spk 分支；worktree 必须是带 `.git` 的 linked worktree，或由 `.workbench/project.json` 中已登记项目 id 指向且 git common-dir 一致。普通子目录、缺失路径仍返回 None。
- 从 worktree 发布时，源码构建目录取传入的 worktree，发布元数据、pending 记录、上一版本和完成后票据列表写回已登记项目主工作区；不再只在 worktree 下写孤立 release。
- `publish_plan` 的 workspace 分支复用同一项目解析，命中已登记 complex 项目后返回标准项目元数据计划，不经过 `publish::plan` 的 Svelte 页面数检查；`self_hosted_ui` 项目 0 页面不再被误拦。
- manifest 的 `publish_plan`/`publish_workspace`/`publish` inputSchema 补充 `project_id`、`pending_id`、`packaging`、`frontend`、`platform` 等实际参数；`publish_workspace` 标准分支向 `publish_app` 透传 `frontend`。
