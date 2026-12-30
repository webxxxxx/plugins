# ADR-0162：QuickJS 前端构建与 SPK 打包契约下沉 plugin-tools

- 状态：Accepted（2026-12-31）
- 相关：ADR-0075（标准 spk 工程）、ADR-0151（QuickJS 前端发布）、ADR-0158（无页面发布）、ADR-0161（headless 本地构建）

## 背景与当前事实

- 用户确认方向：把 WebXUI 中的 QuickJS 原样移到 `plugin-tools` crate，WebXUI 也依赖该 crate；`template` core 继续依赖 `plugin-tools`，让 CI/发布链可以用 QuickJS 构建 SPK 的前端与后端，不再依赖 Node/pnpm。
- 现状（2026-12-31）：
  - `tools/cli` 的包名是 `plugin-tools`，已有 `src/lib.rs` + `src/main.rs`；`plugins/template/Cargo.toml` 已通过 path 依赖 `plugin-tools`，并调用 `plugin_tools::build_project`/`scaffold`/`vendor_sdk` 等。
  - QuickJS 生产构建只在 WebXUI：`plugins/webxui/src/frontend_build.rs`（rquickjs 0.15、32 MiB 线程栈、8 MiB QuickJS 栈、512 MiB 内存、120 s 超时、源码收集与输出校验）和 `plugins/webxui/assets/production-compiler.js`（1,044,924 B）、`production-runtime.js`（139,714 B）；`plugins/webxui/Cargo.toml` 直接依赖 `rquickjs`。
  - WebXUI 发布时先在 `publish_app` 里调用 `frontend_build::build_frontend`，再用 `standard_project::apply_prebuilt_frontend_recipe` 临时改写 `build.json`，最后才调用 `template.build`；`template.build` 与 `plugin-tools` CLI 自身的 `build_project`/`pack_plugin` 只执行原来的 `build.json`。因此 template core、plugin-tools CLI 和 CI 要无 Node 构建页面工程时没有 QuickJS 能力（或需上层 WebXUI 参与）。
  - 标准构建脚本文案、`has_standard_build_script`、`project_exposes_web_ui`、预构建 wrapper 和 `WEBXUI_PREBUILT_WEB` 逻辑当前在 `plugins/webxui/src/standard_project.rs`；它们实际上是打包契约，不只是 WebXUI 插件 UI。
  - QuickJS 资产是 WebXUI 前端 `scripts/build-production-frontend.mjs` 的产物；资产 provenance 目前记在 WebXUI assets 目录，实际运行在 Rust。
  - `template` core 的构建平台清单为七个：`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf`、`x86_64-apple-darwin`、`aarch64-apple-darwin`；WebXUI 自己的清单目前六个、没有 armv7（另票处理）。
  - `rquickjs-sys 0.15.0` 对无 64 位原子操作的 armhf 目标已有 `-latomic` 分支；仓库 `tools/cross-env.sh` 与 Docker 构建也提供 armv7 musl 交叉工具链和环境变量。实际七平台编译仍需验证。
- 约束：
  - QuickJS 只覆盖现有生产编译器支持的源码子集（项目内相对模块、Svelte/TS/CSS/JSON、静态 eager `import.meta.glob` 等）；第三方 npm import/Vite 专有特性继续回退 Node 或报错。
  - SPK 后端仍必须走 cargo 与宿主 `plugin bundle`；QuickJS 只替换前端 pnpm/Vite。
  - `template.build`/`plugin-tools` CLI 不接受签名私钥；签名仍由 store/发布层负责。
  - WebXUI 发布前仍需保留自己的 `prepare_build`：重写发布数据库路径、manifest/ui、工具链 env、无页面 wrapper 等，这些都是 WebXUI 项目语义，不属于通用构建器。

## 决策

