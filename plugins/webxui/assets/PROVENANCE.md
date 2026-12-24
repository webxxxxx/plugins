# 资源来源

`assets/`、`package/payload/web/{build,vendor,ui,editor,preview,components}`
不是手写的：来自 [WebXUI](../../../webxui) 仓库（HEAD `e12bc47`）。生成时间：2026-12-14。

插件运行时不需要 Node：`assets/` 里的框架资源被 `include_str!` 进二进制；组件源码、
编辑器产物作为普通文件放在 `payload/web/` 下。导入组件与页面在数据目录，不属于包。

## 来源表

| 本仓库路径 | WebXUI 源路径 | 生成方式 |
| --- | --- | --- |
| `assets/svelte-compiler.js` | `node_modules/svelte/compiler/index.js`（`svelte@5.60.2` UMD） | 直接复制 |
| `assets/edit-core.js` | `src/edit-core/`（webxui 仓库，`pnpm build:edit-core`） | IIFE 全局 `WXEditCore`；供草稿/语义 Patch 与 Express 校验共用 |
| `assets/aot-bundle.js` | `src/aot/*`、`src/a2ui/*`、`spikes/rquickjs-aot/scripts/aot-entry.ts` | `pnpm tsx spikes/rquickjs-aot/scripts/gen-aot-bundle.mjs`；入口新增 `registerComponents(json)`，供插件注入导入组件的 catalog |
| `assets/svelte-server.js` | `svelte/server` + `svelte/internal/server` | `gen-server-runtime.mjs` |
| `assets/server-helpers.js` | `src/components/*.ts`、`src/{a2ui,shared,host,forms,runtime,service}/*.ts` | `gen-server-helpers.mjs` |
| `assets/ui-pack-compiler.js` | `src/ui-pack/runtime-compile.ts` + `quickjs-entry.ts`（WebXUI 仓库，`pnpm run build:ui-pack-compiler`） | IIFE 全局 `WebxuiUiPack`；内嵌 Svelte 编译器与 sucrase，供插件 QuickJS 使用 |
| `assets/base.css` | `src/styles/tokens.generated.css` + `responsive.css` | 拼接 |
| `assets/snapshots/*.json` | `tests/fixtures/aot/*.json` | 直接复制 |
| `package/payload/web/components/*.svelte` | `src/components/*.svelte`（63 个） | 直接复制；**不再**编译成 `components.json` 内嵌 |
| `package/payload/web/editor/` | `spikes/editor-prototype` 的 Vite 构建（`pnpm build:editor`） | `scripts/sync-editor.mjs`：复制 + 资源路径改写 + favicon |
| `package/payload/web/preview/preview.html` | 同上构建产物里的 `preview.html` | 同上；资源前缀改成服务器根的 `/assets/`，由插件内置的预览服务在 `/p/<name>` 提供 |
| `package/payload/web/build/` | `spikes/rquickjs-aot/importmap-poc/build/` | `--emit` 输出 |
| `package/payload/web/vendor/` | `spikes/rquickjs-aot/importmap-poc/vendor/` | `prepare-poc.mjs` 的 Vite 运行时产物 |
| `package/payload/web/ui/*.html` | `spikes/rquickjs-aot/importmap-poc/ssr/*-hydrated.html` | `--ssr` + `make-hydration-page.mjs`，再按插件承载方式改写（见下） |
| `samples/status-pill.zip`、`samples/gauge.zip` | `samples/{status-pill,gauge}` | `node tools/pack-component.mjs <dir> -o <zip>`（WebXUI 仓库） |

### 页面在插件里做过的改写

宿主反代插件 UI 时会注入 `<base href="/plugin-ui/webxui/<token>/">`，所以页面里的
相对路径不能按 `ui/` 目录算：

1. import map 与 hydrate 入口改成以插件根为基准的 `./vendor/…` / `./build/…`
   （import map 的值必须带 `./`，裸相对路径会被浏览器忽略）；
2. 加了一条 44px 的演示顶栏（返回工作台 + 状态）和内容容器样式，纯展示，不改 SSR 标记。

### 编辑器/预览的构建约束

- 编辑器构建额外产出 `rt/*.js`（`svelte` 各子模块与 `svelte-a2ui` 的再导出）和
  `preview.html`；`rt` 与主包在同一次 Rollup 构建里共享 chunk，运行时导入的组件才能
  和编辑器用同一份 Svelte 运行时。
