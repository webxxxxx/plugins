# ADR-0165：WebXUI 前后端模板独立选择，后端运行时归各语言 SDK

- 状态：Accepted（2026-12-31）
- 相关：ADR-0075（标准 spk 工程）、ADR-0078（postInstall 迁移）、ADR-0087（`webxui-app-runtime` crate）、ADR-0088（SDK git 依赖）、ADR-0153（headless 提示词）、ADR-0158（无页面 manifest 无 ui）、ADR-0161（headless 构建不依赖 pnpm）、ADR-0162（QuickJS 构建契约下沉 plugin-tools）
- 关联代码：`templates/webxui/`、`tools/cli/`、`plugins/webxui/`、`sdk/{rust,c,powershell}/`
- 后续扩展：ADR-0166 将 QuickJS 前端预构建扩展到所有标准 WebXUI 后端（C/PowerShell 与 Rust 共用，Node/第三方 npm 依赖走 Vite 回退）；本 ADR 中“只有 Rust 标准脚本走 QuickJS、非 Rust 页面工程走 Vite”的边界以 ADR-0166 为准。

## 背景与目标

- 用户要求：WebXUI“创建项目”里前端与后端分别可选，默认 **Svelte + Rust**；新增模板后无需改 WebXUI 代码即可出现在对应下拉里。
- 用户确认：本票除拆分前端/后端两个维度外，同时接入多个后端：**Rust、C、PowerShell**；Shell 暂不作为标准 WebXUI 后端（POSIX sh 无 JSON 解析器，后续确定外部依赖策略后再接）。
- 用户确认：`webxui-app-runtime` 由各语言 SDK 提供，合并到各 SDK 体系内，不再在模板侧单独维护一份运行时。
- headless 项目创建时过滤前端文件与前端提示词；前端/后端相关提示词随各自模板走。

## 当前事实（2026-12-31，main `13f2cb5`）

- 仓库根 `templates/{rust,c,shell,powershell,script,app}` 是 `plugin-tools` 的通用插件模板，不是 WebXUI 标准工程模板。`tools/cli/src/lib.rs` 的 `LANGUAGES` 固定为六个；`plugins/template/src/main.rs` 的 `templates` 能力把 `templates/` 下所有顶层目录都当语言列出。
- WebXUI 标准工程当前硬编码在 `plugins/webxui/src/standard_project.rs`：Rust 后端（`cargo` + `svcd-plugin` + `webxui-app-runtime`）、`webxui/` Vite + Svelte 5 前端、`build.sh` 通过 pnpm 构建前端；`create_project` 在建项目时调用 `ensure_scaffold_for_kind` 与 `install_builtin_components`，没有前/后端模板字段。
- `plugins/webxui/package/prompts/` 当前放 11 个阶段提示词，`workbench/prompts.rs` 只按阶段名 + headless 选择；`dev.rs::dev_prompt` 固定使用 `dev-ticket`。提示词正文写死 Rust 后端和 Svelte 前端。
- `webxui-app-runtime` 目前只在 Rust：`sdk/rust/webxui-app-runtime` crate 实现 `ping`、`state`（JSON Pointer `load/save/delete/get/set/patch`）和 `bootstrap`（后台通过 `Peer` 调 `turso.migrate`）。`sdk/rust` 的 `svcd-plugin::Peer` 依赖宿主注入的 `SVCD_PLUGIN_TOKEN` 并通过插件 stdio 协议发 `svcd.call`。
- C / Shell / PowerShell 的 SDK 只有协议壳：`sdk/c/svcd_plugin.h`、`sdk/shell/svcd-plugin.sh`、`sdk/powershell/SvcdPlugin.ps1`。它们没有 JSON 状态运行时，且都会在启动时清掉 `SVCD_PLUGIN_TOKEN`、没有 `Peer` 调用；C/Shell README 明确说明平坦 JSON 扫描器不足以解析复杂 JSON。`bootstrap` 需要以 `svcd.call` 发 `turso.migrate`，因此非 Rust 后端需要补 Peer 队列与 token 处理。
- `tools/cli/src/webxui_build.rs` 的 `STANDARD_BUILD_SH` 只识别 Rust 标准构建脚本：frontend（pnpm/Vite）→ cargo；`tools/cli/src/frontend_pack.rs::prepare_frontend` 只在 `has_standard_build_script` 为真时使用 QuickJS 预构建；`PREBUILT_BUILD_SH` 末尾固定执行 cargo。C/Shell/PowerShell 使用自定义构建脚本时 `frontend:auto` 走原 `build.json`（Vite/自定义流程）。
- 用户新增/修改模板要求两个独立维度：前端模板和模板各自拥有工程文件与提示词片段；`templates/webxui` 不能作为语言出现在 template core 的模板列表中。

