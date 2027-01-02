# 0208 WebXUI 默认工作区配置（workbench.default_workspace）

- 日期：2027-01-02
- 状态：Accepted
- 关联代码：`plugins/webxui/src/workbench_config.rs`、`plugins/webxui/src/workbench/tasks.rs`、`plugins/webxui/src/workbench/mod.rs`、`plugins/webxui/src/workbench/store.rs`、`plugins/webxui/package/config.schema.json`、`plugins/webxui/package/config/config.json`、`plugins/webxui/package/payload/web/{workbench.html,workbench-model.mjs}`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景

用户要求：WebXUI 配置中增加“默认工作区地址”；配置后，新建项目未填写工作区时自动落在该默认目录下。

当前事实：

- 插件活动配置由 `workbench_config::active_config_path` 解析，`WorkbenchConfig` 目前只包含 `workbench.serial_development`；未知键与错误类型由 `WorkbenchConfig::parse` 拒绝。配置模板是 `package/config/config.json`，宿主「配置」页表单由 `package/config.schema.json` 生成。
- `wb_project_create` 的 `workspace` 缺省、`null` 或空白时：simple 项目落到 `default_project_workspace(title)` 计算的 `%USERPROFILE%/.webxui/projects/<slug>-<hash>`；complex 项目直接报错 `复杂项目需要 workspace（绝对路径）`。显式 workspace 必须是绝对路径，并通过 `ensure_usable_workspace`（拒绝磁盘根目录、插件 data 目录及其上下级目录）。
- 工作台创建表单 `workbench.html` 的 `#wb-workspace` 带 `required`；`projectCreateArgs`（`workbench-model.mjs`）对空工作区抛“工作区路径不能为空”，因此 UI 无法省略工作区。
- `store::create_project` 的其他调用方是项目归档导入 `project_bundle.rs`（导入有自己的 workspace 决策）与 selftest；本项只改变工作台 `wb_project_create` 入口，导入行为保持不变。

## 决策

1. 新增配置键 `workbench.default_workspace`：字符串，默认 `""`（未配置）；空白字符串视为未配置。配置模板与 schema 增加该字段；`WorkbenchConfig::parse` 校验类型并为非空值保存 `Option<PathBuf>`，未知键与错误类型仍被拒绝。
2. 只在 `wb_project_create` 的 `workspace` 缺省、`null` 或空白时读取该配置，且延迟到确定缺省后再读取：显式传入 workspace 时不依赖默认工作区配置，配置文件损坏也不影响显式工作区创建。配置值必须是绝对路径，否则省略工作区的创建返回 `workbench.default_workspace 必须是绝对路径`；配置读取失败（坏 JSON、未知键、错误类型）时省略工作区的创建返回该配置错误。
3. 配置后的项目目录为 `<default_workspace>/<slug>-<hash>`，slug 与 hash 规则沿用 simple 默认：`slugify(title, "work")` 与 `stable_hash("{title}|{slug}")` 前 8 位。simple 与 complex 项目都适用；显式 workspace 仍优先且仍须为绝对路径。默认根目录不存在时由创建流程按需创建；最终项目目录仍通过 `ensure_usable_workspace` 的安全检查。
4. 未配置时保持原行为：simple 项目落到用户目录 `.webxui/projects/<slug>-<hash>`；complex 项目仍报错要求 workspace。已有项目的 workspace 不迁移、不改变。
5. 前端：`#wb-workspace` 去掉 `required`，placeholder 提示留空使用默认工作区；`projectCreateArgs` 允许空白工作区并在空白时省略 `workspace` 字段，非空时仍校验绝对路径并传入。
6. 文档：README 配置表补充字段，runbook 新增小节，WebXUI 版本升至 0.3.214。

## 取舍

- 目录名带 8 位哈希，避免同名标题（尤其纯中文标题的 slug 会退化为 `work`）在默认根下互相覆盖；代价是目录名不等于标题。
- 默认工作区只影响新建项目；已有项目、重命名、升级和归档导入不改变 workspace。
- 前端无法预先知道默认工作区路径，因此留空时由后端决定；未配置默认工作区时 complex 项目留空会在创建时得到后端可读错误，simple 项目仍沿用用户目录默认。

## 验证方式

