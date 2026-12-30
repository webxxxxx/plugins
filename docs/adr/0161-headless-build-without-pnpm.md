# ADR-0161：无页面/headless 项目本地构建跳过 pnpm 前端步骤

- 状态：Accepted（2026-12-31）
- 相关：ADR-0075（标准 spk 工程）、ADR-0151（无 Node 前端打包评估）、ADR-0158（无页面发布移除 ui 与 payload/web）

## 背景与当前事实

- 用户报告 zword CI 执行 `sh build.sh zword 0.1.1 aarch64-unknown-linux-gnu` 失败，stderr：
  `WebXUI frontend build requires pnpm (Node.js); install Node/pnpm before building`，`plugin-tools: sh exited 1`。
- 代码事实（2026-12-31）：
  - `plugins/zword/build.sh` 在参数解析后立即 `command -v pnpm`，缺失即退出；随后执行 `pnpm install` 与 `pnpm run build`，把 `webxui/dist` 复制到 `package/payload/web`，再 cargo 构建并调用 `scripts/prepare_payload.py`。
  - zword 是 `headless:true`、`kind:"complex"` 的无页面应用：`plugins/zword/.workbench/project.json` 的 `headless` 为 true，`plugins/zword/webxui/pages/` 为空，`package/manifest.json` 没有 `ui` 键；当前工作区版本已是 0.1.1。
  - `plugins/webxui/src/standard_project.rs` 的 `BUILD_SH` 同样无条件依赖 pnpm/Vite；脚手架只在 `build.sh` 缺失时写入它。另一个 `PREBUILT_BUILD_SH` 已支持 `WEBXUI_NO_WEB_UI=1` 时跳过前端，但只在发布时的预构建前端路径使用，不覆盖项目直接执行 `build.sh` 或 CI。
  - `has_standard_build_script` 通过完整文本比较 `build.sh` 与 `BUILD_SH`，用来决定是否可走 QuickJS 预构建发布；修改生成脚本必须同时保留旧标准脚本识别，否则已有标准项目的无 Node 发布路径会回退到 Vite。
  - ADR-0158 已保证无页面项目发布包不带 `payload/web`、manifest 不声明 `ui`，但明确保留了“本地 build.sh 仍按标准工程构建前端产物”的边界；本次 CI 失败正是这个边界。
- 安全约束：无页面项目即使存在残留页面文件或构建目录，也不应把 Web 壳写进 `package/payload/web`；`WEBXUI_NO_WEB_UI=1` 也必须能强制跳过前端步骤。

## 决策

1. **zword 的 build.sh 先判定是否需要 Web 前端**
   - 在检查 pnpm 之前计算是否需要前端：`WEBXUI_NO_WEB_UI=1`、`.workbench/project.json` 的 `"headless": true`、或 `webxui/pages/*.svelte` 一个都没有时，判定为无 Web UI。
   - 无 Web UI 时打印一条说明（Node/pnpm 不需要），执行 `rm -rf package/payload/web` 后直接进入 cargo 构建；有页面且非 headless 时保持原有 pnpm/Vite 流程不变。
   - 仍保留 cargo、Python 与预编译 payload 步骤；本 ADR 只去掉前端 Node/pnpm 依赖，不替代交叉编译工具链。
2. **WebXUI 脚手架生成同样的条件逻辑**
   - `BUILD_SH` 改为同一判定：`WEBXUI_NO_WEB_UI=1`、项目 headless、或没有 `webxui/pages/*.svelte` 时跳过 pnpm/Vite 并移除 `package/payload/web`；有页面项目继续构建。
   - 保留旧版生成文本为兼容常量；`has_standard_build_script` 同时接受旧版和新版，旧项目的 QuickJS 预构建发布不回退。
   - `ensure_scaffold` 对仍是旧版标准文本的 `build.sh` 自动升级到新版；用户自定义脚本不覆盖。新项目直接写新版。
   - 生成的 README 与 zword README 同步说明“无页面/headless 本地构建不要求 Node/pnpm，有页面项目仍需要”；不改变标准 Svelte 页面构建链。
3. **测试与范围**
   - WebXUI：脚手架生成脚本包含 headless/无页面跳过逻辑；`has_standard_build_script` 识别新旧标准脚本并拒绝自定义脚本；旧标准脚本升级、用户自定义脚本保留。
   - zword/脚本：`sh -n` 检查；在去掉 pnpm 的 PATH 下用临时 harness 验证无页面/headless 分支不调用 pnpm，并能继续到后续 cargo/payload 步骤；有页面分支仍保留 pnpm 前置。
   - 范围外：不改宿主 plugin-manager、不改 agent、不新建两套发布系统；aarch64 交叉工具链和上层 CI workflow 不在本次改动内。

## 验证方式

- WebXUI `cargo test` 相关 standard_project 测试和全量 Rust 测试（记录主分支基线已有的两个全量并行时序用例）。
- `sh -n plugins/zword/build.sh`；临时去掉 pnpm 的 harness 跑 zword `build.sh` 前端判定与后续步骤；必要时在 Windows 实际构建 zword spk 验证 headless 路径。
- WebXUI 分支构建安装、核对 main 安装产物；文档回写 ADR/runbook 验证结果，issue 关闭并推送 main。

## 验证结果（2026-12-31，功能分支）

- `standard_project` 测试 **20 passed**：新脚手架包含 `WEBXUI_NO_WEB_UI`/headless/无页面跳过逻辑；旧版 `BUILD_SH_LEGACY` 仍被 `has_standard_build_script` 识别；`ensure_scaffold` 将旧标准脚本升级为新版并保留自定义 `build.sh`；生成 README 说明 headless/无页面跳过前端。
- zword：`sh -n plugins/zword/build.sh` 通过。临时 harness 在 PATH 中移除 pnpm 后：
  - 有 `.workbench/project.json` 且 `headless:true`、无页面：退出 0，生成 `out/zword`，不生成 `package/payload/web`，继续调用 stub Python 的 `prepare_payload.py --platform aarch64-unknown-linux-gnu`；
  - 无 `.workbench` 且无页面：退出 0，不生成 Web payload；
  - 有页面且 `headless:true`：退出 0，不生成 Web payload；
  - 有页面且非 headless、无 pnpm：按原提示退出 1；设置 `WEBXUI_NO_WEB_UI=1` 后跳过并退出 0。
- 真实 Windows 构建：`PYTHON=python ZWORD_PREBUILD_DOMAIN=http://spk.webx.xin sh build.sh zword 0.1.1 x86_64-pc-windows-msvc` 退出 0；`out/zword.exe` 存在，`package/payload/web` 不存在，引擎 `zword-mcp.exe` 与 `package/payload/prebuild.json` 写入成功。本机 `python3` 是 WindowsApps 别名，显式 `PYTHON=python` 使用真实 Python；该环境差异不影响 CI 的真实 python3。
- WebXUI 全量 Rust 测试 **245 passed / 0 failed**（沿用主分支基线：两个全量并行时序用例跳过；本轮未改这两个用例）；分支构建 spk **14,333,440 B**、sha256 `b1054ede...0319936a`，替换安装并启动 PID **16840**，安装二进制与分支 `out/webxui.exe` 一致（`d3e07e41...93f2ccf4`）。
- 合并后 main 重建：spk **14,313,984 B**、sha256 `afb13196...6ea0b95a`；替换安装并启动后 PID **9700**，安装二进制与 main `out/webxui.exe` 一致（`7e576041...2e7f6746`）。
- 未解决/边界：aarch64 交叉工具链和上层 CI workflow 未在本机重跑；在真实 CI 中仍需可用的 cargo 与该平台工具链。