## 决策

### 1. 两个独立模板维度与目录布局

`templates/webxui/` 下拆成三组：

```text
templates/webxui/
  common/prompts/*.md              # 10 个公共阶段提示词（5 阶段 × 正常/headless）
  frontends/<id>/
    frontend.json
    project/                       # 前端工程文件（默认 webxui/ 目录）
    prompts/guidelines.md
    prompts/prototype.md
  backends/<id>/
    backend.json
    project/                       # 后端/根工程文件、构建脚本、manifest
    prompts/guidelines.md
```

- 前端模板 `frontend.json` 字段：`schema`、`id`、`label`、`description`、`default`、`frontend`、`editor`（默认 `svelte`）、`builtin_components`、`frontend_root`（默认 `webxui`）、`default_page`、`entry_page`。
- 后端模板 `backend.json` 字段：`schema`、`id`、`label`、`description`、`default`、`language`（`rust` / `c` / `powershell`）、`runtime`（如 `webxui-app-runtime`）、`bootstrap`、`vendor`（可选，`[{source, target}]`，从仓库 SDK 文件嵌入并写入项目；C/PowerShell 用它携带 SDK 协议壳与 runtime 头/模块）。
- 每个维度各自恰有一个 `default: true`；前端默认 `svelte`，后端默认 `rust`。
- 新增前端/后端模板只需增加目录（满足 1 个默认 + 必需提示词/工程文件 + 元数据校验），重建 plugin-tools 后由 WebXUI 自动列出；新增某类模板不需要改另一类模板的代码或文件。
- `templates/webxui/` 不是语言：`plugins/template` 的 `templates` 能力只列 `LANGUAGES` 中的六个；`plugin-tools template --lang` 不受影响。

### 2. plugin-tools 嵌入、组合与 API

- `tools/cli/build.rs` 扫描 `templates/webxui/{common,frontends,backends}`，把元数据、工程文件、提示词与 `vendor.source` 指向的 SDK 文件嵌入生成的 JSON；`templates/webxui` 变化触发重建。
- 新增公共模块（`plugin-tools::webxui_template`，实现命名以代码为准）提供：
  - `webxui_frontends()` / `webxui_frontend(id)` / `default_webxui_frontend()`；
  - `webxui_backends()` / `webxui_backend(id)` / `default_webxui_backend()`；
  - `webxui_common_prompt(name)`、`webxui_frontend_prompt(id, name)`、`webxui_backend_prompt(id, name)`；
  - `apply_webxui_project(root, frontend_id, backend_id, context)`：依次应用前端模板（headless 跳过）、后端模板与 vendor 文件，写入项目标记；
  - 读取项目标记（`.webxui/template.json`，`{schema:1, frontend, backend}`）。
- 应用规则：
  - 不覆盖已存在文件（vendor 文件也按缺失补齐；SDK 更新通过重建模板后再补），前端模板受 `include_default_page` / `default_page` 控制，复杂项目不写默认首页且入口页为空；
  - `headless: true` 不应用前端模板、不写 `frontend_root/**` 与 `package/payload/web/**`，并从后端模板的 `package/manifest.json` 移除 `ui`；
  - 占位符：`__APP_ID__`、`__APP_NAME__`、`__APP_VERSION__`、`__APP_DESC__`、`__ENTRY_PAGE__`；JSON 内容按 JSON 字符串片段转义，其它文件按原文替换；
  - 目标项目已有 marker 且 frontend/backend 不一致时报错，不混用两套模板。
