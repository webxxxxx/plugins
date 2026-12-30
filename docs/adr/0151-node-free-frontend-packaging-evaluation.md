# ADR-0151：前端发布打包去 Node 化评估（QuickJS 优先，headless 浏览器兜底）

- 状态：Accepted / Implemented（2026-12-31；评估稿后已按计划实施）
- 日期：2026-12-30
- 相关：WebXUI ADR-0025（浏览器内编译预览）、WebXUI ADR-0001（QuickJS feasibility，2026-12-09/12）、插件 ADR-0149/0150（发布与工具链环境）

## 结论

可行，但只应把“发布时前端生产构建”做到不依赖用户 Node/pnpm；Rust/cargo 仍需保留。推荐把现有浏览器内 Svelte 编译器扩展为**生产编译器**，以 IIFE/固定产物形式嵌入 WebXUI 插件的 **QuickJS（rquickjs）** 中执行，由插件在发布后台任务里直接产出 `package/payload/web`，再走现有 `template.build` 的 cargo 步骤与打包。浏览器内构建（要求用户开着工作台）和宿主拉起 headless Edge/Chromium 都不作为首选；保留现有 Vite/Node 作为高级项目回退。

历史 QuickJS 引擎外壳、rquickjs 依赖与 Svelte+Sucrase 编译器资产的复用可节省一部分工作；按“找回旧资产并适配”的口径重新估算，先做 **0.5–1 人日**的 spike，完整范围约 **7–12 人日**（不含第三方 npm 依赖支持、压缩/minify/source map、SSR 等扩展）。这些历史资产面向旧 A2UI/UI Pack，不能直接当成当前整站生产编译器使用。

## 当前事实

### 发布链路

- 简单项目发布从工作台 `projects/app.js::runPublish`（约 1254 行）调用 `ui.runJob("webxui", "publish", ...)`，插件 `main.rs::publish_unified` / `publish_app`（约 1528 / 1558 行）在后台任务里装配并调用 `store.publish_plan`、`template.build`、`store.publish`。
- 标准工程由 `standard_project::ensure_scaffold` 生成 `build.sh`（`standard_project.rs` 约 190 行常量）：顺序执行 `pnpm install` → `pnpm run build`（Vite）→ `cargo build --release`；`prepare_build`（约 1178 行）在 template.build 前后用 `BuildGuard` 做临时改写，包括 ADR-0150 的工具链 env。
- 可选 `svelte_build`（`svelte_pages.rs::build`，约 631 行）也要求项目 `webxui/package.json`、`node_modules`，并调用 `run_pnpm`。编辑器预览本身（ADR-0025）不调用它。
- 当前工程 `webxui/package.json` 依赖：`svelte ^5.60.2`；devDependencies：`vite ^8.4.2`、`@sveltejs/vite-plugin-svelte ^7.3.3`、`typescript ^7.0.2`；脚本 `build: vite build`。Vite 产出目前是 `index-zw6M4m7w.js` 129,409 B、`index-BKOBn1rc.css` 30,039 B、PNG 20,148 B（另由 `public/assets` 复制）。
- 2026-12-30 的发布失败（ADR-0150）是 svcd 的 LocalSystem 服务看不到用户级 pnpm/cargo；已通过临时注入工具链 env 修复，但发布仍需 Node/pnpm。

### 现有浏览器编译器已验证的部分

- `spikes/editor-prototype/src/live-preview-compiler.ts`（338 行）+ `live-preview-runtime.ts`（55 行）：用 `svelte/compiler` 的 `compile`/`compileModule` 与 Sucrase 编译一个页面及其相对依赖，生成带模块表/CJS loader 的自包含模块，运行时从编辑器 bundle 注入的 `svelte` 命名空间取用。
- 支持范围已实测：`.svelte`、`.svelte.ts`、`.ts`、`.js`、`.css`、`.json`，CSS `@import` 内联，Svelte 运行时子路径桥接；不支持包 import、`import.meta`、动态 `import()`、`?raw` 等 import 参数、越界/二进制 import（会明确报错）。
- 现有工程扫描（`webxui/` 下 179 个源码文件，其中 84 个 `.svelte`）：裸 import 只有 43 处 `svelte`（其余 `vite`/`@sveltejs/vite-plugin-svelte` 只在 `vite.config.ts`）；唯一的 `import.meta` 是生成文件 `lib/pages.ts` 的 `import.meta.glob("../pages/*.svelte", { eager: true })`；无动态 import、无 `?raw`、无二进制资源 import、无 CSS `url()`。
- 生产缺口：现有编译入口只编译一个页面并导出 `mountPage`，不能直接编译 `main.ts` → `lib/App.svelte` → `lib/pages.ts`/router 的整站入口；需要处理 `import.meta.glob`、整站入口、Svelte 客户端 runtime 的独立预打包、HTML/CSS 产物、`public` 静态资源复制。

