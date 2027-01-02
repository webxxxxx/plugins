# 0210 主应用新建项目弹窗复用默认工作区并显示配置路径

- 日期：2027-01-02
- 状态：Accepted
- 关联代码：`plugins/webxui/src/workbench/{mod.rs,tests.rs}`、`plugins/webxui/package/payload/web/projects/app.js`、`plugins/webxui/package/payload/web/workbench.js`、`plugins/webxui/package/manifest.json`

## 背景

用户反馈：在 WebXUI 主应用「新建项目」弹窗选择复杂项目、不填工作区时仍报错“复杂项目需要工作区绝对路径”，且“工作区绝对路径”输入框的 placeholder 固定为 `D:\work\my-app`，没有显示 WebXUI 全局配置的默认工作区。

当前事实：

- #304 已增加 `workbench.default_workspace`，后端 `wb_project_create` 在 `workspace` 缺省/null/空白时使用 `<default_workspace>/<slug>-<8位hash>`；工作台表单 `workbench.html` / `workbench-model.mjs` 已改为允许留空。
- 但主应用创建弹窗 `projects/app.js::newProject` 仍对复杂项目执行前端校验：`values.workspace.trim() === ""` 时直接 `throw new Error("复杂项目需要工作区绝对路径")`，不会调用后端，因此配置的默认工作区不生效；其字段定义 placeholder 硬编码为 `D:\work\my-app`。
- `wb_project_templates` 返回前端/后端模板列表与 `defaults.frontend/backend`，是主应用创建弹窗打开时已经调用的能力；该响应目前不含默认工作区。`get_refine_config` 只返回 refine 参数，不返回 workbench 配置。

## 决策

1. `wb_project_templates` 响应增加顶层 `default_workspace` 字符串：从活动配置读取 `workbench.default_workspace`，仅当配置值为绝对路径时返回其显示字符串，未配置、配置损坏或非绝对路径时返回空串。不新增能力；创建弹窗原本就会调用该接口。
2. 主应用 `newProject` 弹窗：`workspace` 字段 placeholder 使用 `catalog.default_workspace`（非空时），未配置时保持原 placeholder `D:\work\my-app`；复杂项目留空不再抛前端错误，请求中省略 `workspace` 字段，由后端决定默认工作区或返回可读错误。
3. 工作台创建表单（`workbench.html` / `workbench.js`）在 `loadProjectTemplates` 成功后同样用 `catalog.default_workspace` 更新 `#wb-workspace` 的 placeholder；未配置时保持原提示。非空 workspace 仍按原逻辑提交并由后端校验绝对路径。
4. 不改变 #304 的后端行为与配置键；配置损坏/非绝对路径时 placeholder 为空回退显示，留空提交仍由 `wb_project_create` 返回配置错误。

## 取舍

- 将默认工作区放进 `wb_project_templates` 响应，避免为 placeholder 增加新的配置读取能力或让创建弹窗多发一次请求；该字段属于“项目创建默认值”，随模板目录一起返回。
- 后端在配置损坏时不会让模板列表失败：只回退空 placeholder；用户留空创建复杂项目时仍会得到明确配置错误。
- 两个创建入口（主应用弹窗与工作台表单）共用同一配置来源与服务端默认逻辑，避免再次出现一个入口允许留空、另一个入口前端硬拦的分叉。

## 验证方式

- WebXUI 单测：`wb_project_templates` 未配置时 `default_workspace` 为空；配置绝对路径时返回该路径；配置为相对路径时返回空串（创建时仍报绝对路径错误）。
- 工作台 UI 测试、`node --check`、JSON 与 `git diff --check`。
- 构建安装后在真实宿主验证 `wb_project_templates` 返回配置的默认工作区；浏览器打开主应用新建项目弹窗，确认 placeholder 显示配置路径，复杂项目留空工作区可创建成功（测试后删除临时项目并恢复配置/目录）。

## 实现事实（#306）

- `plugins/webxui/src/workbench/mod.rs`：`wb_project_templates` 在模板 catalog 上附加 `default_workspace`，通过 `Workbench::default_workspace()` 读取活动配置；未配置、配置读取失败、非绝对路径均返回空串，模板列表本身仍成功。
- `plugins/webxui/package/payload/web/projects/app.js`：`newProject` 读取 `catalog.default_workspace` 作为工作区字段 placeholder；复杂项目不再前端抛“复杂项目需要工作区绝对路径”，workspace 为空时请求省略 `workspace` 字段，由后端使用默认或报错。
- `plugins/webxui/package/payload/web/workbench.js`：`loadProjectTemplates` 用 `catalog.default_workspace` 更新 `#wb-workspace` placeholder，未配置保持原提示。
- `package/manifest.json`：`wb_project_templates` 描述补充 `default_workspace`；版本 0.3.216；README、runbook、changelog 同步。
- 单测：`project_templates_catalog_lists_frontends_backends_and_defaults` 增加未配置断言；新增 `project_templates_catalog_includes_configured_default_workspace` 覆盖绝对路径、相对路径与损坏配置。
- 验证（分支 `feat/306`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **226 passed / 0 failed**；`node scripts/workbench-ui-test.mjs` **52 passed**；`node --check app.js`、`node --check workbench.js`、manifest/changelog JSON、`flow.exe validate workbench.delivery.json`、`git diff --check` 通过。
- 部署与真实宿主（2027-01-02）：构建安装 WebXUI 0.3.216（`plugin list` running，PID 11372）；安装后的 `webxui.exe`、`projects/app.js`、`workbench.js` 与分支源码/构建 SHA-256 一致；安装 manifest 版本 0.3.216。临时把活动配置 `workbench.default_workspace` 设为 `target/verify-306/workspace-root`：`wb_project_templates.default_workspace` 返回该路径；Edge headless 打开主应用新建项目弹窗，选择 complex、填写名称、工作区留空时 placeholder 精确等于配置路径且无 console error；提交后项目 `proj-283a9e3562a6` 创建于 `...\workspace-root\verify-306-dialog-0f685796`（`.workbench/project.json` 存在），未再出现前端“复杂项目需要工作区绝对路径”错误。验证后临时项目已删除、工作区清理、活动配置按备份原字节恢复（SHA-256 一致，保留用户原有的 `default_workspace=D:\learn\harmess_workspace\plugins\plugins`）。截图保留 `target/verify-306/dialog.png`。