- 元数据/模板校验在运行时（以及构建脚本的必需文件检查）返回明确错误：缺失模板目录、重复 id、多个/没有 default、缺必需提示词、非法相对路径、frontend_root/default_page 不存在等。

### 3. 后端运行时归各 SDK

统一契约（与 Rust `webxui-app-runtime` 对齐）：能力 `ping`、`state`、`bootstrap`。

- **Rust**：保留 `sdk/rust/webxui-app-runtime` crate（同一 Rust SDK 目录下的子 crate，保留 ADR-0087 的 `svcd-plugin` 通用性）；后端模板的 `Cargo.toml` 用 git 依赖引用现有 crate。
- **C**：在 `sdk/c/` 新增 `webxui_app_runtime.h`（SDK 自带），提供 ping、完整 state（`load/save/delete/get/set/patch`，JSON Pointer + merge patch，文件在 `<data_dir>/state/state.json`）和 bootstrap；C SDK 增加保留在内存中的 peer token 与 fire-and-forget `svcd.call` 队列助手（不把 token 暴露给 handler/子进程），bootstrap 排队调用 `turso.migrate` 后立即返回 `queued`。C 后端模板的 `src/main.c` 薄入口和 `build.sh` 使用该 SDK 头文件；`vendor` 把 `svcd_plugin.h`、`webxui_app_runtime.h` 写入项目 `src/`。
- **PowerShell**：在 `sdk/powershell/` 新增 `WebXuiAppRuntime.ps1`（ping、完整 state、bootstrap），SDK 在脚本作用域保留 token 并提供排队 `svcd.call` 助手，主循环忽略宿主回的 response frame；bootstrap 排队 `turso.migrate` 后立即返回。后端模板的脚本、构建脚本和 `vendor`（`SvcdPlugin.ps1`、`WebXuiAppRuntime.ps1`）使用它。
- **Shell**：本票不接标准 WebXUI 后端；保留通用 `templates/shell` 与 shell SDK 不动，后续另票确定 JSON/外部依赖策略。
- state 语义必须与 Rust runtime 一致：无文件/非法文件读作 null、`save` 写 `<data_dir>/state/state.json`、失败返回 `persisted:false`、`delete` 删除文件、指针路径以 `/` 开头、JSON Pointer 转义与数组扩展/对象创建规则、merge patch（null 删除键）。
- bootstrap 的 postInstall 语义：宿主在安装 hook 内不同步处理插件发出的 `svcd.call`，因此 runtime 只负责排队请求并立即返回 `{"queued":true}`，迁移由宿主恢复调度后执行；token 仅在插件进程内存中，handler 的环境变量/子进程看不到。

### 4. WebXUI 项目模型、创建、能力与 UI

- `Project` 记录、`.workbench/project.json`、`wb_project_get/list` 增加 `frontend` 与 `backend` 字段；旧项目（无标记/无字段）默认 `frontend: "svelte"`、`backend: "rust"`。兼容旧字段不存在的情况。
- 新只读能力 `wb_project_templates` 返回：
  - `frontends` 列表、`backends` 列表（各自包含 id/label/description/default 及模板元数据）；
  - `defaults: {frontend, backend}`。
- `wb_project_create` 接收可选 `frontend`、`backend`（省略/空串取各自默认；未知 id 报错并列出可用项；类型错误报错）。显式传入与已登记工作区不一致的 frontend/backend 时报错。
- 创建流程：
  1. 解析并校验 frontend/backend；
  2. 建 workspace、`.workbench`/`.scratch` 等；
  3. 调 `plugin-tools::apply_webxui_project` 写前/后端工程文件与 marker（headless 跳过前端）；
  4. 写 `.workbench/project.json`；复杂项目写 `webxui/current.json` 仅在前端 `editor == "svelte"` 且非 headless 时；
  5. 仅前端 `builtin_components` 且非 headless 时安装 Svelte 内置组件库；
  6. 登记 `frontend`/`backend`。
