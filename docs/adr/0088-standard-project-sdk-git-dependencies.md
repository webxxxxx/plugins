# 0088 标准项目 SDK 改用固定 Git rev 依赖

## 背景与事实

- 之前标准项目每个源码包都带 `sdk/rust`（`svcd-plugin` + `webxui-app-runtime`），由模板构建的 `vendor_sdk` 复制；这是为离线/自包含构建采用的路径依赖方案，但导致每个项目重复携带 SDK，升级要重新 vendor。
- 用户要求公共 SDK 不再进每个项目源码包，统一在 Cargo.toml 配置依赖。
- `svcd-plugin` 与 `webxui-app-runtime` 位于 `webxxxxx/plugins` 仓库的 `sdk/rust` 与 `sdk/rust/webxui-app-runtime`；Cargo git 依赖只能从仓库根 workspace 发现子目录包，原仓库根无 Cargo.toml。
- 模板/导出逻辑在 `plugins/webxui/src/standard_project.rs`、`project_bundle.rs`：`ensure_scaffold` 生成 Cargo.toml，`ensure_source_backend`/`ensure_bootstrap_backend` 升级旧模板，`export_source_zip` 打包源码（跳过 `sdk`）。

## 决策

- `webxxxxx/plugins` 仓库根新增虚拟 workspace `Cargo.toml`：
  - `members = ["sdk/rust", "sdk/rust/webxui-app-runtime"]`
  - `exclude` 排除 `plugins`、`samples`、`tools`、`templates` 及其他 SDK 子包，保证现有插件仍独立构建。
- 标准项目 `Cargo.toml` 声明固定 git rev：
  ```
  svcd-plugin = { git = "https://github.com/webxxxxx/plugins", rev = "<统一常量>", package = "svcd-plugin" }
  webxui-app-runtime = { git = "https://github.com/webxxxxx/plugins", rev = "<统一常量>", package = "webxui-app-runtime" }
  ```
  版本只在 `standard_project.rs` 的 `SDK_GIT_REV` 一处维护；升级 SDK 改常量并发布。
- 模板不再复制 `sdk/`；源码 ZIP 跳过 `sdk` 目录并包含上述 git 依赖的 Cargo.toml；`sdk/` 不再属于项目交付物。
- 升级兼容：`ensure_source_backend`/`ensure_bootstrap_backend` 把旧项目的 `../../sdk/rust` 路径依赖替换为 git 依赖（保留 `serde_json` 等其他依赖）；旧模板迁移为 thin main；自定义后端只规范化 Cargo 依赖，不覆盖 main；`prepare_build` 对所有项目先规范化，避免旧项目无迁移时仍触发 template vendor。
- 首次构建/源码解压构建需要能访问该 Git 仓库；离线环境由 Cargo 全局缓存承担，不再复制进每个项目。

## 验证

- 插件仓库根 `cargo test -p webxui-app-runtime`、WebXUI `standard_project`/`project_bundle` 测试通过。
- 导出用户项目源码 ZIP：`sdk/` 不存在，Cargo.toml 为 git rev 依赖；解压后 `cargo check` 能拉取并编译通过。
- 标准项目构建不再把 `sdk/` vendor 进项目。