### QuickJS 的历史实证（本项目已经跑过）

- WebXUI `docs/adr/0001-node-free-aot-feasibility.md`：2026-12-09 用 **rquickjs 0.15 / QuickJS-NG 0.18** 嵌入 `svelte@5.60.2` 预构建 UMD 编译器，在 QuickJS 内 **无 Node** 编译了多种页面和全部九个当时组件，未出现缺失全局、语法缺口、`Intl` 或 WASM 需求。它明确记录：raw ESM 编译器图未验证，必须先打成单文件 UMD/IIFE。
- 该 ADR 的测量：引擎约 1.19 MB、引擎+编译器约 2.21 MB（空 Rust 二进制约 235 KB，stripped release）；冷启动 + 一页约 111 ms（内部）/125 ms（墙钟），同 VM 后续每页约 8–13 ms；QuickJS 没有 `Intl` 和 WASM。旧 `engine.rs` 为了 Svelte 编译器的深递归，使用专用线程（32 MiB 原生栈、8 MiB QuickJS 栈），通过通道承接并发调用。
- 插件仓历史中 `plugins/webxui/assets/svelte-compiler.js` 是嵌入的预构建编译器；`plugins/webxui/assets/ui-pack-compiler.js`（1,050,379 字符）是 **Svelte + Sucrase** 的 IIFE 编译器，曾直接在 QuickJS 中 `ctx.eval` 使用；`engine.rs` 还带 `rquickjs` 的 `loader` 特性。相关代码在 `d7802b7e`（refactor(webxui): remove QuickJS engine...）被移除；当前 `Cargo.toml` 已无 rquickjs，需要重新引入并重新验证/重新生成产物，不是现成可用。
- WebXUI ADR-0001 的后半段还在真实 Edge 中验证过 import-map + 预构建 Svelte client runtime 的浏览器交付路径（仅限当时三个 fixture 的 Chromium 矩阵；Firefox/Safari 未覆盖）。这证明“预构建框架运行时 + 编译器产物”的边界可行，但不等于当前整站生产编译器已经存在。
- 本机有 `C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe`；宿主桌面端使用 WebView2，但 WebXUI 插件发布清单声明 6 个平台（Windows、macOS、Linux musl/gnu），没有跨平台一致的 headless 浏览器保证。

### 历史资产能直接找回什么

- `d7802b7e^`（移除 QuickJS 前的最后一个提交）可恢复：
  - `plugins/webxui/src/engine.rs`（1035 行）：rquickjs 运行时/专用线程/32 MiB 原生栈/8 MiB QuickJS 栈/通道并发/模块 Loader/错误处理的骨架；其中 SSR、edit-core、A2UI/UI Pack 任务不能直接复用，需要拆掉并换成生产编译任务。
  - `plugins/webxui/assets/svelte-compiler.js`（Svelte 5.60.2 预构建 UMD）与 `plugins/webxui/assets/ui-pack-compiler.js`（1,050,379 字符，Svelte + Sucrase IIFE，旧 API 为 `WebxuiUiPack.compilePack`）。
  - `docs/adr/0001-node-free-aot-feasibility.md` 的实测数据（rquickjs 0.15、QuickJS-NG 0.18、二进制增量、冷/热耗时、栈要求）和 `assets/PROVENANCE.md` 的资产生成/新鲜度流程。
  - 旧 `Cargo.toml` 的 `rquickjs = { version = "0.15", features = ["loader"] }` 与对应 Cargo.lock 条目；本机 cargo 缓存已有 rquickjs 0.15.0。
- 旧 WebXUI 历史的 `src/ui-pack/runtime-compile.ts`、`quickjs-entry.ts`、`pnpm run build:ui-pack-compiler` 及其产物生成方式可作参考/模板；当前浏览器编译器所需的 `svelte/compiler` + Sucrase 已在现有编辑器依赖和 `live-preview-compiler.ts` 中使用。
- **不能直接复用**：旧 `ui-pack-compiler.js` 只编译旧 UI Pack 的组件/打包输入，不承担当前 `main.ts` → `lib/App.svelte` → `lib/pages.ts`（含 `import.meta.glob`）的整站生产构建；旧引擎的 SSR/AOT/edit 任务属于已退役 A2UI；当前发布链路需要新增预构建前端的 staging/guard/cargo-only 接入。历史运行时/导入 map 资产也只覆盖旧框架产物，当前生产 runtime 需按当前 Svelte 版本重新生成并验证。