- 前端/后端拆分的 WebXUI 接缝：
  - `project_templates` 模块解析/校验两个维度、读 marker、读取前端/后端模板元数据；
  - `standard_project` 的 headless/entry-page/manifest `ui`/组件库行为只由**前端模板**元数据（`editor`、`builtin_components`）与项目 headless 决定；
  - Cargo/`svcd-plugin`/`webxui-app-runtime` 迁移、`ensure_bootstrap_backend` 等 Rust 专属逻辑只由**后端模板** `language == "rust"` 触发；C/PowerShell 后端不做 Cargo 迁移；
  - 数据表 migration 的 postInstall 只要求后端 `bootstrap` 元数据为真（本票三种后端均为 true），给所有支持的后端写 bootstrap hook；
  - `prepare_build` 必须保护 headless：不补前端、不写 entry-page、不安装组件；build toolchain PATH 对需要 pnpm 的 C/PowerShell 后端也注入。
- 两个创建入口都拆成两个下拉：
  - `projects/app.js::newProject()` 调 `wb_project_templates`，加 frontend/backend select，默认取 `defaults`；
  - `workbench.html` 加两个 select，`workbench.js` 启动时填充，`workbench-model.mjs::projectCreateArgs` 透传 `frontend`/`backend`（为空不传，保持旧调用兼容）。
- `frontend`/`backend` 模板变化后必须通过重建 WebXUI/plugin-tools 生效（编译期嵌入，不做运行时热加载）。

### 5. 构建与发布契约

- 前端模板拥有前端构建细节：`frontends/svelte/project/webxui/build-frontend.sh` 负责 pnpm install/build 并写入 `package/payload/web`。`build.sh`（Rust 标准脚本）与 C/PowerShell 后端的 `build.sh` 在页面工程中调用该 helper；headless/无页面时跳过前端分支、删除 `package/payload/web`，不要求 Node/pnpm。
- 更新 `tools/cli/src/webxui_build.rs::STANDARD_BUILD_SH`：Rust 后端只保留 headless/无页面判定与调用 `webxui/build-frontend.sh`、再 cargo build；旧 `STANDARD_BUILD_SH_LEGACY` 继续被识别并升级，升级路径会由前端模板补齐 helper。
- C/PowerShell 后端的 `build.json` 调用各自 `build.sh`：先按与 Rust 相同的 headless/无页面规则决定是否调用 `webxui/build-frontend.sh`，再编译 C（`$CC`/gcc，输出 `out/<name>`，Windows 允许 `.exe`）或复制 PowerShell 入口（`out/<name>.ps1`）。C/该脚本不是 Rust 标准的 `build.sh`，所以 `frontend:auto` 走 Vite helper（需要 Node/pnpm）；不承诺非 Rust 后端使用 QuickJS 无 Node 构建。Rust 后端仍走 QuickJS 预构建路径。
- C/PowerShell 后端 `.plugin.json`/manifest：
  - C：`language: c`、protocol 1、exec `payload/bin/<appId>`（无扩展名，Windows 由插件工具处理 `.exe`），build artifact `out/<name>`；
  - PowerShell：`language: powershell`、protocol 1、`platforms/unix.json`（`pwsh`）与 `platforms/windows.json`（`powershell`）提供 exec/interpreter，build artifact `out/<name>.ps1`；manifest 基础文件放 capabilities/ui；
  - 三者 manifest 都声明 `ping`/`state`/`bootstrap`，前端模板/后端模板的 UI 约定保持兼容。
- WebXUI 的 `ensure_scaffold`/`prepare_build`/导出/导入/编辑器组件安装都按 frontend/backends 元数据与 headless 门禁；旧项目无 marker 按 svelte + rust 补齐，旧 `build.sh`/entry-page/Rust 后端升级回归保持。
- `.wxui` 项目归档保留 `.webxui/template.json`（含 frontend/backend），导入时按 marker 选模板创建；源码 ZIP 保留 marker 与后端 SDK 文件。

### 6. 提示词：公共流程 + 前端/后端片段