- `workbench_config` 单测覆盖模板、字段解析、空白值、错误类型与未知键。
- WebXUI 单测覆盖：配置后 complex 与 simple 项目省略 workspace 落在默认根下、显式 workspace 优先、未配置时 complex 仍报错、默认值非绝对路径报错、默认配置损坏时报错但不影响显式 workspace。
- `node scripts/workbench-ui-test.mjs` 覆盖 `projectCreateArgs` 允许省略工作区且非空仍校验绝对路径；`node --check`。
- WebXUI 全量 `cargo test`；构建安装后在真实宿主临时配置默认工作区并调用 `wb_project_create`（不写 workspace）核对目录落点，随后恢复配置并清理临时项目。

## 实现事实（#304）

- 配置：`plugins/webxui/package/config.schema.json` 与 `package/config/config.json` 新增 `workbench.default_workspace`（字符串，默认空）；`src/workbench_config.rs` 增 `default_workspace: Option<PathBuf>`，parse 拒绝对应值非字符串，trim 后空串等价未配置；`--check-config` summary 输出该值（未配置显示 `<unset>`）。
- 创建：`src/workbench/tasks.rs` 增 `Workbench::default_workspace()`；`src/workbench/mod.rs` 的 `wb_project_create` 改为调用 `store::create_project_with_default(paths, arguments, || workbench.default_workspace())`；`src/workbench/store.rs` 抽出 `project_dir_name` 与 `default_workspace_under`，`create_project_with_default` 仅在 `workspace` 缺省/null/空白时调用 resolver，并校验默认根目录为绝对路径；原有 `create_project` 仍委托默认 `None`，归档导入与 selftest 行为不变。未配置时 simple 仍用用户目录默认、complex 报错（错误文案补充可配置 `workbench.default_workspace`）。
- 前端：`workbench.html` 移除工作区 `required` 并加提示；`workbench-model.mjs` 的 `projectCreateArgs` 空白时省略 `workspace`，非空仍校验绝对路径；`workbench-ui-test.mjs` 更新对应断言。
- 单测：`workbench_config.rs` 7 项（含 `accepts_default_workspace_and_treats_blank_as_unset`）；`workbench/tests.rs` 新增 4 项覆盖默认目录创建（simple/complex）、显式 workspace 优先、未配置 complex 报错、非绝对/损坏配置报错且显式 workspace 仍可用。
- 验证（分支 `feat/304`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **221 passed / 0 failed**；`node scripts/workbench-ui-test.mjs` **52 passed**；`node --check workbench.js`、`node --check workbench-model.mjs`、manifest/config schema/config/changelog JSON、`flow.exe validate workbench.delivery.json`、`git diff --check` 通过。
- 部署与真实宿主（2027-01-02）：构建并安装 WebXUI 0.3.214（`plugin list` running，PID 2388）；安装后的 `webxui.exe`、`workbench.html`、`workbench-model.mjs`、`config.schema.json` 与分支源码/构建 SHA-256 一致；安装 manifest 版本 0.3.214，schema 含 `workbench.default_workspace`（string，默认空）。临时把宿主活动配置 `D:\svcd\data\plugins\webxui\config` 的 `workbench.default_workspace` 设为 `target\verify-304\workspace-root` 后调用真实 `wb_project_create`：complex（不传 workspace）落到 `...\workspace-root\verify-304-default-e1e0d32b` 且有 `.workbench/project.json`；simple（不传 workspace）落到 `...\workspace-root\verify-304-simple-47970289` 且有 `webxui/pages/home.svelte`；显式 workspace 项目仍落到显式目录；默认根下恰有 2 个项目目录。验证后临时项目已通过 `wb_project_delete` 删除、工作区目录已移除、活动配置恢复原字节（SHA-256 与备份一致）。用户活动配置原本不含 `default_workspace`，验证未改变其设置。

## 后续修订（#307：默认工作区目录直接使用项目名）

- ADR-0211 修订上述第 3 条：配置了 `workbench.default_workspace` 时，目录不再使用 `<slug>-<8位hash>`，改为清理后的项目标题（`PdfCraft` → `pdfcraft`，中文保留）；同名目录已存在时创建报错，不静默加后缀或复用已有目录/已有项目。未配置默认工作区时的 simple 用户目录默认仍为 `<slug>-<hash>`；显式 workspace 不变。
