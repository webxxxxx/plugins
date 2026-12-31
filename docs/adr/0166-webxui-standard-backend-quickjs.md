# ADR-0166：WebXUI 标准后端共享 QuickJS 前端预构建（Node 依赖保留 Vite 回退）

- 状态：Accepted（2026-12-31）
- 相关：ADR-0151（前端发布去 Node 评估）、ADR-0162（QuickJS 构建下沉 plugin-tools）、ADR-0165（WebXUI 前后端模板独立选择）
- 关联代码：`tools/cli/src/{build.rs,webxui_build.rs,frontend_pack.rs}`、`templates/webxui/backends/*/project/build.sh`、`templates/webxui/frontends/svelte/project/webxui/build-frontend.sh`

## 背景与目标

- 用户要求：C/PowerShell 页面项目也应支持用 plugin-tools 构建前端；有 Node 依赖的页面仍要能通过 Vite/pnpm 构建。
- 当前只有 Rust 标准 `build.sh` 被 plugin-tools 识别为 QuickJS 可预构建：标准脚本被替换成 `PREBUILT_BUILD_SH`，其末尾固定执行 cargo；C/PowerShell 的 `build.sh` 是自定义脚本，`frontend:auto` 只能走项目 `build.sh` → `webxui/build-frontend.sh` → pnpm/Vite。
- 因此有页面 C/PowerShell 项目在 plugin-tools / template core 构建时仍依赖 Node；headless/无页面项目（`WEBXUI_NO_WEB_UI=1`）早已跳过前端。

## 当前事实（2026-12-31）

- `templates/webxui/backends/{rust,c,powershell}/project/build.sh` 都识别 `WEBXUI_NO_WEB_UI=1`、检查无页面/headless，并在有页面时调用 `webxui/build-frontend.sh`（pnpm/Vite）。三者都不修改 `package/manifest.json` 的 `ui`。
- `tools/cli/src/frontend_pack.rs` 通过 `has_standard_build_script` 判断 QuickJS 资格；`PREBUILT_BUILD_SH` 写死 cargo 构建与 `out/<name>.exe` 复制，只能服务 Rust。
- `templates/webxui/frontends/svelte/project/webxui/build-frontend.sh` 只有 pnpm/Vite 路径。
- QuickJS 生产编译器只支持本地相对模块、生成器支持的 Svelte/TS 写法与内置 Svelte runtime；第三方 npm import、动态 import、非 eager glob、二进制资源等会报错。Rust 路径在 `frontend:auto` 下失败且环境有 pnpm 时回退 Vite；`frontend:quickjs` 禁止回退。

## 决策

1. **标准后端脚本集合从模板生成**：`tools/cli/build.rs` 收集 `templates/webxui/backends/*/project/build.sh` 的规范化内容到生成文件；`webxui_build` 用该集合识别当前标准脚本，旧 Rust 标准脚本仍按 legacy 常量识别。当前标准 3 个后端（Rust、C、PowerShell）与旧 #249 项目都直接适配，不改项目 `build.sh`。
2. **当前标准脚本用通用预构建 wrapper**：QuickJS 预构建成功（或有页面项目无前置页面时）后，plugin-tools 把 `build.json` 的临时命令替换为通用 `PREBUILT_BUILD_SH`：
   - 把 `WEBXUI_NO_WEB_UI=1` 传给 `sh build.sh <name> <version> <platform>`，跳过项目自己的前端步骤，保留后端原来的编译/复制逻辑；
   - 结束前把 QuickJS 产出的前端目录复制到 `package/payload/web`；无页面/headless 则确保该目录被删除。
   - 旧 Rust legacy 脚本继续使用原 cargo 专用 wrapper，不改变其升级路径。
3. **前端路径选择**：
   - `frontend:auto`：当前/旧标准脚本先 try QuickJS；失败且环境有 pnpm 时回退项目 `build.sh` 的 Vite/pnpm 路径；无 pnpm 时报错。C/PowerShell 也适用。
   - `frontend:quickjs`：只走 QuickJS，禁止回退。
   - `frontend:vite`：保持原项目 `build.sh`（需 Node/pnpm）。
   - 自定义 `build.sh` 不匹配标准脚本，`auto` 保持 Vite，`quickjs` 报错。
4. **Node 依赖语义**：QuickJS 仍不支持任意 npm 依赖；这类页面通过 Vite 回退或显式 `frontend:vite` 使用 Node/pnpm 构建。无页面/headless 项目不运行 QuickJS、不调用前端 helper；有页面且 QuickJS 可编译的项目在 plugin-tools/template.build 路径不需要 Node。直接执行项目 `sh build.sh` 仍走 pnpm helper。

## 取舍与边界

- 不改 `templates/webxui` 的 build.sh/frontend helper：避免已有项目脚本与识别集合失配；代价是 QuickJS 包装执行 `build.sh` 的 no-web 分支时会打印一条“headless/no-page”提示（功能不受影响）。
- 通用 wrapper 依赖标准 `build.sh` 接受三个位置参数并调用 `out/` 产物；这是现有三个官方后端模板的共同契约。自定义脚本不在承诺范围。
- Node/pnpm 回退仍只在环境确实提供 pnpm 时发生；QuickJS 失败不会静默产出半成品。
- 不把 Shell 接入标准 WebXUI 后端；不把任意前端框架或 QuickJS 扩展为 npm 包运行时。