- 公共阶段提示词放 `templates/webxui/common/prompts/`，共 10 个（5 阶段 × 正常/headless），不再写死具体前端/后端；非 headless 公共提示词包含 `{{frontend_guidelines}}` 与 `{{backend_guidelines}}`，headless 只包含 `{{backend_guidelines}}`。
- `frontends/svelte/prompts/guidelines.md` 提供 Svelte 前端/页面/编辑器/工具规则；`frontends/svelte/prompts/prototype.md` 提供完整原型阶段提示词。
- `backends/{rust,c,powershell}/prompts/guidelines.md` 提供各自后端目录、运行时（state 支持的操作）、构建/测试与发布规则。
- `prompts.rs` 解析：阶段名 + headless（`prototype` 在 headless 下拒绝）；`prototype` 取前端模板的 prototype prompt；其余取公共 prompt，按 marker 注入前端/后端 fragments，再替换 `{{变量}}`，任何未替换变量/缺失模板报错。
- `wb_prompt_render` 与 `dev.rs::dev_prompt` 用项目的 frontend/backend/headless；无 `project_id` 的渲染回退默认 svelte + rust、非 headless。
- headless 提示词禁止要求页面/`webxui/`/前端构建；非 headless 的 Svelte 片段保留 PageCodec/data-wx-id 约束与现有编辑器/浏览器预览规则。
- `Workbench` 直接探测随包 `workbench-flows`（不依赖 prompts 目录）；`package/prompts/` 不存在。

### 7. 范围边界

- 本票不把 Shell 作为标准 WebXUI 后端，不改 shell SDK 的 JSON/Peer 边界；不将 `templates/shell` 接进 WebXUI 下拉。
- 本票不实现任意前端框架的构建/预览；前端只有 Svelte，`editor == "svelte"` 的编辑器/组件库/entry-page 行为保留给该模板；其他前端模板必须自带工程文件与构建 helper。
- 非 Rust 后端（C/PowerShell）页面工程构建使用前端 helper 的 pnpm/Vite；只有 Rust 标准构建脚本继续享受 plugin-tools 的 QuickJS 无 Node 预构建。需要无 Node 的 C/PowerShell 构建应作为后续构建契约扩展。
- 不改变宿主 `plugin-manager` 协议、签名、发布 catalog；不将运行时搬进 WebXUI 插件或模板侧重复实现。
- SDK 通用协议壳的现有安全边界保持：token 只存进程内存、不进入 handler 环境变量/子进程；C/PowerShell 新增的是 bootstrap 所需的排队 `svcd.call`，不是通用同步 Peer API。

## 取舍

- 拆成 frontend/backend 两套目录与两套提示词片段：新增前端/后端互不影响，但模板文件与提示词被拆成更多小块，需要公共/片段之间的 marker 约定和校验。
- 把 runtime 放入 C/PowerShell SDK：后端模板保持薄入口、共用 runtime 语义；代价是 C 需要新增 JSON 解析/序列化与文件操作实现，PowerShell 需要补 token/Peer 队列，SDK 体积与测试面扩大。
- C/Shell/PowerShell 的通用模板仍保留各自用途；标准 WebXUI 后端模板独立于 `templates/c` 等语言模板，避免把 WebXUI 约束强加给普通插件。
- 先不接 Shell：保持 SDK 的 POSIX sh 无 JSON 边界，避免引入隐式 Python/jq 依赖；后续若接，需要独立 ADR 说明依赖策略与跨平台限制。
- C/PowerShell 页面工程走 Vite helper（需要 Node/pnpm），Rust 保留 QuickJS 无 Node；如果后续要把 QuickJS 扩展到非 Rust 后端，需要扩展 `webxui_build`/`frontend_pack` 的脚本契约。

## 验证方式

- SDK：
  - Rust runtime 既有单测保持；
  - C runtime 编译（gcc/clang）并通过子进程协议夹具测试 ping、state `save/load/get/set/patch/delete`、非法指针、bootstrap 排队 frame 与 token 不泄露；C SDK `svcd_serve` 忽略 response frame；
  - PowerShell runtime 在 pwsh/powershell 可用的环境跑同类协议测试；验证 token 仅在脚本作用域、bootstrap 发送 `svcd.call`、主循环忽略 reply；
  - 运行 `tools/sdk-stdio-test.py` 回归现有 C/PowerShell/shell 协议壳测试。
