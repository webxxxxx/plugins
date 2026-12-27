# ADR-0048：template.build 对仓库外 Rust 工程自动移植 SDK

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/template/src/main.rs`、`plugins/template/tests/`、`plugins/template/README.md`

## 背景

复杂项目手动发布（WebXUI 标准 spk）经 WebXUI `export_project_source` 导出到系统临时目录（`.../publish-ws-.../<appId>`），再调用 `template.build`。构建失败：`cargo exited 101`，日志 `no matching package named svcd-plugin found`（搜索 `D:\svcd\data\temp\sdk\rust`）。这是标准 spk 在临时目录构建的阻塞问题，与 fat 标志无关。

## 事实

- `export_project_source` 生成的 Rust 工程 `Cargo.toml` 固定写 `svcd-plugin = { path = "../../sdk/rust" }`，这是 plugins 仓 `plugins/plugins/<id>` 布局的相对路径；`README` 也明确按该布局说明。
- 仓库外的 Rust 工程需要 `vendor_sdk` 把 `sdk/rust` 复制到工程内并把 Cargo 路径改成 `sdk/rust`（template 的 `create` 流程已这样做，plugin-tools `vendor_sdk` 已有实现）。
- `template.build` 目前直接调用 `plugin_tools::build_project`，不会为已存在的仓库外工程调用 `vendor_sdk`；WebXUI 发布把项目导出到临时目录，因此 cargo 找不到 sdk。
- 在 plugins 仓内构建的工程（`../../sdk/rust` 解析存在）不应被改写 Cargo.toml。

## 事实补充（发布复核）

- vendor SDK 后 cargo 构建成功，但 `plugin bundle` 报 `capabilities[0] (ping): effect is required and must be "read" or "write"`：WebXUI `export_project_source` 生成的示例 `ping` 能力缺少 `effect`，导致标准 app 无法打包。需要在导出 manifest 的 ping 能力上加 `"effect": "read"`。

## 决策

1. template 在 `build` 前检查项目根：
   - 若 `Cargo.toml` 存在且含 `../../sdk/rust`，解析 `dir/../../sdk/rust/Cargo.toml`；
   - 解析不存在（仓库外/临时导出目录）时，通过 template 的 `open_repo(false)` 获取模板仓的 `sdk/rust`，调用 `plugin_tools::vendor_sdk(&repo, &dir, "rust")`：复制 `sdk/rust` 到工程内并把 `Cargo.toml` 的路径改写为 `sdk/rust`；
   - 仓库内正常项目（路径解析存在）保持原样，不改写。
2. 只对需要 Rust SDK 的工程触发；不改变 template build 的 fat/composite 校验，也不改变导出工程格式本身（导出源码 zip 仍保持仓布局相对路径，由构建时按需 vendor）。
3. 测试：template 单元测试验证 `needs_rust_sdk_vendor` 对仓库外临时工程为 true、仓库内布局为 false（或等价 helper 测试）；template 全量测试。
4. WebXUI 导出标准工程的示例 `ping` capability 加 `"effect": "read"`，使 `plugin bundle` 校验通过；补导出测试断言。
5. 版本：template 0.1.7 + WebXUI 0.3.182；部署后重试真实发布验证标准 spk 构建成功。

## 取舍

- 把 SDK 复制到临时导出工程会增加构建目录体积，但保证脱离插件仓库也能构建；现有 `vendor_sdk` 已是同一策略，复用最一致。
- 导出源码 zip 不提前包含 sdk/rust：避免导出包体积增加，构建时（包括 CI/临时发布）再 vendor；如果用户在仓库外直接 `cargo build` 而不经 template，仍需 `./build.sh`/template；README 可补充说明。

## Implementation

- 实施分支 `fix/147`（#146 票）；template 0.1.7 + WebXUI 0.3.182。
- template：`needs_rust_sdk_vendor(dir)` 检查 `Cargo.toml` 含 `../../sdk/rust` 且 `dir/../../sdk/rust/Cargo.toml` 不存在；`build_result` 在构建前用 `open_repo(false)` + `plugin_tools::vendor_sdk(&repo, &dir, "rust")` 移植 SDK；仓库内可解析项目跳过。新增单测 `rust_sdk_vendor_detects_external_projects_only`。
- WebXUI：`export_project_source` 生成的示例 `ping` capability 增加 `"effect": "read"`；导出测试断言；解决 `plugin bundle` 的 effect 必填校验。
- 真实发布：部署 template 0.1.7 + WebXUI 0.3.182 后，对 `D:\test` 调用 `publish_workspace(mode=fat, packaging=standard, target=local)` 成功：cargo 编译通过（SDK 副本位于临时工程 `todo/sdk/rust`）、plugin bundle 签名成功；`D:\test\releases\0.1.0.json` 写入，release list total=1（version 0.1.0、mode fat、packaging standard、gitHead 03e6a290、发布 spk `todo-0.1.0-x86_64-pc-windows-msvc.spk`）。

## Verification

- template 全量 `cargo test`：通过（11 单测 + 4 集成）；新增槽位/移植检测测试通过。
- WebXUI 全量 `cargo test`：**239 passed**；导出测试 `export_project_source_writes_buildable_scaffold_with_both_targets` 通过（45.92s）。
- 真实宿主（2026-12-27，template 0.1.7 + webxui 0.3.182）：手动发布真实成功，发布记录 `D:\test\releases\0.1.0.json`，spk 位于 `d:\svcd\data\catalog\packages\todo-0.1.0-x86_64-pc-windows-msvc.spk`（882688 字节，已签名）；`wb_releases_list` 返回 total=1。
- 验证过程为临时/用户项目真实发布；发布产物写入本地 store catalog（发布意图由用户原操作触发，失败后重试成功）。
- 限制：导出源码 zip 仍不预先含 sdk/rust，需经 template.build 或仓库内布局构建；仓库内工程不改写 Cargo.toml。