1. **QuickJS 前端构建只保留一份实现**
   - 把 `frontend_build.rs` 与两个生产编译器资产、provenance 从 `plugins/webxui` 移到 `tools/cli`（plugin-tools crate）。资产仍原样保留，不重写编译逻辑或复制第二份 JS。
   - `plugin-tools` 公开 `frontend_build` 模块与 `FrontendBuild`/`FrontendBuildError`/`build_frontend`，增加 `rquickjs = 0.15` 依赖。
   - WebXUI 改为依赖 `plugin-tools`，删除自己的 `rquickjs` 依赖、`frontend_build.rs` 和 QuickJS 资产；WebXUI 本身不再直接链接 QuickJS。
2. **标准构建脚本与预构建契约归 plugin-tools**
   - 把 `BUILD_SH_LEGACY`、当前 `BUILD_SH`、`PREBUILT_BUILD_SH`、`normalized_build_script`、`is_legacy_standard_build_script`、`has_standard_build_script`、`project_exposes_web_ui` 移到 plugin-tools（WebXUI 仅引用常量/函数）；`ensure_scaffold` 仍由 WebXUI 负责写文件与升级旧脚本。
   - 现有 WebXUI 的 `apply_prebuilt_frontend_recipe` 语义（临时替换 build.json command、设置 `WEBXUI_PREBUILT_WEB`/`WEBXUI_NO_WEB_UI`、退出时恢复）只保留一份，供插件内部构建使用；其它构建器复用同一语义。
3. **plugin-tools 提供可组合的前端模式与构建入口**
   - 新增 `FrontendMode`（`auto` / `quickjs` / `vite`）和 `BuildRequest.frontend`；`BuiltPackage` 增加实际 `frontend` 结果（`quickjs` / `vite`）。
   - `plugin-tools` 新增一个在构建单元循环前运行的准备步骤（`prepare`）：返回保持到构建结束的 guard 和实际模式。
     - `auto`：标准构建脚本且无 Web UI（headless/无页面）时不运行 QuickJS，改用无 Web 的预构建 wrapper，只跑 cargo；标准脚本且有页面时先用 QuickJS；QuickJS 失败且 PATH 有 pnpm 时回退原 `build.json`（Vite），否则返回明确错误。
     - `quickjs`：只允许标准脚本；前端编译失败不静默回退；无页面时同样走无 Web wrapper；非标准自定义脚本直接报错。
     - `vite`：直接执行原 `build.json`，不做任何预构建改写。
     - 非标准自定义脚本在 `auto` 下保持原 `build.json` 路径（交给项目自己的 Node/Vite 或自定义流程）。
   - guard 必须保证成功/失败/提前返回都恢复原 `build.json`、删除临时预构建脚本和临时前端目录；临时前端输出放在系统临时目录，构建时 `WEBXUI_PREBUILT_WEB` 指向它。
   - `build_project` 与 CLI `pack_plugin` 都调用同一准备步骤后再逐单元调用原有 build/pack 流程；`template.core` 的 `build` 增加可选 `frontend` 参数（默认 `auto`），透传到 `BuildRequest`，返回 `/packages[]/frontend` 与实际模式。
4. **WebXUI 发布委托 template.core，不再自己预构建**
   - `publish_app` 不再调用本地 `frontend_build`，不再调用本地 `apply_prebuilt_frontend_recipe`；删除 `has_standard_build_script` 驱动的本地前端选择。`prepare_build` 仍执行数据库路径/元数据/工具链 env/无页面 wrapper 语义。
   - 发布调用 `template.build` 时增加 `frontend` 参数（沿用现有 `auto|quickjs|vite`），并从 template 返回的实际 `frontend` 写回发布结果；模板响应缺少该字段时给出明确版本不匹配错误（要求同步升级 template core）。
   - WebXUI 依赖 `plugin-tools` 使用标准构建脚本常量、标准脚本迁移/检测与已有 `project_exposes_web_ui` 语义；WebXUI README 的 QuickJS 资产说明改为 plugin-tools 路径。
