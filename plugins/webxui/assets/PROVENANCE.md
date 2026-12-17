# 资源来源

`assets/`、`package/payload/web/{build,vendor,ui,editor,preview,components}`
不是手写的：来自 [WebXUI](../../../webxui) 仓库（HEAD `e12bc47`）。生成时间：2026-12-14。

插件运行时不需要 Node：`assets/` 里的框架资源被 `include_str!` 进二进制；组件源码、
编辑器产物作为普通文件放在 `payload/web/` 下。导入组件与页面在数据目录，不属于包。

## 来源表

| 本仓库路径 | WebXUI 源路径 | 生成方式 |
| --- | --- | --- |
| `assets/svelte-compiler.js` | `node_modules/svelte/compiler/index.js`（`svelte@5.60.2` UMD） | 直接复制 |
| `assets/aot-bundle.js` | `src/aot/*`、`src/a2ui/*`、`spikes/rquickjs-aot/scripts/aot-entry.ts` | `pnpm tsx spikes/rquickjs-aot/scripts/gen-aot-bundle.mjs`；入口新增 `registerComponents(json)`，供插件注入导入组件的 catalog |
| `assets/svelte-server.js` | `svelte/server` + `svelte/internal/server` | `gen-server-runtime.mjs` |
| `assets/server-helpers.js` | `src/components/*.ts`、`src/a2ui/*.ts`、`src/shared/*.ts`、`src/host/*` | `gen-server-helpers.mjs` |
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
| `assets/aot-bundle.js` | `e88194ef5624f6ca96a5b7e48e452c549017fa27f4c92b24098296a106a3696e` |
| `assets/svelte-server.js` | `d64136c9b59a51a2c0f4b8b99e3fd5a68f9df9f68aa4d1f3e34e89769caa81ea` |
| `assets/server-helpers.js` | `e421967687389d0c6739eae2075784140644518e35a6e8dd8d0f7b179492d1bb` |
| `assets/export-plan.js` | `fe0d1d4c03185b1baef61ae4ef93f2b4ee2702b646b7f44c7a7f3bea76e42bcf` |
| `assets/component-client.json` | `9db673ae5fcbd7acb20dde372245aa4ea11ad13b587d19706272b1b3be780ec9` |
| `assets/wx-runtime.js` | `0eb9e9cc12be4c0cd4ae96c8ac54f00d7058d747ab475bcfd3deccb41406954e` |
| `assets/wx-helpers.js` | `c038c41d8d55fcf75d8c758888c1857da9bb1b430c569a9bead6cfcd3042aaf6` |
| `assets/wx-helpers-parts.json` | `7ebb7db8933f2105ece5631255581078e732ac9b56dcbed8e76e42eb72b58440` |
| `assets/wx-boot.js` | `1dc2816fc8e679a7a9f7c6667d91643988db0cab9f1c2e5b5b03ec0537201870` |
| `assets/wx-loader.js` | `24c8f8018c216d43d3b1f185a5471b1cb251154e557421fcca3f8745482eac52` |
| `assets/base.css` | `7502c6798a5c3b1b7eca99b7f69e41376a20872f6becf0c2e85cd4bece889bdb` |
| `package/payload/web/editor/index.html` | `2f87a397d7ccaa214f4f7b4005ad89ac371c4d6b6adcabee41d3821783b4ccab` |
| `package/payload/web/preview/preview.html` | `5cb89321aedd9f912783e9bdc83ddd1eea448e317314fb60962f8df6baf76133` |

## 更新资源

在 WebXUI 仓库改完编辑器/组件/`src/aot` 后：

```bash
cd <webxui>
pnpm build:editor
pnpm tsx spikes/rquickjs-aot/scripts/gen-aot-bundle.mjs
pnpm tsx spikes/rquickjs-aot/scripts/gen-server-helpers.mjs
node scripts/build-export-plan.mjs
node scripts/build-export-assets.mjs
node scripts/build-helper-parts.mjs
pnpm exec tsx scripts/build-component-client.ts
cd <plugin>
node scripts/sync-editor.mjs --webxui <webxui>
cargo test
```

`sync-editor.mjs` 会把上面九个生成物（aot-bundle / server-helpers / export-plan / wx-runtime / wx-helpers / wx-helpers-parts / component-client / wx-loader / wx-boot）复制到 `assets/`；生成物比 `src/a2ui`、`src/aot`、`src/components`、`src/export`、`src/runtime` 旧时直接失败，提示先跑哪条生成命令——catalog 改了却忘了重新生成，导出就会报「没有声明 prop」。

同步后跑 `cargo test`（引擎渲染三个快照并断言 `css_missing == 0`）和
`webxui --selftest`，再在浏览器里走一遍导入组件/保存页面/预览/导出，不要只看文件
复制成功。