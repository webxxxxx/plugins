# 0085 标准 Svelte 项目源码 ZIP 下载

## 背景

- 首页项目行「导出 .wxui」下载的是 `webxui-svelte-project/1` JSON 归档，适合 WebXUI 内导入恢复，但不是可直接解压构建的源码树 ZIP。
- 旧编辑器的「下载源码」是 AOT 源码工程导出，已按约定删除；标准 Svelte 项目本身是源码工程，需要在编辑器顶栏提供明确的「下载源码」ZIP 入口。

## 决策

- 插件新增 `export_source_zip` 能力：把项目工作区源码打包成 ZIP（`<项目名>-source.zip`），包含 `webxui/`、`package/`、`src/`、`sdk/`、根目录构建文件（`build.sh`/`build.json`/`Cargo.toml` 等）与 `.webxui/project.json`；额外生成 `源码使用说明.md`（环境要求、构建命令、产物位置、目录说明），并把 Cargo.toml 的 `../../sdk/rust` 改写为包内 `sdk/rust`；排除 `node_modules`、`dist`/构建产物、`target`、`out`、`releases`、`.workbench`、`.scratch`、`.git`、`package/payload`、`.webxui/versions` 和临时/测试缓存，上限 64 MiB。
- 编辑器 `PluginApi` 增加可选 `exportSourceArchive(id)`，走宿主 `$blob` 传输与 `downloadBlob`；`svelte-project-api` 通过 `invokeResult` + `downloadBlob` 实现。
- 编辑器顶栏导出菜单在插件宿主且有当前文件时显示明确菜单项「下载源码」（`.zip`）；下载前先刷盘保存当前改动，失败给出可读错误。
- 首页项目树标准项目导出按钮改为「下载源码 ZIP」并走同一 `export_source_zip` blob 通道；项目总览头部提供明确的「下载源码」按钮；不再用旧 `wb_project_export` JSON 帧（大项目超过 1 MiB 会 30 秒超时）。

## 验证

- 单测：ExportMenu 菜单项触发回调；适配器调用 `export_source_zip` 并下载 blob。
- Rust 单测：ZIP 包含源码根文件、`webxui/pages`，排除 `node_modules` / `dist`。
- 真实编辑器点击「导出 → 下载源码」得到可解压源码 ZIP。