5. **七平台**
   - `plugin-tools` 与 `template.core` 继续声明原七平台，QuickJS 依赖须能在这七个目标编译；本次把七平台 QuickJS 编译（含 `armv7-unknown-linux-musleabihf`）纳入验证，不改变 WebXUI 的平台清单（WebXUI 自身七平台另立 ADR/票）。
   - 验证需覆盖 plugin-tools CLI、template core、WebXUI 的构建/测试，并记录 armv7 的交叉工具链实际结果；若某个平台无法编译，不能悄悄从清单删除，必须记录未解决原因。

## 取舍与边界

- 不把 QuickJS 重新实现成 Rust 编译器，不更换 Svelte 版本，不修改生产编译器 TC39 支持范围。
- 不把 WebXUI 的数据库路径重写、manifest 生成、项目脚手架搬进 plugin-tools；这些仍由 WebXUI 负责。
- 不改变 `plugin bundle`、签名、store 发布和 catalog 逻辑；不新增发布服务。
- 现有自定义 `build.sh` 的 `plugin-tools build`/template build 仍按原脚本执行；只有标准生成脚本且项目有/无 Web UI 时由 QuickJS 路径接管前端。
- 版本协调：WebXUI 不再自带 QuickJS 兜底，因此发布链必须使用支持 `frontend` 的新 template core；本仓库同时更新 `plugins/template` 源码与 `tools/cli`，并在验证中重新安装 template core 后再验证真实发布/构建。旧 template core 不保证 QuickJS 路径，旧 WebXUI 继续保留自己的预构建逻辑不受影响。

## 验证方式

- `plugin-tools`：迁移后的 frontend_build 测试、标准脚本迁移/检测测试、带标准脚本的 QuickJS auto/quickjs/vite 行为、自定义脚本回退、headless/no-page 无 Node 路径、guard 恢复、CLI/template build 的假宿主端到端。
- `template` core：`cargo test`，构建不带 Node 的标准/无页面工程，确认返回 `frontend` 与实际产物；真实安装 template core 后用 `/api/v1/call` 或真实发布验证。
- WebXUI：全量 Rust 测试（记录主分支基线中两个全量并行时序用例）、构建安装、真实 `publish_workspace`/`template.build`（至少一个临时标准页面项目和一个临时 headless 项目，目标平台按环境可用者）；无 pnpm/Node 的 PATH 下验证标准页面项目能由 QuickJS 完成前端+cargo+SPK。
- 七平台：使用仓库 CI 矩阵/交叉工具链检查 `tools/cli`、`plugins/template` 的七个目标；记录 armv7 与 musl/macOS/Windows 的实际编译结果或未通过原因；不修改 WebXUI 平台清单（留给后续票）。
- 文档：ADR/runbook/README、资产 provenance、issue 状态；合入 main 并推送 origin。

## 实施与验证结果（2026-12-31）

### 代码落点

- `tools/cli/src/frontend_build.rs` 与 `tools/cli/assets/production-compiler.js`、`production-runtime.js`、`FRONTEND_PROVENANCE.md` 从 WebXUI `git mv` 原样迁入；`tools/cli/Cargo.toml` 增加 `rquickjs = { version = "0.15", features = ["loader"] }`，crate 公开 `frontend_build`、`frontend_pack`、`webxui_build` 与 `prepare_frontend`/`FrontendMode`/`PreparedFrontend`。
- `tools/cli/src/webxui_build.rs` 承接标准 `build.sh`（当前 v2 与 legacy）、`PREBUILT_BUILD_SH`、`normalized_build_script`、`has_standard_build_script`、`has_svelte_pages`、`project_exposes_web_ui`。
- `tools/cli/src/frontend_pack.rs` 新增 `FrontendMode` 与 `prepare_frontend`；`build_project` 和 CLI `pack_plugin` 都在构建单元循环前调用同一准备步骤，`PreparedFrontend` 守卫保持到构建结束。实际模式写入 `BuiltPackage.frontend`，template 响应及 `/packages[]` 都返回该值。
- `plugins/webxui` 删除 `src/frontend_build.rs`、QuickJS 资产与 `rquickjs` 直接依赖，Cargo.toml 改为 path 依赖 `plugin-tools`；`standard_project.rs` 只引用 plugin-tools 的 `STANDARD_BUILD_SH`、`is_legacy_standard_build_script`、`project_exposes_web_ui`，保留 WebXUI 自身的 `prepare_build`（数据库路径重写、manifest/ui、工具链 env、无页面 wrapper）与 `BuildGuard`。
- `plugins/webxui/src/main.rs` 的 `publish_app` 不再本地执行 QuickJS/注入预构建 recipe，改为把 `frontend` 传给 `template.build` 并读取响应里的实际 `frontend`；缺字段时明确报“请升级 template core”。`plugins/template` 的 `build` 参数/输入 schema/响应增加 `frontend`（默认 `auto`）。
- 文档同步：根 README、`plugins/template/README.md`、`plugins/webxui/README.md`、资产 provenance、template manifest schema、runbook §126。

