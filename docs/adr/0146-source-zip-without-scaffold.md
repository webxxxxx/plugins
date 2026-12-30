# ADR-0146：源码 ZIP 导出容忍缺少构建脚手架的项目

> 后续修订（ADR-0147）：用户指出导出 ZIP 缺少构建脚本，本 ADR 的“只导出已有源码、不补脚手架”方案已被取代；导出现在会在临时 staging 目录调用 `ensure_scaffold` 补齐标准构建文件后打包，原工作区仍不改写。下文决策/取舍保留为当时的历史记录，当前行为以 ADR-0147 与 runbook §110 为准。

## 背景与事实

- 2026-12-30 用户在简单项目 `proj-fe8f063a987b`（工作区 `C:\Users\zh\.webxui\projects\test-996e84c1`）点击“下载源码”导出 ZIP 时收到：
  `读取 C:\Users\zh\.webxui\projects\test-996e84c1\Cargo.toml 失败：系统找不到指定的文件。 (os error 2)`。
- 该工作区由早期简单项目路径产生，只有 `.webxui/project.json` 与 `webxui/` 源码（`components/forms/host/lib/pages/service/shared/styles` 等），没有当前标准工程的 `Cargo.toml`、`src/main.rs`、`build.sh`、`build.json`、`package/manifest.json`、`webxui/package.json` 等。简单项目编辑/预览已在 ADR-0145 改为不依赖 Vite，因此不能通过补造脚手架来“修好”导出。
- 工作台“下载源码”按钮调用插件 `export_source_zip({id})`（`plugins/webxui/package/payload/web/projects/app.js` 约 2212 行）。插件 `Webui::export_source_zip`（`src/main.rs` 约 1296 行）把结果写入宿主 blob；调用链进入 `project_bundle::export_source_zip`（`src/project_bundle.rs` 约 216 行）。
- `export_source_zip` 在打包前无条件调用 `standard_project::ensure_source_backend(root)`；该函数调用 `migrate_template_backend`，未找到 `src/main.rs` 时返回 false，随后调用 `ensure_cargo_git_dependencies`，后者强制 `fs::read_to_string(root/Cargo.toml)`，缺失即报上述错误。实际源码收集逻辑 `collect_source` 本身能遍历并导出存在的 `webxui/` 文件，且已跳过依赖/构建/版本目录。
- 完整标准工程导出时仍应执行后端模板迁移与 Cargo 依赖修正；只有缺少 `Cargo.toml` 的非完整简单项目需要跳过该准备步骤。

## 决策

1. `project_bundle::export_source_zip` 在调用 `ensure_source_backend(root)` 前检查 `root/Cargo.toml` 是否存在：存在则保持现有标准后端准备流程不变；不存在则跳过准备步骤，不创建/不修改任何工程文件。
2. 缺少 `Cargo.toml` 的导出仍收集工作区现有源码（`webxui/`、`package/`、`src/`、`.webxui/`、根目录文件，沿用既有目录过滤与 64 MiB/4096 文件限制），并生成一份专门说明：该 ZIP 是当前简单项目的已有源码导出，缺少标准构建文件，不能直接按标准 spk 工程构建/发布；继续编辑页面不受影响。文件名仍为 `<项目名>-source.zip`。
3. 补 Rust 单元测试：在没有 `Cargo.toml` 的临时工作区导出，断言 ZIP 含 `webxui/pages/home.svelte`、`.webxui/project.json` 与说明文件，不含/不生成 `Cargo.toml`；现有完整工程的导出测试继续验证模板迁移分支。临时目录放在项目 `target/test-tmp` 并清理。
4. 更新插件文档与 runbook；重装后通过真实宿主 `export_source_zip` 调用下载并检查 ZIP 内容。

## 取舍与边界

- 不自动为旧简单项目补 Vite/Rust 脚手架，不修改项目文件；用户仍可继续以简单项目方式编辑。缺少构建文件时 ZIP 只保证包含已有源码，不承诺可构建。
- 如果 `Cargo.toml` 存在但内容异常，仍按原逻辑报错；如果只有部分标准文件，沿用已有逻辑处理（例如本次修改不改 `Cargo.toml` 存在时的行为）。
- 目录过滤、大小限制、路径安全和文件名规则不变；不改变工作台按钮与下载协议。

## 验证方式

- `cargo test --offline project_bundle`：新增加缺少 `Cargo.toml` 导出测试和现有完整工程导出测试通过。
- 插件全量 Rust 测试；重新打包安装后，真实宿主调用 `export_source_zip({id:"proj-fe8f063a987b"})` 返回 blob，读取 ZIP 确认包含 `webxui/pages/test.svelte` 等现有文件且无 `Cargo.toml`，工作区没有被补写脚手架。
- `D:\bd` 保持用户原有 `home.svelte` 改动。

## 验证结果（2026-12-30）

- Rust：`cargo test --offline project_bundle` 2 项通过（原有完整工程导出仍含 `Cargo.toml` 并执行模板迁移；新增无 `Cargo.toml` 的简单项目导出）；webxui 插件 Rust 全量 **218 passed**。
- 真实宿主（最终安装 WebXUI 0.3.211，PID 1532）：调用 `export_source_zip({id:"proj-fe8f063a987b"})` 返回 `$blob`，blob 读取 397,115 字节；ZIP 含 `webxui/pages/test.svelte`、`.webxui/project.json`、`webxui/` 组件资源与 `源码使用说明.md`，不含 `Cargo.toml`；导出后工作区仍没有 `Cargo.toml`（没有被补写脚手架）。说明文件写明“简单项目当前源码包、缺少标准构建文件、不能直接按标准 spk 工程构建或发布”。
- 安装：WebXUI 0.3.211（PID 1532），编辑器主包仍为 `svelte-pXJJItyx.js`、CSS `svelte-r0MpGk7a.css`，与构建产物 SHA-256 一致；`D:\bd` 保持用户原有 `home.svelte` 改动。
- 说明：ADR-0146 的导出实现随后被 ADR-0147 取代（源码 ZIP 会补齐构建脚手架）；本节验证的“无构建脚手架的 ZIP 可下载”仅为当时中间状态。