## 候选方案对比

| 方案 | 无 Node 发布 | 外部依赖/代价 | 适用场景与结论 |
| --- | --- | --- | --- |
| **A. 插件内嵌 QuickJS（推荐）** | 是 | 插件二进制增加约 3–4 MB（引擎 ~1.2 MB + 编译器/Sucrase ~1.1 MB + 预构建 runtime）；恢复 QuickJS 线程/栈/超时；rquickjs 需跨 6 平台构建 | 工作台、agent/CLI、离线服务统一走后台发布，不要求浏览器或 Node；已有 ADR-0001 与旧 Sucrase IIFE 实证，推荐先 spike |
| B. 宿主启动 headless Edge/Chromium 执行同一生产编译器 | 是 | 需要机器上安装可用 Chromium/Edge；各平台路径、权限、临时 profile、进程回收、超时/取消；Windows/macOS/Linux 可用性不一 | 可作为 QuickJS 的备用执行器或真实浏览器验收 oracle，不作为首选运行时 |
| C. 用户浏览器（工作台）内编译并上传构建产物 | 是（仅限 UI 发布） | 需要新 worker/构建入口、产物上传协议、源哈希/缓存；agent/CLI/无浏览器发布无法使用，或必须回退 Node | 不想引入内嵌引擎时的折中；依赖用户开着工作台，范围不比 A 小 |
| D. 打包便携 Node/pnpm 运行时 | 用户无需安装 | 插件体积大幅增加，仍内含 Node；Node/pnpm 许可、升级、安全补丁和跨平台二进制 | 能快速获得“无需安装”，但不满足“架构上不依赖 Node”，不推荐 |
| E. 远程/CI 构建 | 本地无需 Node | 必须上传源码或使用远端仓库，依赖网络/服务可用性；远端仍运行 Node；本地离线发布失效 | 可作为团队高级项目选项，不适合作为本地发布默认 |
| F. 只接受预构建 `webxui/dist` | 发布时无需 Node | dist 仍需在别处用 Node 生成；需要源哈希、freshness 校验、重新构建流程 | 2–4 人日可做过渡，不能单独实现彻底去 Node，可与 A 的校验/缓存机制复用 |

## 推荐实现轮廓（QuickJS 路线）

1. **生产编译器源码（WebXUI 仓）**：把现有 `live-preview-compiler` 的模块解析/编译能力扩展为整站入口：`main.ts` → `App.svelte` → `router`/`pages.ts`；扫描/替换生成的 `import.meta.glob`；预构建 Svelte 客户端 runtime 并使用它；产出 `index.html` + 自包含 JS（含 runtime）+ CSS + 资源清单。保持浏览器预览与生产编译共享核心，但生产入口单独导出，失败要有文件/行定位。
2. **QuickJS 可执行产物**：用 WebXUI 发布构建（维护者机器/CI 上的 Node/Vite/esbuild）把生产编译器 + `svelte/compiler` + Sucrase 打成单个 IIFE/固定脚本，随插件资产发布；预构建 `svelte` client runtime 另行打入同一产物或随包。记录 `svelte` 版本、许可（MIT）和生成脚本；禁止把项目源码当 Node 模块加载器使用。
3. **插件内执行（QuickJS）**：新增独立 `frontend_build.rs`（或等价模块），引入 rquickjs；专用线程并设置原生/QuickJS 栈限制、内存/时间预算与取消；读取项目文本源码、调用编译器、取回 JS/CSS/HTML 文件集；不执行项目运行时代码。直接在后台发布任务中运行，不依赖工作台已打开。
4. **发布切换**：`prepare_build`/模板构建新增“预构建前端”模式（例如临时注入 `WEBXUI_PREBUILT_WEB` 或等效 build.json/build.sh 约定），跳过 `pnpm install`/`pnpm run build`，只执行 cargo 并打包；用 BuildGuard 或临时 staging 保证成功/失败都恢复工作区。现有 Vite/Node 路径保留为高级模式；没有可用前端模式和 Vite 工具链时返回明确错误。
5. **兼容边界**：只覆盖 WebXUI 标准工程且满足现有浏览器编译器约束的源码（本地相对模块、Svelte 运行时、生成器支持的 TS/Svelte 语法）；第三方 npm import、`import.meta` 其他用法、动态 import、二进制 import、Vite 插件/CSS 预处理器等仍走 Vite 回退或明确拒绝。产物的 Svelte 版本由插件内置编译器/runtime 固定（README 的 `^5.60.2` 只是 Vite 回退/开发依赖，不能由 no-Node 模式动态安装）。
6. **可选扩展**：同一 QuickJS 编译器可接入 `svelte_build`、源码导出/独立预览的完整构建；不在本期承诺 minify/tree-shaking/source map/SSR。