- plugin-tools：
  - 目录加载/校验（默认 svelte/rust、C/PS 后端、必需公共/片段提示词、vendor 源存在、缺项/重复报错）；
  - 组合应用：svelte+rust / svelte+c / svelte+powershell 文件齐全、SDK vendor 写入、headless 无前端及 `ui`、复杂项目无默认页且 entry 为空、已有文件不覆盖、marker 冲突；
  - C/PowerShell 后端构建脚本/QuickJS fallback 与 `plugin-tools template --lang rust` 不产生 webxui；template core 模板列表仍六个语言。
- WebXUI：
  - `wb_project_templates` 两个列表与默认值；`wb_project_create` 默认/显式 frontend/backend、未知报错、marker/项目字段；
  - 三后端创建（Svelte+Rust/C/PowerShell）落盘文件与 manifest；headless 三后端无前端/no ui/prepare_build 不补回/无组件；
  - 提示词组合（公共 + Svelte 片段 + 各后端片段），headless 不含前端片段；`prototype` 拒绝；旧项目默认 svelte+rust 与旧 scaffold/build.sh/entry-page 升级；
  - manifest 能力列表、UI `projectCreateArgs` 两个字段。
- 实际宿主：
  - 重新构建并安装 WebXUI/template core；调用 `wb_project_templates` 检查两个下拉数据；
  - 实际创建 Svelte+Rust、Svelte+C、Svelte+PowerShell 与各自 headless 项目；检查 marker、工程文件、vendor、manifest、提示词；
  - 用 `template.build` 构建 Rust（QuickJS）、C、PowerShell 的临时项目（环境允许时），确认 SPK/无页面行为；记录需要 Node/pnpm 或编译器的环境前提；
  - 合并 main、推送 origin、关闭 issue，清理临时文件/worktree。

## 实施与验证结果（2026-12-31）

- 模板真源落地在 `templates/webxui/{common,frontends,backends}`：10 个公共阶段提示词；`frontends/svelte`（`frontend.json`、`project/webxui/**`、`build-frontend.sh`、`guidelines.md`、`prototype.md`）；`backends/{rust,c,powershell}`（`backend.json`、`project/**`、`guidelines.md`，C/PowerShell 通过 `vendor` 携带 SDK 文件）。`plugins/template` 仍只列六个语言，`tools/cli/src/lib.rs` 的 `LANGUAGES` 未加入 `webxui`。
- `tools/cli/build.rs` 编译期嵌入模板与 vendor SDK；`plugin-tools::webxui_template` 提供前端/后端目录、公共/片段提示词、`webxui_compose_prompt`、marker 读取与 `apply_webxui_project`；`STANDARD_BUILD_SH` 改为调用前端 helper，旧版继续识别升级。
- WebXUI：`Project`、`.workbench/project.json`、`wb_project_get` 使用 `frontend`/`backend`；`wb_project_templates` 返回 `frontends`/`backends`/`defaults`；`wb_project_create` 校验并应用两轴；headless 不写前端、`package/manifest.json` 无 `ui`；提示词按项目组合；UI 两处创建入口拆为两个下拉；`.wxui` 导出/导入保留 marker 两轴。
- C/PowerShell SDK 新增 runtime（`sdk/c/webxui_app_runtime.h`、`sdk/powershell/WebXuiAppRuntime.ps1`），协议壳补 token 内存保存、fire-and-forget `svcd.call`、response frame 忽略；C/PowerShell 后端模板为薄入口并 vendor 这些文件。Shell 未接入 WebXUI 后端。
- 自动化测试（Windows 本机，`--locked`）：
  - `plugin-tools`：lib **41**、build **36**、template **13**，合计 **90 passed**（lib 中含 `webxui_template` 6 项）。
  - `template`：单元 **11**、core **6**，合计 **17 passed**。
  - WebXUI 全量：**252 passed / 0 failed / 2 filtered**；两个被过滤的后台时序用例分别单跑各 **1 passed**（全量结果已包含 `standard_project` 19 项与 `prompt_tests`）。
  - `node scripts/workbench-ui-test.mjs`：**55 tests passed**；`node --check` 对 `projects/app.js`、`workbench.js` 通过。
  - `python tools/sdk-stdio-test.py`：shell、pwsh、powershell、C 协议壳，C webxui runtime，pwsh/powershell webxui runtime 全部通过（7 项输出）。