- `preserveEntrySignatures: "strict"` 必须保留，否则 `rt` 入口的导出会被摇掉。
- `sync-editor.mjs` 把 `editor/index.html` 的 `./assets/` 改成 `editor/assets/`（宿主注入
  的 `<base>` 指向插件根），把 `preview/preview.html` 改成 `/assets/`（预览服务以 `/`
  为根）。

## SHA-256

| 文件 | SHA-256 |
| --- | --- |
| `assets/svelte-compiler.js` | `96d07e09dfa9b1b131f9053997fa36cbc41890b6814b8de08c0242cf98a5a484` |
| `assets/edit-core.js` | `6675abdfc522ab2c732ce9dafaa0d74a48625ace09e07bc4ba91fbc9a074dc3e` |
| `assets/aot-bundle.js` | `4dfba2d64f223d7297f31134489616e05ec8fad78303ec70c8e9f8b3df16d439` |
| `assets/svelte-server.js` | `df704f072387b0d26970fbaba853d3f8432b0b3f51a911df3d104f0c8199f3b8` |
| `assets/server-helpers.js` | `af87e5c9e87013b11258be2c319763ba6cbc8bb0236e49c07e0195f38419d2b7` |
| `assets/export-plan.js` | `11a26b434f92b7237b7b5df55001cc290c485ab6dc267bce273ac87ad364b02a` |
| `assets/component-client.json` | `409f2d3a95a6b7f1ac853b45443f8511612a8cf42a7eb667a06c08c94bb95d54` |
| `assets/ui-pack-compiler.js` | `c8fbd1495be3306090721bf238db7a905bb34a9a12b5b820cc0fd84c35bfd365` |
| `assets/wx-runtime.js` | `840441b03643a8c78beee00ce9d716c7f6b2bdeb50df593acb51d51c44f7a105` |
| `assets/wx-helpers.js` | `45d515020bf3fdbb33bb9a605c48b9880130bc7a0ec53530b0070d5f00e77961` |
| `assets/wx-helpers-parts.json` | `fec22a6499f18a8c0d1919c570d059d6e2f84d666fa2bc302378e1daeee024aa` |
| `assets/wx-boot.js` | `1dc2816fc8e679a7a9f7c6667d91643988db0cab9f1c2e5b5b03ec0537201870` |
| `assets/wx-loader.js` | `24c8f8018c216d43d3b1f185a5471b1cb251154e557421fcca3f8745482eac52` |
| `assets/base.css` | `620f60308f3518a47cca4d0e491428187e490a0e4b08b19ea2ec1949338ddb90` |
| `package/payload/web/editor/index.html` | `bffd1d6498c6a5be7d7b08b274e0b649e781c64c562101ff19ee499b9f9e9fdd` |
| `package/payload/web/preview/preview.html` | `6f38edafa8d404705ce6fd5e43fd8b94b5f211b66259bf7d00d350ee6a84a4df` |

## 更新资源

在 WebXUI 仓库改完编辑器/组件/`src/aot` 后：

```bash
cd <webxui>
pnpm build:editor
pnpm tsx spikes/rquickjs-aot/scripts/gen-aot-bundle.mjs
pnpm tsx spikes/rquickjs-aot/scripts/gen-server-helpers.mjs
pnpm tsx spikes/rquickjs-aot/scripts/gen-server-runtime.mjs
node scripts/build-export-plan.mjs
node scripts/build-export-assets.mjs
node scripts/build-helper-parts.mjs
pnpm exec tsx scripts/build-component-client.ts
pnpm run build:ui-pack-compiler
cd <plugin>
node scripts/sync-editor.mjs --webxui <webxui>
cargo test
```

`sync-editor.mjs` 会把上面十一个生成物（aot-bundle / server-helpers / svelte-server / ui-pack-compiler / export-plan / wx-runtime / wx-helpers / wx-helpers-parts / component-client / wx-loader / wx-boot）复制到 `assets/`；生成物比 `src/a2ui`、`src/aot`、`src/components`、`src/export`、`src/runtime` 旧时直接失败，提示先跑哪条生成命令——catalog 改了却忘了重新生成，导出就会报「没有声明 prop」。`ui-pack-compiler.js` 另有独立的 `src/ui-pack` 新鲜度检查。

同步后跑 `cargo test`（引擎渲染三个快照并断言 `css_missing == 0`）和
`webxui --selftest`，再在浏览器里走一遍导入组件/保存页面/预览/导出，不要只看文件
复制成功。