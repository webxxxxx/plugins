# ADR-0136：Deck Tracker 在开发 worktree 中归并到主项目工作区

## 背景与事实

- 用户报告 Agent 中 Deck 的 Tracker 位置不对：设置页显示 `当前位置：\\?\D:\test\.worktrees\todo-req-0001-7`，并提示“关联已有 tracker 目录，或清除关联后跟随当前会话工作区”。
- 开发票据会话的 workspace 被 ADR-0039 硬绑定到 `<project>/.worktrees/<key>`；Agent 的扩展上下文 `extensionHost.workspace` 优先取 `session_workspace`（见 `plugins/agent/package/payload/web/agent.js::extensionWorkspaceForState`），面板 host 用该值发 `init/context.workspace`（`agent-panel-host.js`）。
- Agent 宿主工具调用在 `plugins/agent/core/src/tools/host.rs::inject_tool_context` 把 `context.workspace` 注入所有带 `workspace` 参数的宿主工具，因此 Deck 的 `deck_*` 工具也会收到 worktree 路径。
- Deck 面板 `deck-panel.js` 的 `state.host.workspace`、`currentLocation()`、`locationLabel()` 和偏好键都直接使用这个 workspace；Deck 后端 `Workspace::open` 直接 canonicalize 传入路径并把该根作为 tracker 工作区。
- 真实宿主复现（2026-12-30）：以 `\\?\D:\test\.worktrees\todo-req-0001-7` 调 `deck.snapshot` 返回 `workspace=D:/test/.worktrees/todo-req-0001-7`、`trackerRoot=.scratch`、`efforts=0`；主项目 `D:/test` 的 tracker 有实际 effort。worktree 清理后该路径还可能不存在，Deck 读取会失败。
- ADR-0039 已约定：deck `.scratch` 与票据状态只在主工作区由 workbench 读写；worktree 只承载代码/项目文件，agent 不修改 deck 数据。Deck 使用 worktree 作为 tracker 工作区与该边界不一致。
- 现有 `fix/tracker-location` 相关实现（已在 main）只解决面板关联位置与工作区优先选择，不把 `.worktrees/<key>` 归并到主项目根。

## 决策

1. **Deck 后端统一解析 tracker 工作区**
   - `plugins/deck/src/workspace.rs` 增加 worktree 路径识别：若路径以 `<project>/.worktrees/<key>` 结尾，且 `<project>/.git` 存在，则在 canonicalize 之前归并到 `<project>`。
   - 该识别对相对/绝对、Windows `\\?\` 前缀和已清理 worktree 都按路径词法完成；worktree 目录存在与否不影响解析。普通路径不改变；没有主项目 `.git` 的 `.worktrees/<key>` 目录也不改写。
   - 因此所有 Deck 能力（面板 RPC、Agent 宿主工具、`snapshot`/`init_tracker`/读写）都会把 tracker 指向主项目根，不再读取 worktree 内的旧 `.scratch`。
2. **Deck 面板使用项目根作为 tracker 会话工作区**
   - `deck-panel-model.js` 新增路径归一化：去掉 Windows `\\?\` 前缀，并把 `.worktrees/<key>` 归并为项目根；新增 `trackerWorkspaceForSession` 纯函数。
   - `deck-panel.js` 收到 Agent `init/context` workspace 后先用该函数归并；偏好键、`currentLocation()` 默认值、Tracker 位置显示和目录选择都使用归并后的项目根。旧的 worktree 键偏好若存在，会迁移到项目根键后继续生效。
   - 设置页文案将“当前会话工作区/跟随当前会话工作区”改为“当前项目工作区/跟随当前项目工作区”，准确表达 tracker 实际使用的目录；用户显式关联的外部 tracker 目录仍然优先于默认项目根。
3. **保持的边界**
   - 不改 Agent 会话的 `session_workspace`、WebXUI 票据 worktree、代码文件工具 cwd；它们仍指向票据 worktree。
   - 不改 Agent 面板协议字段；Deck 在自身入口完成路径归并。其它面板扩展仍可收到原始会话工作区。
   - 不改 remote Issues 后端语义；其仓库推断从主项目根执行。

## 取舍与边界

- 归并依赖项目约定的 `.worktrees/<key>` 目录名；这是 ADR-0039 的固定布局，且后端额外要求父目录存在 `.git`，避免把普通同名目录误判为 worktree。
- 用户通过“更改 Tracker 位置”显式关联其它目录时，外部关联继续优先；只有默认跟随与偏好键改用项目根。
- 归并不会修改或清理 worktree 内的文件；worktree 内旧 `.scratch` 只是不再是 tracker 事实源。

## 验证方式

- 前端模型测试：Windows `\\?\` 前缀、反斜杠/正斜杠、项目根、无 `.worktrees` 路径；UI DOM 测试以 worktree 路径初始化，断言 snapshot/偏好使用项目根，设置页显示 `D:\...\项目根` 且不显示 `.worktrees`。
- Rust 测试：现有 worktree 路径归并、worktree 目录已删除仍归并、普通 `.worktrees` 目录不误归并；Deck 全量 `cargo test`。
- Deck Node 测试：`markdown`、`model`、`ui-dom` 全量。
- 构建并替换安装 Deck；真实宿主用 worktree 路径调 `deck.snapshot`，应返回 `workspace=D:/test` 和主项目 efforts；验证 Agent DOM 测试不再出现 worktree tracker 位置。

## 验证结果

- Deck Rust 全量：**84 passed**；集成测试 `resident_deck_tool_schema` **4 passed**。新增 `workspace::tests::worktree_paths_resolve_to_the_main_project_root`（现有 worktree 与已删除 worktree 路径都归并到主项目根）和 `plain_worktrees_named_directory_is_not_rewritten`（无 `.git` 的同名目录不误归并）通过。
- Deck Node：`tests/model.test.mjs`、`tests/markdown.test.mjs` 通过；新增模型断言覆盖 Windows `\\?\` 前缀、反斜杠/正斜杠、UNC、普通路径。`node --check` 与 `git diff --check` 通过；`rustfmt --check` 对改动的 `workspace.rs` 通过。
- 当前机器的既有 `tests/ui-dom.test.mjs` harness 不能执行：Edge `--dump-dom` 返回 0 但无 stdout，报 `browser produced no DOM`（未到断言阶段）；没有把它记为通过。改用真实已安装前端与真实宿主的 Edge/CDP 冒烟覆盖同一场景。
- 构建并替换安装 Deck 0.2.45（PID 37904，running）。真实宿主 `deck.snapshot({workspace:"\\\\?\\D:\\test\\.worktrees\\todo-req-0001-7"})` 返回 `workspace=D:/test`、`trackerRoot=.scratch`、`efforts=1`（`todo-req-0001`）。真实 Deck 面板以同一 worktree 路径 `init`：加载主项目 2 个容器与 7 张票共 9 行；设置页显示“当前位置：D:\test”“当前项目工作区：D:\test”，不显示 `.worktrees`，Tracker 位置按钮可用。
- 改动边界：Agent 会话 workspace 与 WebXUI 票据 worktree 未改；显式关联外部 tracker 位置仍优先；旧 worktree 偏好键会迁移到项目根。