- 真实宿主（分支 `feat/webxui-template-select`，本机 Windows）：
  - 重建 plugin-tools release、template core 0.1.8 SPK（**3,229,696 B**，sha256 `22fffce9…20ad6135`）与 WebXUI 0.3.211 SPK（**13,035,008 B**，sha256 `240999a0…5df3653f`），替换安装；template core 安装二进制 sha256 `91b00373…0399b289` 与 `out/template.exe` 一致，WebXUI 安装二进制 sha256 `2d4d3f60…67c8e218` 与 `out/webxui.exe` 一致，WebXUI PID **11220**。
  - `wb_project_templates` 实际返回 `frontends=[svelte]`、`backends=[c,powershell,rust]`、`defaults={frontend:"svelte",backend:"rust"}`。
  - 通过 `wb_project_create` 创建 6 个临时 complex 项目（Rust/C/PowerShell × 有页面/headless；有页面场景放入默认首页）：marker 与 `.workbench/project.json` 两轴正确，C/PowerShell vendor 文件存在且无 Cargo，headless 无 `webxui/`、无 `ui`；`wb_prompt_render` 实际渲染 `spec-complete`：每个后端注入对应后端指南，正常项目注入前端指南，headless 不含前端指南，headless `prototype` 被拒绝。
  - 6 个项目各调用 `publish_workspace`（target 为隔离的临时 local catalog）：全部任务 `completed` 且 `ok=true`。Rust 实际前端模式为 `quickjs`，C/PowerShell 为 `vite`；有页面项目产出 `package/payload/web/index.html`，headless 无 web payload。产物 `out/verify-<case>.exe|.ps1` 生成，发布后 build.json 恢复（C 保留项目显式配置的 env）。catalog `index.json` 的 `ui` 与有页面/headless 一致。
  - `plugin verify --json` 对 6 个签名 SPK：全部 `ok=true`、`signature.state=valid`、`trusted=true`、warnings 0；文件数分别为 Rust page 5 / C page 4 / PowerShell page 6、Rust headless 1 / C headless 1 / PowerShell headless 3。解包检查 SPK manifest：Rust protocol 3，C/PowerShell protocol 1；有页面带 `ui:{type:web,entry:index.html}`，headless 无 `ui`；PowerShell exec 为 `payload/bin/<id>.ps1`，包含 `payload/lib/{SvcdPlugin,WebXuiAppRuntime}.ps1`。
  - 对 SPK 解包后的 C/PowerShell 4 个真实产物做 stdio 冒烟：`ping`、`state save/load/get(/nested/n)`、`bootstrap` 全部返回预期 JSON（5 个响应 + 1 个带 `turso.migrate` 的 `svcd.call`），状态文件落 `<plugin_dir>/data/state/state.json`。
- 合并后 main（`776728c`）重建：template core 0.1.8 SPK **3,232,256 B**（sha256 `33b10c78…c1337098`）、WebXUI 0.3.211 SPK **13,019,648 B**（sha256 `4018c94f…3b7c4b17`）；安装二进制 sha256 `cd6144da…2dd496f0` / `949e4203…b277f1dc` 分别与 main `out/template.exe` / `out/webxui.exe` 一致，WebXUI PID **6692**，宿主 `wb_project_templates` 仍返回两轴目录与默认项。
- 环境前提与边界：
  - 宿主服务进程 PATH 未包含 gcc 时，C 项目真实发布最初报 `template.build: sh exited 127`；在测试项目 `build.json` 的 `build.env["*"]` 配置本机 `PATH=D:\\soft\\mingw64\\bin` 与 `CC=D:\\soft\\mingw64\\bin\\gcc.exe` 后成功。该配置属于项目的构建 env，`prepare_build` 保留它；普通用户需在宿主进程 PATH 或项目 `build.json` 提供 C 编译器。
  - 有页面 C/PowerShell 的真实发布需要 Node/pnpm（`prepare_build` 已自动合并发现到的 node/pnpm 与 cargo 目录）；Rust 走 QuickJS 无 Node。未把 Shell 接入标准后端，未实现任意非 Svelte 前端。
- 验证清理：6 个临时项目登记逐个调用 `wb_project_delete` 删除；临时 workspaces、catalog、解包目录与脚本在提交前清理。

