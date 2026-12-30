# ADR-0158：无页面/headless 项目发布时不在 manifest 声明 ui

- 状态：Accepted（2026-12-31）
- 相关：ADR-0075（标准 spk 工程）、ADR-0152（复杂项目不生成默认页面）、ADR-0153（无页面应用专用提示词）、ADR-0156（无页面入口不写 home，本文修订其 manifest `ui` 部分）

## 背景与当前事实

- 用户反馈：`zword 0.1.1` 仍不对——`zword` 是无页面应用，manifest 里的 `ui` 不应该配置。
- 事实核对（2026-12-31）：
  - 工作区 `D:\learn\harmess_workspace\plugins\plugins\zword\package\manifest.json` 当时仍有 `"ui": {"type":"web","entry":"index.html"}`；已发布 `zword 0.1.1` spk 的 manifest 也含 `ui: {"entry":"index.html","type":"web"}`。`0.1.1` 只修复了前端入口 `ENTRY_PAGE` 与 `pages.home` 兜底。
  - `zword` 为 `kind:"complex"`、`headless:true`，`webxui/pages/` 为空、`webxui/current.json` 的 `pages` 为 `[]`（ADR-0152/0156 已确认）。
  - `plugins/webxui/src/standard_project.rs` 的 `ensure_scaffold_inner` 在创建 manifest 时只看 `webxui/index.html`；`prepare_build` 在发布准备时只要 `webxui/index.html` 或 `package/payload/web/index.html` 存在就总是写 `manifest["ui"]`，从不因无页面/headless 移除它。
  - **宿主打包行为**：`plugin-manager` 的 `src/manage/ops/bundle/manifest.rs` 在 manifest 没有 `ui` 且包内存在 `payload/web/` 时，自动补 `ui: {"type": "web"}`。因此只从源 manifest 删除 `ui`，spk 仍会出现 `ui:{"type":"web"}`（0.1.2 实测正是如此：源 manifest 无 ui，但 spk manifest 仍被自动补上）。
  - host manifest 的 `ui` 是可选的：`export`、`hysteria`、`mcp`、`openai`、`sshd`、`sshfs`、`store`、`template`、`web-fetch`、`web-search` 等插件都没有 `ui`；`plugin verify` 与打包不要求它存在。当前仓库中所有带 `package/payload/web` 的插件都显式声明了 `ui`。
  - WebXUI `build.json` 的 `build.command` 可由 `prepare_build` 临时改写（现有 QuickJS 预构建配方就是这样做的）；`BuildGuard` 在发布结束后恢复原文件并删除临时脚本。预构建配方 `PREBUILT_BUILD_SH` 当前无条件复制 `WEBXUI_PREBUILT_WEB` 到 `package/payload/web`。

## 决策

1. **manifest 只在“有页面且非 headless”时声明 ui**
   - 在 `standard_project.rs` 增加项目 UI 判定：存在至少一个 `webxui/pages/*.svelte` 页面，且 `.workbench/project.json` 的 `headless` 不为 true。
   - `prepare_build` 写入发布快照 manifest 时，只有上述判定为真且存在 `webxui/index.html` 或 `package/payload/web/index.html` 时才保留/写入 `ui`；否则从发布快照 manifest 移除 `ui`。
   - 脚手架创建 manifest 时使用同一判定：简单项目（默认首页存在）保留 `ui`；新建复杂项目（初始无页面）不写 `ui`。
   - `BuildGuard` 仍恢复工作区原 manifest：发布构建只改提交快照中的临时 manifest，不持久化改写项目源文件。
2. **无页面项目的发布包不携带 payload/web**
   - 宿主打包器会在 manifest 缺少 `ui` 时根据 `payload/web/` 自动补 `ui:{"type":"web"}`；因此无页面/headless 项目的发布构建必须在打包前移除 `package/payload/web`。
   - `prepare_build` 对无 UI 项目把临时 `build.command` 包进一个生成的临时 wrapper：先原样执行原构建命令（支持任意字符串参数的 `{name}`/`{version}`/`{platform}` 占位符），成功后在 `template.build` 调用宿主 `plugin bundle` 之前 `rm -rf package/payload/web`。
   - QuickJS 预构建配方通过 `build.env["*"].WEBXUI_NO_WEB_UI=1` 标记无 UI 项目：`PREBUILT_BUILD_SH` 在无 UI 时跳过复制预构建 web，并清掉旧 `package/payload/web`。
   - 有页面/非 headless 项目的构建配方与 `PREBUILT_BUILD_SH` 行为保持不变；wrapper 脚本、`WEBXUI_NO_WEB_UI` 和注入的 build.json 修改都由 `BuildGuard` 在构建成功/失败后恢复/删除。
