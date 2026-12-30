# ADR-0156：无页面项目不生成默认入口 home

- 状态：Accepted（2026-12-31）
- 相关：ADR-0075（标准 Svelte 工程脚手架）、ADR-0151（QuickJS 生产构建）、ADR-0152（复杂项目不生成默认页面）、ADR-0153（无页面应用专用提示词）

## 背景与当前事实

- 用户反馈：`zword` 的 spk 是无页面应用，却还配置了一个空的 `home`。
- 项目事实（2026-12-31）：
  - `D:\learn\harmess_workspace\plugins\plugins\zword` 为 `kind:"complex"`、`headless:true`；`webxui/pages/` 为空，`webxui/current.json` 的 `pages` 为 `[]`，`.webxui/project.json` 的 `app.entryPage` 为 `""`。
  - 但工作区 `webxui/lib/entry-page.ts` 仍为 `export const ENTRY_PAGE = "home";`；`webxui/lib/router.svelte.ts` 的 `readRoute()` 为 `raw || ENTRY_PAGE || "home"`；`webxui/lib/App.svelte` 为 `pages[router.page] ?? pages.home`。
  - 已发布 `zword-0.1.0-x86_64-pc-windows-msvc.spk` 解包后的 `payload/web/assets/index-DWT9Fqfi.js` 中仍能读到 ``||`home` `` 与 `cm[um.page]??cm.home`；没有页面时最终显示“未找到页面：home”。
- 代码事实：
  - `plugins/webxui/src/standard_project.rs` 的 `write_entry_page(root, app)` 把 `app.entryPage` 为空/缺失统一回退成 `"home"`；`ROUTER_SVELTE_TS` 有 `|| "home"`，`APP_SVELTE` 有 `?? pages.home`；脚手架常量 `ENTRY_PAGE_TS` 也默认 `"home"`，复杂项目与简单项目共用。
  - `ensure_entry_page_support(root)` 只把没有 `ENTRY_PAGE` 的旧 router 模板升级到带 `ENTRY_PAGE` 的当前模板，不会升级当前模板里的 `|| "home"` 兜底。
  - 发布路径：`publish_app` 先用 `publish::normalize_meta` 得到 app 元数据（无页面且未指定入口时 `entryPage` 为空），再由 `publish::prepare_build` → `standard_project::prepare_build` 调用 `write_entry_page`；QuickJS 与 Vite 发布都读取 `webxui/lib/App.svelte`、`router.svelte.ts`、`entry-page.ts` 这同一份源码，没有单独的入口处理。
  - 现有简单项目默认首页 `home.svelte` 与有页面项目的入口页走 `app.entryPage`（`normalize_meta` 默认取第一个页面）；只有无页面项目会落到不存在的 `home`。

## 决策

1. **无页面项目不产生默认入口**
   - `write_entry_page` 在 `app.entryPage` 为空/缺失时写 `ENTRY_PAGE = ""`，不再回退 `"home"`。
   - 新复杂项目脚手架写入空入口的 `entry-page.ts`；简单项目保留 `"home"`（仍生成默认首页）。
2. **前端模板去掉隐式 home**
   - `ROUTER_SVELTE_TS` 改为 `raw || ENTRY_PAGE`。
   - `APP_SVELTE` 改为 `pages[router.page]`，无页面且无 hash 时不渲染任何页面；只有请求了非空路由却找不到页面时显示“未找到页面：<路由>”。
3. **旧项目模板按内容升级**
   - `ensure_entry_page_support` 把已知旧 router 模板（不含 `ENTRY_PAGE` 的最旧版和当前带 `|| "home"` 的版本）升级到新模板；把与旧 `APP_SVELTE` 完全一致的 `App.svelte` 升级到新模板。仅匹配逐字模板，用户改写过的文件不动。
   - `zword` 项目自身更新 `webxui/lib/entry-page.ts`、`router.svelte.ts`、`App.svelte` 为新模板并重新发布；源文件与 spk 都不再出现 `home` 入口。