### 行为结果

- `auto`：非标准 `build.sh` 保持原 `build.json` 流程并报告 `vite`；标准脚本且有 Web UI 时先跑 QuickJS，失败且进程 PATH 或 `build.json` env PATH 中能找到 pnpm 时回退原脚本（Vite），找不到 pnpm 则报错；标准脚本且 headless/无页面时写 `WEBXUI_NO_WEB_UI=1` wrapper，不执行 QuickJS、只跑 cargo，实际模式仍报告 `quickjs`（表示标准预构建路径，实际无前端编译）。
- `quickjs`：只接受标准生成脚本，失败不回退；`vite`：不进行任何预构建改写。守卫在成功、失败和提前返回时恢复原 `build.json`、删除临时脚本与 QuickJS 临时目录。
- 单元测试覆盖：模式解析、注入/恢复、headless 不跑 QuickJS、legacy 标准脚本识别、非标准脚本、QuickJS 失败时 pnpm 回退与禁止回退、无 pnpm 报错、recipe env PATH 中 pnpm 探测。

### 七平台与 armv7 绑定

- 实测发现：`rquickjs-sys 0.15.0` 只带 `armv7-unknown-linux-gnueabihf.rs`/`armv7-unknown-linux-gnueabi.rs`，**没有** `armv7-unknown-linux-musleabihf.rs`；直接编译失败并提示使用 `bindgen` 特性。`tools/cli/Cargo.toml` 因此仅在 `cfg(all(target_os = "linux", target_arch = "arm", target_env = "musl"))` 下额外启用 `rquickjs` 的 `bindgen` 特性，其余六个目标继续用上游预生成绑定、不需要 libclang；三个 Cargo.lock 已同步记录 bindgen/clang-sys。
- `.github/workflows/release.yml` 的 Linux 构建依赖增加 `libclang-dev`，使发布矩阵里的 armv7 插件（template，以及后续 armv7 WebXUI）在 Linux runner 上能生成绑定。
- 本机 Windows x86_64-pc-windows-msvc（rustc 1.99.1）：plugin-tools 全量测试与 release 构建通过；template core 0.1.8 与 WebXUI 0.3.211 真实构建安装通过。
- WSL Debian（x86_64 Linux，rustc 1.98.1，`tools/cross-env.sh` 提供的 musl 交叉工具链）：
  - `cargo check --locked --target <目标>` 对 `tools/cli/Cargo.toml` 与 `plugins/template/Cargo.toml` 的 `x86_64-unknown-linux-gnu`、`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf` **8 项全部通过**。
  - `cargo build --locked --release --target <目标> --manifest-path plugins/template/Cargo.toml` 的四个 Linux 目标全部真实链接成功：x86_64 gnu ELF64 PIE（动态链接）、x86_64 musl static-pie、aarch64 musl 静态 ELF、armv7 musl 32 位 ARM EABI5 静态 ELF（2,501,524 B）。armv7 使用 bindgen 生成绑定后编译/链接通过，`rquickjs-sys` 的 `-latomic` 分支在链接阶段生效。
