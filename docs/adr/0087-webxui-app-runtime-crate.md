# 0087 标准应用后端抽到 webxui-app-runtime crate

## 背景与事实

- 每个标准 spk 应用的 `src/main.rs` 都带有相同样板：`ping`、`state`（JSON Pointer/get/set/patch）、`bootstrap`（postInstall 排队调 `turso.migrate`）。旧模板约 210 行，新模板加入 bootstrap 后更长；不同项目模板还会漂移（如现有项目仍是旧模板）。
- `svcd-plugin` 是所有插件共用的协议/SDK 层（`serve`、`Context`、`Plugin`、`Peer`、blob），不应塞入 WebXUI/Turso 业务约定。
- 标准项目 `Cargo.toml` 最初使用 `svcd-plugin = { path = "../../sdk/rust" }` 由 template build 在仓库外工程中 vendor（后续已改为 Git rev 依赖，见 ADR-0088）；`plugin_tools::vendor_sdk` 复制整个 `sdk/rust` 树并重写 `../../sdk/rust` → `sdk/rust`。把新 crate 放在 `sdk/rust/webxui-app-runtime`（独立包，不是 svcd-plugin 的模块）可自动被 vendor；模板依赖 `../../sdk/rust/webxui-app-runtime` 会得到同一路径重写。
- 导出源码 ZIP 已把 `../../sdk/rust` 重写为 `sdk/rust`，同样覆盖子路径。

## 决策

- 新增独立 crate `webxui-app-runtime`（包名/目录 `sdk/rust/webxui-app-runtime`，依赖 `svcd-plugin = { path = ".." }`）：
  - 提供 `Runtime::new(&Context)`、`Runtime::serve_default`、`data_dir()/peer()`；
  - 实现默认 `Plugin`：`ping`、`state`、`bootstrap`，并 re-export `serve/Context/Exit/Peer/Plugin/ToolOutcome`；
  - 保留自定义扩展路径：项目可包装 `Runtime` 实现自己的 `Plugin`，或在模板薄入口外追加能力。
- 标准模板 `src/main.rs` 缩为薄入口（约 10 行），`Cargo.toml` 增加 `webxui-app-runtime = { path = "../../sdk/rust/webxui-app-runtime" }`（同时保留 `svcd-plugin` 依赖）。
- 旧模板升级：`prepare_build` 仍只对表迁移触发的后端做处理，但已知旧模板（仅 `ping/state[/bootstrap]` 能力）会重写为薄入口并补 Cargo 依赖；发布后由既有 `BuildGuard` 恢复原文件（sdk 目录为生成物，保留）。自定义后端不覆盖；若需要 bootstrap 却没有 bootstrap 能力则明确报错。
- `export_source_zip` 导出前对已知模板做同样的薄入口迁移并写入 `sdk/rust/webxui-app-runtime`，保证源码 ZIP 解压后可独立编译；因 `sdk/` 是生成目录，写入属于脚手架同步。
- 保留 `svcd-plugin` 通用、无 WebXUI/Turso 耦合。

## 验证

- runtime crate 单测覆盖 state save/get/set/patch/delete、非法 pointer、无 data 目录。
- WebXUI 单测：新脚手架生成薄 main + runtime Cargo；旧模板升级幂等；发布准备注入 bootstrap manifest 能力且 guard 恢复。
- 插件构建安装；导出源码 ZIP 含 `sdk/rust/webxui-app-runtime`，解压后 `cargo check` 通过（真实项目 smoke）。