4. **验证**
   - Rust 定向/全量：无页面项目 `prepare_build` 后 `entry-page.ts` 为空且 router/App 无 home 兜底；简单项目仍是 `home`；旧模板自动升级、用户改写模板保留。
   - 重建 WebXUI 后重新发布 `zword`，解包 spk 的 web JS 不再含 `||"home"` 或 `pages.home` 兜底；发布记录更新、旧待发布无残留。
   - 更新 runbook 与本 ADR 的验证结果。

## 取舍与边界

- 无页面应用仍保留标准前端壳（与 ADR-0153 一致，不删除前端工程）；无页面时壳渲染为空，而不是伪造一个 home。**后续修订：ADR-0158 取消了无页面/headless 项目发布 manifest 的 `ui` 声明，前端壳仍构建但不再由宿主暴露 UI。**
- 旧项目模板只在内容逐字匹配已知模板时自动升级；自定义 `App.svelte`/`router.svelte.ts` 保持原样，可能仍保留自己的 home 行为。
- 启动时不扫描或重写所有历史项目源文件；发布构建时会在提交快照中套用升级与空入口，`zword` 源文件随本次修复直接更新。
- 有页面项目的入口规则不变（`normalize_meta` 默认取第一个页面）。

## 验证结果（2026-12-31）

- Rust 定向：`standard_project` **17 passed**（新增 `prepare_build_upgrades_legacy_entry_templates_and_keeps_custom_ones`，覆盖旧 router/App 模板升级为空入口并保留用户改写的模板；原有脚手架、发布准备和简单项目用例全通过）。
- Rust 全量：`cargo test --offline --manifest-path plugins/webxui/Cargo.toml -- --test-threads=1` **236 passed**（128.43 s）。
- 分支构建（验证用）：`plugin-tools build --dir plugins/webxui --platform x86_64-pc-windows-msvc` 产出 `webxui-0.3.211-x86_64-pc-windows-msvc.spk` **14,270,464 B**、SHA-256 `7cb4ea08...3390aa64`，`plugin verify` 返回 `ok:true`（files 294，签名 missing/未签名）；替换安装并启动 WebXUI 0.3.211，运行 PID **19440**；安装二进制 `payload/bin/webxui.exe` 与分支 `out/webxui.exe` SHA-256 一致（`288c3e72...385659f2`）。zword 0.1.1 的发布验证使用这份同源码分支构建。
- 合并后 main 重建：同一源码在 main 路径重建产出 spk **14,251,520 B**、SHA-256 `981e8fda...6371ba3f`（与分支产物差异来自 release 二进制内嵌的源码路径不同）；替换安装并启动后运行 PID **17856**，安装二进制与 main `out/webxui.exe` SHA-256 一致（`ccaf22e7...664aa42f`），zword 发布列表仍为 `latest=0.1.1, pending=null`。
- 真实发布：zword 源文件提交 `e2a5aa4`（`webxui/lib/entry-page.ts` 入口为空、router 去掉 `||"home"`、App 去掉 `pages.home`）；刷新得到待发布 `pending-1798655731433`，发布任务 `bg-1798655734209-1` 状态 `completed`，版本自动升为 **0.1.1**。`plugin verify` 新 spk：`ok:true`、files 15、签名 valid、SHA-256 `5f006272...8d5695f48`。解包 `payload/web/assets/index-274V90li.js` 中 `home`（不区分大小写）出现 **0** 次，不再含 `ENTRY_PAGE`/`pages.home` 兜底；`未找到页面` 文案只在显式请求不存在的非空路由时使用。catalog 已更新为 zword 0.1.1（size 69,364,736 B），发布列表 `total=2, pending=null, latest=0.1.1`，旧 0.1.0 保留为历史发布记录。
- 边界保持：`webxui/pages/` 仍为空；简单项目与有页面项目的入口规则未改（`normalize_meta` 默认取第一个页面）；zword 源目录仍有生成的未跟踪 `.webxui/`、`releases/`，未代为提交。
