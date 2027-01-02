# 0211 默认工作区目录直接使用项目名称

- 日期：2027-01-02
- 状态：Accepted
- 关联代码：`plugins/webxui/src/workbench/store.rs`、`plugins/webxui/src/workbench/tests.rs`、`plugins/webxui/package/config.schema.json`、`plugins/webxui/README.md`

## 背景

用户创建标题为 `PdfCraft` 的项目后，工作区目录（以及 Agent 中显示的项目名）变成了 `pdfcraft-6fe534ae`，询问为什么多了后缀。

当前事实：

- #304 的默认工作区实现沿用旧 simple 项目默认目录规则：`<default_workspace>/<slug>-<hash>`，其中 `slug = slugify(title, "work")`、`hash = stable_hash("{title}|{slug}")[..8]`。`PdfCraft` 的 slug 是 `pdfcraft`，hash 前 8 位是 `6fe534ae`，因此目录为 `pdfcraft-6fe534ae`。
- 项目标题本身仍为 `PdfCraft`，WebXUI 项目登记中 `title` 未改变；但 Agent 项目名由目录名派生（`agent.project_open` 以 basename 为名），所以 Agent 项目列表中显示 `pdfcraft-6fe534ae`。
- 当时选择带 hash 是为了避免同名标题（尤其纯中文标题 slug 退化为 `work`）覆盖已有目录；代价是目录名不可预测、带随机外观后缀。
- 用户现有项目 `proj-0a7e9487ea59`（`PdfCraft`）正在运行 delivery flow `run-1798898971209-6`，停在 `require` 等待 3 个问题回答，且有 1 个 Agent 会话；不允许在改动中移动/破坏它。

## 决策

1. 配置了 `workbench.default_workspace` 且创建项目未填写 workspace 时，目录名改为清理后的项目标题：ASCII 字母数字转小写，空格与其它符号折叠为 `-`，保留中文等非 ASCII 字母数字与 `_`/`-`；去掉首尾的 `-`、空格和点；最长 60 字符；空结果回退 `project`；Windows 保留名（CON/PRN/AUX/NUL/COM1-9/LPT1-9）追加 `-project`。不再附加 hash。
2. 生成的目标目录已存在时（包括同名项目已存在或同名目录未登记），`wb_project_create` 在创建任何文件或登记项目之前返回可读错误：`默认工作区目录已存在：<路径>；请修改项目标题或显式填写 workspace`。不静默加后缀、不复用已有目录、不覆盖，也不返回已有项目当作创建成功。
3. 未配置默认工作区时保持原行为：simple 项目仍落到 `%USERPROFILE%/.webxui/projects/<slug>-<hash>`；complex 项目仍要求显式 workspace。显式 workspace 逻辑不变。
4. 已存在的项目（包括 `pdfcraft-6fe534ae`）不自动改名或迁移；其 WebXUI 登记、Agent 登记、flow run 与会话路径保持不变。现有项目的改名/迁移需另行处理并避开活动 flow。
5. 文档与 schema 描述同步：目录示例从 `<默认根目录>/<项目名>-<8位哈希>` 改为 `<默认根目录>/<项目名>`；README 说明重名会报错。

## 取舍

- 目录名与项目名一致、可预测，中文标题不再退化为 `work`；代价是同名项目创建会失败，需要用户改标题或显式 workspace。
- 只改变配置默认工作区下的新建项目；旧 simple 默认目录和已有带 hash 项目保持兼容，避免破坏现有项目、Agent 会话与运行中的 flow。
- 项目标题后续若重命名，工作区目录仍不会自动跟随（与既有行为一致）。

## 验证方式

- `workbench_config`/`store` 单测：`PdfCraft` 生成 `pdfcraft`；中文标题保留中文；空白/符号标题回退；Windows 保留名加后缀；目标目录已存在时报错且不登记项目。
- WebXUI Rust 全量、`node scripts/workbench-ui-test.mjs`、`node --check`、JSON 与 `git diff --check`。
- 构建安装后在真实宿主用临时默认工作区创建 `Verify 307`（不写 workspace）核对目录为 `verify-307`；第二次同名创建应报目录已存在；临时项目与目录清理，不改动用户 `pdfcraft-6fe534ae` 与运行中的 flow。

## 实现事实（#307）

- `plugins/webxui/src/workbench/store.rs`：`default_workspace_under` 改用 `workspace_dir_name(title)`（ASCII 小写、空格/符号折 `-`、非 ASCII 保留、最长 60、空回退 `project`、Windows 保留名加 `-project`，不带哈希）；`create_project_with_default` 在解析默认工作区后、创建/登记前检查目标目录，存在即返回 `默认工作区目录已存在：...；请修改项目标题或显式填写 workspace`，同名声明的重复创建也报错而不是返回已有项目。未配置默认工作区的 simple 路径仍用 `project_dir_name`（`<slug>-<hash>`）。
- 单测：`store.rs` 新增 `workspace_dir_uses_project_name_without_hash`；`workbench/tests.rs` 新增 `default_workspace_directory_uses_project_name_without_hash`（含重复创建报错、中文目录）与 `default_workspace_rejects_existing_directory_without_silent_suffix`。
- 文档/版本：WebXUI 0.3.217；ADR-0208 后续修订、README、config schema 描述、runbook、changelog 同步。现有项目（含 `pdfcraft-6fe534ae`）不改名、不迁移。
- 验证（分支 `feat/307`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **229 passed / 0 failed**；`node scripts/workbench-ui-test.mjs` **52 passed**；`node --check app.js`、`node --check workbench.js`、manifest/changelog/config schema JSON、`git diff --check` 通过。
- 部署与真实宿主（2027-01-02）：构建安装 WebXUI 0.3.217（`plugin list` running，PID 19504）；安装后的 `webxui.exe`、`config.schema.json` 与分支源码/构建 SHA-256 一致，manifest 版本 0.3.217。临时把 `workbench.default_workspace` 设为 `target/verify-307/workspace-root` 后，真实 `wb_project_create {title:"Verify 307", kind:"complex"}` 创建工作区 `...\workspace-root\verify-307`（无哈希后缀，`.workbench/project.json` 存在）；再次同名创建返回 `默认工作区目录已存在：...\verify-307；请修改项目标题或显式填写 workspace`，项目列表仍只有 1 个 `Verify 307`。验证期间用户现有 `PdfCraft` 项目仍为 `plugins\pdfcraft-6fe534ae`，目录保留，delivery run `run-1798898971209-6` 仍为 `parked`/`require`；临时项目已删除、临时目录清理、活动配置按备份原字节恢复（保留用户 `default_workspace=D:\learn\harmess_workspace\plugins\plugins`）。