- macOS `x86_64-apple-darwin`/`aarch64-apple-darwin`：本机 Windows 没有 Xcode SDK，无法在本地实编；upstream `rquickjs-sys 0.15.0` 自带这两个目标的预生成绑定，且本次没有在 macOS 启用 bindgen。仓库现有 `release.yml` 的 `macos-15` runner 会构建 plugin-tools universal 与 template 的 macOS 插件，仍需发布 CI 首次实跑确认；本轮不把 macOS 记作本机已验证。

### 验证数据（本任务工作树）

- `cargo test --manifest-path tools/cli/Cargo.toml`：lib **34**、bin **0**、build 集成 **36**、template 集成 **13**、doc **0**，合计 **83 passed / 0 failed**；其中 `quickjs_frontend_builds_a_standard_project_into_the_spk_stage` 通过（真实标准工程 + 真实 cargo + 假宿主，默认 `auto`，断言 SPK stage 内 `app.js` 含 `__WEBXUI_PRODUCTION_RUNTIME__`、`build.json` 恢复、无临时残留），`quickjs_headless_standard_project_builds_without_frontend_or_pnpm` 通过（同一受限 PATH 下真实 cargo 构建，断言无 `payload/web`、产物存在、recipe 恢复）；两个集成测试的构建 PATH 只包含 cargo 与必需的 shell/coreutils 命令（Unix 用临时 shim 目录），不含 pnpm/Node。
- `cargo test --manifest-path plugins/template/Cargo.toml`：单元 **11** + core 集成 **6** = **17 passed / 0 failed**；`build_with_plugin_tools_quickjs_produces_a_standard_webxui_package` 通过（真实模板 core 子进程 + 真实 cargo，断言 `frontend:"quickjs"`、`app.js` 运行时标记、`build.json` 恢复），`build_with_plugin_tools_quickjs_headless_produces_no_web_payload` 通过（`auto` 下无 `payload/web`、cargo 产物存在、recipe 恢复）。
- WebXUI：`cargo test --manifest-path plugins/webxui/Cargo.toml -- --skip dev_run_wakes_on_ticket_completion_before_fallback_interval --skip dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat` 为 **242 passed / 0 failed / 2 filtered**；两个被跳过的基线时序用例单独运行各 **1 passed**。`standard_project` 定向 **18 passed**；`template_frontend_reads_actual_mode_or_asks_for_newer_core` 覆盖 template 响应缺 `frontend` 时的版本错误，`ensure_scaffold_upgrades_legacy_standard_script_and_keeps_custom_ones` 恢复旧标准脚本升级与自定义脚本保留的回归覆盖。一次全量运行中 `refine_sessions::tests::saves_lists_filters_and_reads` 因 `createdAt`/`updatedAt` 跨毫秒断言偶发失败（`refine_sessions.rs` 本轮未改），单跑 3 次通过，重跑全量 242 passed；另 `plugin-tools`/`template` 的 QuickJS 集成测试在 WSL Linux 主机同样通过。
- 工作树构建安装：
  - template core 0.1.8：SPK **3,115,008 B**，sha256 `d34811cf47666da46d273083b4ac835a2210bb5d41d1355eeb732cb6250bbec2`；安装二进制 hash `b775ebc444632aa25b9854d02e956142020f49c36fc18e0da18d9c5d23e5cfc4`，与 `plugins/template/out/template.exe` 一致。
  - WebXUI 0.3.211：SPK **12,842,496 B**，sha256 `5d03c6b2bd54fba1effb646734609f0c8911d028c9c59162b76896d856d85bf5`；安装二进制 hash `38a8565c66fc6a19f016f953d178237e9faa380f468416217c85a72d84292d4e`，与 `plugins/webxui/out/webxui.exe` 一致；安装后运行 PID **11348**。
