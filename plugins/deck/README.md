# deck

本地优先的 tracker 后端插件：把工作区里的 Markdown（`.scratch/<effort>/`）解析成统一的
`Snapshot / Effort / Map / Spec / Issue / Comment` 领域模型，并附带可选的本地 git 上下文。
默认不需要 GitHub、不需要网络，也不要求工作区里的 Markdown 已被 git 跟踪。

## 能力

| 能力 | 作用 |
| --- | --- |
| `snapshot` | 读取整个工作区的 efforts、地图/规格、issues、阻塞引用、评论数与后端能力/只读状态；`local-git` 还带仓库根、分支、worktree 与工作区状态 |
| `issue_detail` | 按工作区相对 `id` 读取单票摘要、正文、frontmatter、评论与 `open` 文件信息 |
| `map_tickets` | 读取一个 effort 的 map/spec 文档、全部子票与阻塞边（含阻塞方是否仍未完成） |
| `issue_comments` | 读取单票评论列表 |
| `issue_create` | 在 effort 下创建 `NN-slug.md`（自动编号、frontmatter 字段、原子写入） |
| `issue_update` | 更新 title/status/labels/blockedBy/type/partOf；保留未知 frontmatter 与正文 |
| `comment_add` | 在 `## Comments` / `## 评论` 节追加评论，不存在则创建该节 |

所有能力都接受可选 `workspace` 参数（覆盖配置里的 `workspace`），读写都限制在该工作区内；
`id` 是工作区相对路径（例如 `.scratch/alpha/issues/01-first.md`）。

## 本地 Markdown 格式

默认 tracker 根为 `<workspace>/.scratch`；如果存在 `docs/agents/issue-tracker.md` 且其中用反引号
或目录词元声明了本地目录（例如 `` `.board/` ``），优先使用该目录。`tracker_root` 配置显式指定时
优先级最高。

```
<tracker_root>/
  <effort>/
    map.md
    spec.md
    issues/
      01-first.md
      02-second.md
```

- `map.md` / `spec.md` / issue 支持 YAML 风格 frontmatter：
  `id`、`title`、`status`、`type`、`labels`、`blocked_by`、`part_of`、`progress` 等；
  未知 frontmatter 字段在更新时原样保留。
- 没有 frontmatter 的文件支持顶部约定行（允许先有 `# 标题` 与注释）：
  `Status:`、`Type:`、`Labels:`、`Blocked by:`、`Part of:`、`Priority:`、`Progress:`。
  frontmatter 同名键优先。
- 标题取 frontmatter `title`，否则取首个 `# ` 标题，否则取文件名。正文展示时会去掉 frontmatter、
  顶部元数据行、首个 H1 与评论节。
- 评论位于 `## Comments` 或 `## 评论` 下，每条以 `### 作者` / `### comment N` 开头；
  `comment_add` 追加到该节末尾（或文末新建）。
- `blocked_by` 引用支持 `01`、`#01`、`02-slug`、`effort/01`；同一 effort 内会解析成 issue id
  放进 `blockedByIds`，原始引用保留在 `blockedBy`；`map_tickets.edges` 给出 `blockerOpen`。
- 状态 `done/closed/resolved/cancelled/wontfix/completed/fixed/archived` 等视为已关闭，其余视为 open；
  `Status:` 原始字符串保留在 `status`，布尔状态在 `isOpen`。
- `progress` 可来自 frontmatter `progress: 40`，或 `## 进度` / `## Progress` 节里的 `40%`。

写操作使用同目录临时文件 + 原子重命名，只改目标字段；拒绝 symlink、路径逃出工作区、非法控制字符、
危险 label 分隔符和超限正文。配置 `read_only: true` 或文件系统不可写时，`writable=false`，
写能力关闭且写调用返回只读错误；文件系统只读不阻止读取与详情。

## 本地 git 上下文

`backend: "local-git"` 会在本地 Markdown 后端之上探测（只用本机 `git` 本地命令，不访问远程）：

- `repoRoot`：`git rev-parse --show-toplevel`；
- `branch`：当前分支（detached 时缺省）；
- `worktrees`：`git worktree list --porcelain` 的路径、分支与 `current`；
- `status`：`git status --porcelain=v1 --untracked-files=normal`（最多 200 条，超出置 `statusTruncated`）。

无论 `.scratch` 里的 Markdown 是 git 跟踪还是未跟踪文件，快照都能读；git 上下文只是附加信息，
不会修改文件、不拉取、不推送。没有 git 仓库时显式选择 `local-git` 会返回明确错误。

## 配置

`package/config/config.json`：

```json
{
  "backend": "auto",
  "workspace": "",
  "tracker_root": "",
  "read_only": false
}
```

- `backend`：`auto`（默认，选本地 Markdown）、`local-markdown`、`local-git`，或注册到
  `BackendRegistry` 的适配器 id；未知 id 会报出可用后端列表。
- `workspace`：默认工作区；也可由能力参数 `workspace` 覆盖。
- `tracker_root`：相对工作区或工作区内的绝对路径；空时按 `docs/agents/issue-tracker.md` → `.scratch` 探测。
- `read_only`：强制只读模式，用于跨平台验证只读降级。

所有字段在 `package/config.schema.json` 中有表单定义，保存前由 `--check-config` 校验。

## 领域模型与适配器接缝

`TrackerBackend`（`src/backend.rs`）定义统一的 `snapshot/issue_detail/map_tickets/issue_comments`
与写方法，领域结构在 `src/domain.rs`，能力层在 `src/main.rs`。首批适配器：

- `local-markdown`：Markdown 扫描、解析、阻塞解析与原子写；
- `local-git`：包装本地 Markdown 并附加 git 上下文。

新增 GitHub/GitLab 等适配器只需实现 `TrackerBackend` 并注册到 `BackendRegistry`，
不改领域模型、`main.rs` 的能力分发或前端协议；当前版本不包含任何远程访问/凭据逻辑。

## 构建与测试

```bash
cargo fmt --check && cargo test
plugin-tools build --platform x86_64-pc-windows-msvc
plugin-tools check dist/deck-0.1.0-x86_64-pc-windows-msvc.spk
```

测试覆盖：frontmatter 与顶部元数据、标题/正文/评论/进度解析、阻塞解析与边、显式 tracker 目录声明、
原子创建/更新/评论写、只读降级与能力开关、路径逃逸拒绝、大量非法输入、本地 git 探测（未跟踪/已跟踪/
worktree）以及后端注册优先级；全部使用临时工作区夹具，不依赖网络。
