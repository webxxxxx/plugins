# ADR-0048：template.build 对仓库外 Rust 工程自动移植 SDK

- 状态：Proposed（2026-12-27；实施票待开）
- 关联：`plugins/template/src/main.rs`、`plugins/template/tests/`、`plugins/template/README.md`

## 背景

复杂项目手动发布（WebXUI 标准 spk）经 WebXUI `export_project_source` 导出到系统临时目录（`.../publish-ws-.../<appId>`），再调用 `template.build`。构建失败：`cargo exited 101`，日志 `no matching package named svcd-plugin found`（搜索 `D:\svcd\data\temp\sdk\rust`）。这是标准 spk 在临时目录构建的阻塞问题，与 fat 标志无关。

## 事实

- `export_project_source` 生成的 Rust 工程 `Cargo.toml` 固定写 `svcd-plugin = { path = "../../sdk/rust" }`，这是 plugins 仓 `plugins/plugins/<id>` 布局的相对路径；`README` 也明确按该布局说明。
- 仓库外的 Rust 工程需要 `vendor_sdk` 把 `sdk/rust` 复制到工程内并把 Cargo 路径改成 `sdk/rust`（template 的 `create` 流程已这样做，plugin-tools `vendor_sdk` 已有实现）。
- `template.build` 目前直接调用 `plugin_tools::build_project`，不会为已存在的仓库外工程调用 `vendor_sdk`；WebXUI 发布把项目导出到临时目录，因此 cargo 找不到 sdk。
- 在 plugins 仓内构建的工程（`../../sdk/rust` 解析存在）不应被改写 Cargo.toml。

## 决策

1. template 在 `build` 前检查项目根：
   - 若 `Cargo.toml` 存在且含 `../../sdk/rust`，解析 `dir/../../sdk/rust/Cargo.toml`；
   - 解析不存在（仓库外/临时导出目录）时，通过 template 的 `open_repo(false)` 获取模板仓的 `sdk/rust`，调用 `plugin_tools::vendor_sdk(&repo, &dir, "rust")`：复制 `sdk/rust` 到工程内并把 `Cargo.toml` 的路径改写为 `sdk/rust`；
   - 仓库内正常项目（路径解析存在）保持原样，不改写。
2. 只对需要 Rust SDK 的工程触发；不改变 template build 的 fat/composite 校验，也不改变导出工程格式本身（导出源码 zip 仍保持仓布局相对路径，由构建时按需 vendor）。
3. 测试：template 单元测试验证 `needs_rust_sdk_vendor` 对仓库外临时工程为 true、仓库内布局为 false（或等价 helper 测试）；template 全量测试。
4. 版本只升 template（0.1.7）；WebXUI 0.3.181 已发布，部署 template 后重试真实发布验证标准 spk 构建成功。

## 取舍

- 把 SDK 复制到临时导出工程会增加构建目录体积，但保证脱离插件仓库也能构建；现有 `vendor_sdk` 已是同一策略，复用最一致。
- 导出源码 zip 不提前包含 sdk/rust：避免导出包体积增加，构建时（包括 CI/临时发布）再 vendor；如果用户在仓库外直接 `cargo build` 而不经 template，仍需 `./build.sh`/template；README 可补充说明。

## Implementation

待实施后回写。

## Verification

待实施后回写。