## 验证方式

- plugin-tools 单元测试：`build_script_kind` 识别 Rust/C/PowerShell 标准脚本与 legacy；`frontend_pack` 对 C/PowerShell QuickJS 计划、wrapper 选择、回退/禁止回退与恢复 `build.json`。
- 集成测试：用 `apply_webxui_project` 生成 C/PowerShell 标准项目，在无 pnpm/Node 的构建 PATH 下经 `plugin-tools build --frontend quickjs` 或 `auto` 成功；无 Node 依赖失败时回退 Vite 路径。
- template core / 真实宿主：C/PowerShell 页面项目发布时返回 `frontend:"quickjs"`；headless 仍 `quickjs` 且无 web payload；第三方 Node 依赖项目仍可通过 Vite 回退/显式 vite 构建。
- 文档同步：ADR-0165 的旧边界加注由本 ADR 扩展；WebXUI/template README、runbook 更新；不改版本号。

## 实施与验证结果（2026-12-31，#251）

- `tools/cli/build.rs` 生成 `webxui_standard_build_scripts.json`，收集 `templates/webxui/backends/*/project/build.sh`；`webxui_build` 新增 `BuildScriptKind::{Current,Legacy,Custom}`，当前标准脚本按嵌入集合识别，legacy Rust 常量继续识别，自定义脚本不匹配。
- `frontend_pack` 引入通用 `PREBUILT_BUILD_SH`：传 `WEBXUI_NO_WEB_UI=1` 给 `sh build.sh <name> <version> <platform>` 跳过前端 helper、保留后端构建，结束后拷入 `WEBXUI_PREBUILT_WEB`（无页面则删除 web payload）；旧 Rust cargo 专用 wrapper 保留为 `PREBUILT_LEGACY_BUILD_SH`。模板 `build.sh` 与前端 helper 未改，已存在的 #249 标准项目继续可识别。
- 自动化测试（Windows，分支）：plugin-tools **45 lib + 37 integration + 13 template = 95 passed**（C 集成测试为 Unix-only，未在当前 Windows 运行；PowerShell 集成测试在无 pnpm 的构建 PATH 下通过）；template core **17 passed**（11+6）；WebXUI **255 passed / 0 failed / 2 filtered**（两个时序用例单跑各 1 passed）；UI **56 passed**；`sdk-stdio-test.py` **7 项**通过。新增单测覆盖三后端识别、C/PowerShell headless、QuickJS 失败时返回 Vite 回退/禁止回退、显式 `vite` 保持原 `build.json`、legacy wrapper 选择。
- 分支重建安装：plugin-tools release sha256 `cc3ea0cd…79c2d71c`；template core 0.1.8 SPK **3,236,864 B**、sha256 `9497e152…0542b701`；WebXUI 0.3.211 SPK **13,074,944 B**、sha256 `6e4fc35c…77a92214`；安装二进制 `8ab4d45d…860ad8f8` / `ab2047c6…1c91382c` 与分支 `out` 一致，WebXUI PID **2260**。
- 真实宿主：创建的 Svelte+C 与 Svelte+PowerShell complex 页面项目各经一次 `publish_workspace`（隔离临时 local catalog）均 `ok=true`、`frontend:"quickjs"`、version `0.1.0`、约 2 s；有页面产物为 `package/payload/web/assets/{app.css,app.js,svelte-runtime.js}`，`app.js` 含 `__WEBXUI_PRODUCTION_RUNTIME__`（非 Vite hashed index 文件）。两个签名 SPK 分别 **318,976 B / 264,192 B**，`plugin verify` ok、files 5/7、signature valid、trusted、warnings 0；临时项目登记、catalog 与 `.scratch/quickjs-backends` 已清理。
- 边界复核：第三方 npm 依赖仍需 Vite/pnpm 回退（`frontend:auto` 失败且 pnpm 可用时；或显式 `frontend:vite`），QuickJS 不执行 npm 包；直接执行 `sh build.sh` 仍走 pnpm helper；各后端实际编译工具链（Rust cargo、C 编译器）和 PowerShell 运行时不因本功能消失。本次未做真实第三方 npm 依赖发布验证，回退决策由单测覆盖且 Vite 路径未改。
- 未改动：不改模板 `build.sh`/前端 helper、不接入 Shell、不改 WebXUI/template core 的发布接口与 API 参数。
- 合并后 main（`0e25790`）重建：plugin-tools release sha256 `fab2b790…f1c65dea`；template core 0.1.8 SPK **3,239,424 B**、sha256 `9fa7efbe…dcd7b6a3`；WebXUI 0.3.211 SPK **13,056,512 B**、sha256 `2d1f3b83…af2a0222`；安装二进制 `b34a25a2…8d959fce` / `c7dfea66…023d21c4` 分别与 main `out/template.exe` / `out/webxui.exe` 一致，WebXUI PID **4728**，宿主 `wb_project_templates` 仍返回两轴目录。