- 合并后 main（`015be2a`）重建：template core 0.1.8 SPK **3,116,032 B**，sha256 `460d344c3e5bbe05ab5e3fbe88535783d12fa06a82b71e1f1349771dbae1f2f5`；安装二进制 hash `cb918576298c848c1ed50e2549d991a36eb326ca3a30e6779ed780ab97cbbcce`，与 main 的 `plugins/template/out/template.exe` 一致。WebXUI 0.3.211 SPK **12,823,552 B**，sha256 `08c1b35f84ab32df9dfcd8c4b6dcedb9b1b00ad3ec4a6c63632c80ac1b26e5bb`；安装二进制 hash `8c0ce9ceca18574471d422e577fdb0f19353944d606a1652b00df0600bc17384`，与 main 的 `plugins/webxui/out/webxui.exe` 一致；安装后运行 PID **17932**。main 构建的 template core 再次对临时页面与 headless 工程执行 `template.build` 成功（`frontend:"quickjs"`，SPK 分别为 378,368 B / 230,400 B，hash 与上面一致，无残留）。
- 真实 host `template.build`（更新并安装后的 template core 0.1.8，`/api/v1/call`，`frontend:"auto"`，无 pnpm/Node 的构建 env PATH）：
  - 临时标准页面工程 `quickjs-host-project`：HTTP 200、`frontend:"quickjs"`；SPK **378,368 B**、sha256 `e9d53c00300cd894af844a9057744e3faf2378bc2f27721bb24c0d3a118568ea`；hook 日志只出现 `.webxui-prebuilt-build-*.sh` → cargo → `plugin bundle`，无 pnpm/Vite/Node 调用；`build.json` 恢复、无 `.webxui-*` 残留、`package/payload/web` 4 个文件。
  - 临时 headless 工程 `quickjs-headless-project`（`headless:true`、无页面）：HTTP 200、`frontend:"quickjs"`；SPK **230,400 B**、sha256 `6e1b0ef19932007fae1f93401d799f4e52025fcc1a80ae2f460853e783730e6e`；同样只跑 wrapper → cargo → bundle，`package/payload/web` 不存在、`build.json` 恢复且无残留。
- 新 plugin-tools release 二进制（sha256 `0ee36278720c1aada0a148381c8e535f0278822dae9a58cf714b62c2ed929652`）`--help` 含 `--frontend`；对临时页面工程执行 `plugin-tools build --frontend quickjs` 退出 0，SPK 378,368 B、sha256 `e9d53c00300cd894af844a9057744e3faf2378bc2f27721bb24c0d3a118568ea`，`build.json` 恢复、无临时文件残留。
- WebXUI 的 `publish_app`/`publish_workspace` 端到端走宿主 store 发布未在本机执行（会写入本地发布目录/catalog）；WebXUI 侧主要保证是把 `frontend` 传给 template 并把响应的实际模式写回，真实 `template.build` 已验证该契约，WebXUI 本身已重装启动。

### 未解决与边界

- macOS 两个目标的本地编译未执行，等待发布 CI 的 macOS runner 首次验证；这是本轮唯一的七平台本机验证缺口。
- 仍保留既有边界：QuickJS 编译器只支持现有子集，第三方 npm import/Vite 专有特性走 Vite 回退或报错；cargo/交叉编译工具链仍必须存在；`frontend:"auto"` 对自定义 `build.sh` 不提供 Node 兜底，按原脚本执行并在缺少工具时由原脚本报错。
- WebXUI 发布链依赖支持 `frontend` 的 template core；旧 template core 0.1.7 会在发布时报“请升级 template core”，本仓库同时升级 template 源码与本机安装。
- `plugin-tools dev` 复用 `pack_plugin`，因此标准 WebXUI 工程的 dev 构建也使用同一前端准备逻辑；`template.build` 一次显式列出多个 `platform` 时按平台分别调用 `build_project`，每个平台各自准备一次 QuickJS（守卫覆盖单次调用的全部构建单元），没有跨平台共享预构建产物；这是已知的重复编译成本。
