# ADR-0132：`svelte_build` 支持构建开发票据 worktree

## 背景与事实

- `plugins/webxui/package/manifest.json` 的 `svelte_build` 输入 schema 只有必填 `project_id`，`additionalProperties: false`。
- `plugins/webxui/src/svelte_pages.rs::build` 通过 `workbench::project_workspace(paths, project_id)` 取项目主工作区，即 `<workspace>/webxui`；组件校验、`install_builtin_components`、`pnpm install`/`pnpm run build` 和 `dist` 校验都围绕这个主工作区执行，返回的 `preview_path` 固定为 `/svelte/<project_id>/`。
- 开发票据 Agent 在独立 git worktree（如 `D:\test\.worktrees\todo-req-0001-7`）里修改 `webxui/`。`dev-ticket.md` 既要求所有改动只发生在 worktree，又写“平台编译用 webxui.svelte_build（project_id）验证”；Agent 因此在主工作区调用得到 `ok`，但该结果不包含 worktree 改动，只能再在 worktree 里手动执行 vite build，并通过临时 junction 复用主工作区的 `node_modules`。
- `svelte_files_list` / `svelte_file_read` / `svelte_file_write` / `svelte_components_list` 已接受 `workspace` 参数；`svelte_build` 是少数不能指定工作区的入口，开发验证链因此断裂。
- 预览服务 `preview.rs` 的 `/svelte/<project_id>/` 路由固定从项目主工作区 `webxui/dist` 读取；即使 worktree 构建成功，这个路径也不可能预览 worktree 的效果。
- 本机工作区 `D:\test` 当前有一个活动 worktree `todo-req-0001-7`；主工作区与 worktree 是不同目录，不能用主工作区的构建产物证明 worktree 的源码可编译。

## 决策

1. **增加可选 `workspace` 参数，默认行为不变**
   - `svelte_build` 的 manifest 输入增加可选字符串 `workspace`；省略时仍构建已登记项目的主工作区，保持项目页/原型阶段的现有调用不变。
   - 提供 `workspace` 时要求绝对路径，不能是磁盘/文件系统根；规范路径必须位于该已登记项目主工作区的规范路径之内（例如 `<project>/.worktrees/<key>`），否则返回可读错误，拒绝构建项目目录之外的位置。
   - 组件清单校验、`install_builtin_components`、`pnpm install`、`pnpm run build`、`dist/index.html` 校验全部以选定 `workspace` 为根，而不是先取主工作区再覆盖结果。
2. **返回实际构建对象，避免主区预览误导**
   - 成功与失败结果都包含 `workspace`（实际构建根目录）和 `scope`（`main` 或 `worktree`）。
   - 主工作区构建继续返回 `preview_path=/svelte/<project_id>/`；worktree 构建返回 `preview_path=null`，并附 `preview_note` 说明预览路由只服务主工作区、该构建用于验证。不在 worktree 构建结果里给出一个会打开主工作区旧产物的假预览链接。
3. **开发提示词指定 worktree 构建**
   - `dev-ticket.md` 将平台构建指令改为 `webxui.svelte_build({ project_id, workspace })`，`workspace` 传当前票据 worktree 的绝对路径（提示词已有 `{{workspace}}`）；要求核对返回的 `workspace` 是当前 worktree，不能再用只带 `project_id` 的主工作区构建结果替代。
   - 同时删除“另起 vite build / 临时 junction 复用主区 node_modules”作为平台构建替代路径的暗示：平台在选定 worktree 缺 `node_modules` 时会执行 `pnpm install`；Agent 只需查看构建 stdout/stderr 并修复。
4. **保留的边界**
   - 不改变 `/svelte/<project_id>/` 预览路由、不把 worktree 构建提升为发布/完成证据；`wb_dev_ticket_finish` 仍以 worktree 内真实提交和验证为准。
   - 不修改 `svelte_file_*` 的 workspace 语义、不新增 manifest 能力名；只扩展 `svelte_build` 的输入与结果。

## 取舍与边界

- 平台不自动猜测“当前 worktree”：同一项目可以并发多个票据 worktree，`project_id` 无法唯一确定目标；由调用方显式传 `workspace` 更安全，也兼容主工作区调用。
- 路径限制到项目根目录内，避免插件能力被用来构建任意宿主目录；worktree 位于项目 `.worktrees/` 下，满足约束。
- worktree 构建无法通过现有 preview 服务预览，这是预览路由的项目级设计边界；本票只修正编译验证目标，不扩展预览服务。

## 验证方式

- Rust 单元测试：`svelte_build` 解析 `workspace` 的选择逻辑覆盖“省略→主工作区”、项目内子目录/worktree→worktree scope、项目外路径/根目录/相对路径→错误；结果中的 `workspace`/`scope`/`preview_path` 断言。现有项目页/原型调用保持只传 `project_id` 的测试。
- Prompt 测试：`dev-ticket.md` 包含 `svelte_build` 传 `workspace` 的约束与返回值核对要求，并保留无 Tailwind、data-wx-id 等既有断言。
- 全量 WebXUI Rust 测试、前端 `workbench-ui-test.mjs`、语法/`git diff --check`；构建并替换安装 WebXUI 后，在真实票据 worktree 调用一次 `svelte_build({project_id, workspace: worktree})`，核对返回 `scope=worktree`、`workspace` 为 worktree、`preview_path=null` 且能在 worktree 产出 dist。

## 验证结果

- Rust 全量 **200 passed**；新增 `build_workspace_selection_accepts_project_worktree` 覆盖省略 workspace 主区、项目 `.worktrees` 内目录、项目外/相对/不存在路径拒绝，以及 `scope/preview_path` 结果；新增 `svelte_build_uses_selected_worktree_workspace` 验证空 worktree 不会回退主工作区、项目外路径被拒绝；manifest JSON 与 prompt 测试通过。前端 `workbench-ui-test.mjs` **41 passed**，`git diff --check` 通过。
- 构建并替换安装 WebXUI 0.3.211（PID 15936，running）；安装二进制 SHA-256 与构建产物一致，安装的 `prompts/dev-ticket.md` 已包含 `svelte_build({ project_id, workspace })` 与 worktree 校验要求。
- 未在已安装宿主上重新调用真实票据 worktree 的完整 pnpm/Vite 构建；验证边界由工作区选择/拒绝回归和空 worktree 不回退集成测试覆盖。此前 Agent 的 worktree 已由票据 7 合并且 cleanup 遗留目录，但本轮没有用它冒充平台调用验证。