## 改造范围估算

按熟悉本仓库的 1 名工程师、含测试与真实宿主验证；不含产品交互大改：

| 工作项 | 主要落点 | 估算 |
| --- | --- | --- |
| QuickJS spike：从历史恢复编译器/引擎资产，把当前 Svelte compiler + Sucrase + 现有 live-preview 编译器打成 IIFE，在 rquickjs 0.15 中复现页面编译；测语言/全局对象/栈深度/耗时/二进制增量与跨平台编译风险 | WebXUI `live-preview-compiler.ts` 的临时入口；插件临时 spike 模块/资产 | 0.5–1 人日 |
| 生产编译器 MVP：整站入口、`import.meta.glob`、预构建 Svelte runtime、HTML/CSS/资源输出、错误定位；保持预览回归 | WebXUI `live-preview-compiler.ts` 或新 `production-compiler.ts`、新 runtime/构建入口、测试 | 2–4 人日 |
| 插件 QuickJS 集成：恢复并改造历史引擎骨架、重新引入 rquickjs、专用线程/栈/时间预算/取消、嵌入编译器/runtime、JSON 桥接与构建 capability/服务 | 插件 `Cargo.toml`/新 `frontend_build.rs`、资产/生成脚本/许可说明 | 1–2 人日 |
| 发布接入：预构建前端模式跳过 Vite/Node，保留 cargo；构建/guard/staging 与 Vite 回退；工作台 API 与 CLI 一致；测试 | `standard_project.rs`、`publish.rs`/`main.rs`、`BUILD_SH`/build.json 模板 | 2–3 人日 |
| 验证与收尾：Rust/前端测试、无 Node PATH 的真实服务发布、安装运行、Vite 回退回归、体积/耗时记录、README/skills/ADR/runbook | 两仓测试与文档 | 1–2 人日 |
| **合计** | | **7–12 人日**（先花 0.5–1 人日 spike；若不通过立刻停止） |

若要求 no-Node 模式支持第三方 npm 包、任意 Vite 特性或完整 minify/source map，估算会显著高于上表，建议保留 Vite/Node 作为这些项目的唯一路径，不把它们纳入首版。

## 验收标准（未来实现时）

- 在模拟没有 Node/pnpm（svcd LocalSystem 服务环境，PATH 中无 node/pnpm）的机器上，对当前标准项目从工作台或 `webxui.publish` 发布成功，不启动 Node/pnpm 进程；产物可安装、启动，页面/CSS/图片/CrudBlock/路由可用，并与现有 Vite 产物行为对照通过。
- Vite/Node 可用时，高级/不支持项目仍走原路径且行为不变；两条路径都不静默降级或产出一半产物。
- 构建成功/失败后 `build.json`、`package/`、页面源码和工作区无临时污染；并发发布有隔离/超时/取消；QuickJS 编译器与 runtime 版本/许可可追溯。
- 记录插件二进制与 SPK 增量、冷启动/整站编译耗时、内存峰值、输出 JS/CSS 体积；明确 no-Node 的源码支持子集与错误提示。
- 不改变开发库/发布库隔离、CrudBlock 数据库路径、工具链 env 修复等已交付行为；`D:\bd` 保持用户原有改动。

## 已批准并实施的决定

1. 用户已同意按计划开发，接受 QuickJS 作为首选执行器（不要求机器有 headless 浏览器）。
2. no-Node 构建只覆盖标准 WebXUI 工程且满足现有浏览器编译器约束的子集；第三方 npm import/其他 Vite 特性继续走 Vite/Node 回退。
3. 已实施：WebXUI ADR-0031 的整站生产编译器 + 插件 rquickjs 集成 + 预构建发布接入。

## 实施与验证结果（2026-12-31）