3. **zword 项目本身清理**
   - zword 的 `package/manifest.json` 去掉 `ui`（提交 `2f6444b`）；README 说明无页面发布不声明 `ui`、spk 不携带 Web 壳（提交 `87cb110`）。
   - 使用更新后的 WebXUI 重新发布：0.1.2 仅去掉源 ui 但被宿主自动补回，**不作为最终版本**；0.1.3 由新构建移除 `payload/web` 后发布，spk manifest 无 `ui`。
4. **验证**
   - Rust 定向/全量：简单项目脚手架 manifest 仍有 `ui`；复杂项目脚手架无 `ui`；无页面/headless 的 `prepare_build` 移除临时 manifest 的 `ui` 且 guard 后恢复原文件；有页面非 headless 项目恢复 `ui`；headless 即使有页面也不写 `ui`。
   - 无 UI 构建 wrapper：执行原命令后删除 `package/payload/web`，guard 恢复 build.json 并删除临时脚本；预构建配方对无 UI 项目设置 `WEBXUI_NO_WEB_UI` 且脚本分支跳过 web 拷贝。
   - 更新 runbook 与本 ADR 验证结果；重建安装 WebXUI；真实 zword 重新发布为 0.1.3，spk manifest 无 `ui`、tar 内无 `payload/web/`、`plugin verify` 通过、catalog index 更新、`pending=null`。

## 取舍与边界

- 本轮不删除 `webxui/` 前端工程与本地构建链；无页面项目本地直接 `sh build.sh`（尤其自定义脚本）仍可能产出 `package/payload/web`。发布路径由 `prepare_build` 的临时 wrapper 在 bundle 前移除；QuickJS 标准构建路径直接跳过 web 拷贝。
- 只对无页面或 headless 项目移除 `payload/web` 与 manifest `ui`；有页面项目（简单项目、有页面复杂项目）保持 Web UI 与 `ui.entry: index.html`。
- 依赖宿主 `plugin bundle` 的自动补 ui 行为做防护，而不修改宿主 plugin-manager；后续若宿主改为尊重显式无 ui，仍兼容（包内没有 web）。
- 用户即使在无页面/headless 的源 manifest 手写了 `ui`，发布快照也会移除；`BuildGuard` 只恢复工作区文件，不回写源 manifest。`zword` 源 manifest 与 README 已同步。

## 验证结果（2026-12-31）

- Rust 定向：`standard_project` **20 passed**（新增 `prepare_build_sets_manifest_ui_only_for_pageful_non_headless_projects`、`prepare_build_wraps_no_ui_build_and_removes_web_payload`、`prebuilt_frontend_recipe_skips_web_for_no_ui_projects`；简单项目仍保留 `ui`、旧模板升级与已有用例全通过）。
- Rust 全量：`cargo test --offline --manifest-path plugins/webxui/Cargo.toml -- --test-threads=1` **243 passed**（134.33 s）。
- 分支构建（验证用）：`plugin-tools build --dir plugins/webxui --platform x86_64-pc-windows-msvc` 产出 `webxui-0.3.211-x86_64-pc-windows-msvc.spk` **14,293,504 B**、SHA-256 `aba7c9f1...935d62c4`；替换安装并启动 PID **1348**，安装二进制与分支 `out/webxui.exe` SHA-256 一致（`047166cf...22f3a0fc`）。
- 真实发布：zword HEAD `87cb110`；待发布 `pending-1798656999217`，发布任务 `bg-1798657121999-1` 完成，版本 **0.1.3**。新 spk **69,312,512 B**、SHA-256 `09cac570...163e240a`，`plugin verify` `ok:true`、files 12、签名 valid；解包 `manifest.json` 中 `ui` 键不存在（keys 只含 capabilities/config/configCheck/configSchema/dependencies/desc/exec/files/id/minSvcd/name/platform/protocol/schema/version），tar 中 `payload/web/` 条目数 **0**。catalog index 为 zword 0.1.3（size 69,312,512），发布列表 `total=4, pending=null, latest=0.1.3`。
- 合并后 main 重建：同一源码在 main 路径重建产出 spk **14,274,560 B**、SHA-256 `dada9a77...8377c37f`；替换安装并启动后 PID **9416**，安装二进制与 main `out/webxui.exe` SHA-256 一致（`b879c463...b9b65021`）；zword 发布列表保持 `latest=0.1.3, pending=null`。
- 说明：中间版本 0.1.2 仅移除了源 manifest 的 `ui`，被宿主自动补回 `ui:{"type":"web"}`；最终版本 0.1.3 才是无 `ui`、无 `payload/web` 的产物。