### 审查修复（2026-12-31，#250）

- `.wxui`：导出内容增加 `headless`；导入 headless 归档时创建 complex headless 项目（默认工作区在用户目录 `.webxui/projects/`），按项目两轴走模板且不写入前端；不带该字段的旧归档仍按 simple 项目导入；UI 导入后按项目类型选择 simple/complex 视图。补 headless 往返与有页面兼容测试。
- 源码 ZIP：非 Cargo staging 改用 `ensure_scaffold_for_templates(..., project.kind, frontend, backend, project.headless)`，按项目真实类型/headless 补脚手架，不再把 headless 当非 headless；生成的源码说明改为按所选前端/后端/headless 描述环境、构建和目录（C 不要求 Node、headless 不写 `webxui/`，也不再声称存在 `sdk/rust/`）。补三后端 headless 源码 ZIP 测试与 usage 断言。
- C/PowerShell merge-patch：按 RFC 7396 与 Rust 对齐；patch 为对象时无论 base 是否对象都先归一为 `{}` 再递归，null 成员删除键（含旧状态缺失/非对象和嵌套对象）；PowerShell 同时去掉 patch 必须是对象的额外限制，允许非对象 patch 与 Rust/C 一致。补空状态/非对象状态/patch 与 null 删除测试。
- 模板校验：`frontend_root` 必须匹配嵌入工程的某个目录前缀，缺失报错；补校验测试。
- 构建与换行：`STANDARD_BUILD_SH` 改为从 Rust 后端模板的 `build.sh` 在编译期嵌入，避免模板与识别常量漂移；build.rs 嵌入文本统一 CRLF→LF，并给 `templates/webxui/**` 设置 LF 属性，防止 Windows 检出把 Svelte/TS 模板转成 CRLF 后与生成文件/常量失配。
- 文档与边界：GLOSSARY 与 WebXUI README 同步多后端、无 Tailwind、headless；AGENTS 明确 `tools/cross-env.sh` 只约束仓库插件自身的构建脚本，模板生成给用户项目的脚本自包含、通过 `CC`/`build.json` 提供交叉编译器。
- 验证（修复分支，Windows）：
  - plugin-tools **42 + 36 + 13 = 91 passed**；template **17 passed**（11+6）；WebXUI **255 passed / 0 failed / 2 filtered**（两个时序用例单跑各 **1 passed**）；UI **56 passed**；`sdk-stdio-test.py` 7 项通过。
  - 重建分支插件：plugin-tools release sha256 `3d803479…f1965ee0`；template core 0.1.8 SPK **3,229,696 B**、sha256 `6b7776be…daae5368`；WebXUI 0.3.211 SPK **13,074,432 B**、sha256 `7b3fd281…45bba757`；安装二进制 `1750b8f9…edd5bb01` / `b805b970…cfd8e961` 与分支 `out` 一致，WebXUI PID **3408**。
  - 真实宿主创建 headless C complex 项目，`wb_project_export` 返回 `content.headless=true` 且文件只有后端/marker（无 `webxui/*`）；`export_source_zip` 的 blob 12 个文件，无 `webxui/`/`.workbench/`，说明文档无 Node/pnpm、含 C 编译器与 `src/main.c`；临时项目已删除。
- 合并后 main（`4d9ace0`）重建：plugin-tools release sha256 `44c6479e…c35418a5`；template core 0.1.8 SPK **3,232,256 B**、sha256 `3f55a01e…d8171c0b`；WebXUI 0.3.211 SPK **13,056,000 B**、sha256 `0df43f3c…93d69845`；安装二进制 `a2806484…5b23285a` / `c5471c58…30386d1f` 分别与 main `out/template.exe` / `out/webxui.exe` 一致，WebXUI PID **12420**，宿主 `wb_project_templates` 仍返回 `frontends=[svelte]`、`backends=[c,powershell,rust]` 与默认 `svelte`/`rust`。
- 未改动项：审查中属于基线判断建议的 build.rs 与运行时校验重复、Svelte 脚手架常量与模板重复、裸字符串/转发包装，本次未做结构性重构，保留为后续可选项。