- **WebXUI 编译器**：`production-compiler.ts`（模块图/Svelte+sucrase/CSS/glob）+ `production-app.ts`（入口与 HTML/JS/CSS 产物）共新增 `tests/editor-production-compiler.test.ts` 5 项；定向测试 9 项、typecheck、全量 **200 文件 / 1480 passed**、`build:editor`（主包 `svelte-HNYupvOb.js`）与 mock smoke 通过。`scripts/build-production-frontend.mjs` 生成的 `production-compiler.js` 1,044,924 B（SHA-256 `a06c7599...b0175100`）、`production-runtime.js` 139,714 B（SHA-256 `1a4e971e...a56e905a531d146`）。
- **插件 Rust**：新增 `src/frontend_build.rs`（rquickjs 0.15，32 MiB 线程栈、8 MiB QuickJS 栈、512 MiB 内存上限、120 s 中断超时；源码收集/`public` 复制/输出校验）与 `assets/FRONTEND_PROVENANCE.md`；`standard_project::apply_prebuilt_frontend_recipe`/`has_standard_build_script`、`publish_app` 的 `frontend: auto|quickjs|vite` 路径接入；Rust 全量 **225 passed**（含 `frontend_build` 2 项、`standard_project` 12 项）。
- **QuickJS 发布**：最终安装 WebXUI 0.3.211 PID **19228**，安装二进制与 `out/webxui.exe` SHA-256 一致（`1579ccbb...6fcb72123`）；以 `frontend:"quickjs"` 对 `proj-fe8f063a987b`（app `test` 0.1.0）向隔离临时目标发布，任务 `bg-1798646990201-1` completed（**3.6 s**，含 cargo 与 store），结果 `frontend:"quickjs"`；生成 `test-0.1.0-x86_64-pc-windows-msvc.spk` **1,116,672 B**、SHA-256 `ed26b17c...e92da7aae6`，`plugin verify` 为 6 files / 签名 valid。
- **复杂项目工作台发布（补测）**：工作台 `publish_workspace` 的标准分支最终调用 `publish_app`，未显式传 `frontend`，默认按 `auto` 处理；标准 `build.sh` 会走 QuickJS。2026-12-31 用临时复杂项目 `proj-cqprobe`（`headless:true`、0 页面、无默认首页，ADR-0152 之后的状态）从工作台 `publish_workspace` 向临时本地目标发布：任务 `bg-1798648558295-1` completed，结果 `frontend:"quickjs"`，包 `complex-quickjs-probe-0.1.0-x86_64-pc-windows-msvc.spk` **859,136 B**、SHA-256 `b7c71d07...e100a7`，`plugin verify` 为 5 files / 签名 valid。模板日志为 `sh .webxui-prebuilt-build-11320-*.sh` → cargo（6.74 s）→ `plugin bundle`，没有 pnpm/Vite/Node 调用。验证后已删除项目登记与临时工作区。
- **模板日志**：QuickJS 发布的 template hook 只执行 `sh .webxui-prebuilt-build-19228-<stamp>.sh test 0.1.0 ...` 与 `cargo build`（`Finished release ... in 0.71s`），随后 `plugin bundle`；没有 pnpm install、Vite 构建或 Node 调用。构建后的 `package/payload/web/assets/app.js` 只含 `webxui/apps/test.db`，不含开发库或旧库名；`build.json` 恢复为原始 command、`test.svelte` database 恢复为 `webxui/test-proj-fe8f063a987b.db`，临时 `.webxui-prebuilt-build-*.sh` 已删除。
- **Vite 回退**：以 `frontend:"vite"` 强制旧路径发布成功（结果 `frontend:"vite"`，包 876,544 B、SHA-256 `6189cfe6...e4cf035c`），模板日志走 `build.sh` 的 pnpm/Vite 路径并同样完成 cargo/打包。
- **安装运行**：安装 QuickJS 生成的临时 SPK 后测试插件运行（PID 3352）：`test.ping` 返回 `{ok:true,message:"quickjs"}`，`turso.tables` 查询发布库 `webxui/apps/test.db` 返回 `orders`，headless Edge 打开已安装应用 UI 渲染出 CrudBlock/订单页面；验证后卸载 `test` 插件，发布库文件保留（安装前已存在）。未写入用户真实 catalog；其 `test` 0.1.0 仍为上一轮 Vite 产物。
- **体积与性能**：WebXUI 插件 SPK 约 11.78 MB → **14.19 MB**（约 +2.4 MB，rquickjs + 两个嵌入资产）；整站生产编译在 QuickJS 中执行（输出 app.js 约 221 KB、runtime 139 KB、CSS 37 KB），一次发布的总后台耗时 3.6 s。`D:\bd` 仍只有用户原有 `home.svelte` 改动。

未纳入首版（保持 Vite/Node 路径）：第三方 npm import、任意 Vite 插件、CSS 预处理器、动态 import、二进制资源 import、source map/minify 增强、FF/Safari 浏览器矩阵（生产输出在 Edge/Chromium 验证）。QuickJS 与编辑器现有编译器/runtime 同为 `svelte@5.60.2`；项目 `node_modules` 中不同 Svelte 版本在 no-Node 路径不生效。
