# 资源来源

`assets/`、`package/payload/web/{build,vendor,ui,editor,preview,components}`
不是手写的：来自 [WebXUI](../../../webxui) 仓库（HEAD `f9f3312` 加上当时工作树里的
编辑器/组件改动）。生成时间：2026-12-13。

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
| `assets/aot-bundle.js` | `1cb1345a45fc32c6110ecba531f9ba0497df566891b566069cc02fa8bad7593e` |
| `assets/svelte-server.js` | `d64136c9b59a51a2c0f4b8b99e3fd5a68f9df9f68aa4d1f3e34e89769caa81ea` |
| `assets/server-helpers.js` | `8a4d0783ddc66157a4146d51f72f0b1f1b085bead555777f900eaec251d3f2e0` |
| `assets/export-plan.js` | `c9a13d26cdf80cfe412130fdb2e5ee65a1db0c2b882c93c54e3de15f16f61a23` |
| `assets/wx-runtime.js` | `398607999d4fa867c646aef608a32f50006f3b662ab2218f6e65bdf7fe7948d2` |
| `assets/wx-helpers.js` | `d6161441e7adb29c02f9ccf396f8c7b354aa277abf6934874920bd29c1bd63ca` |
| `assets/wx-boot.js` | `3bd3e6819e7f9e0d26cf2759f5a4a771874af2c20eb38bab3dd80b3ab9af12d8` |
| `assets/base.css` | `0462ffa716e5b723d553913132b3f6fe948a8bf0b520a3d4f2f5dc0eb66fe253` |
| `package/payload/web/editor/index.html` | `b0f7ea59a2d7000f4a356393d9108e760560928ea5dab715660c9ec37aabe6cb` |
| `package/payload/web/preview/preview.html` | `dfe855adda71ad8f2d800eb62e8306bf5fa585b7a3b31770492345dcc84f58e3` |

## 更新资源

在 WebXUI 仓库改完编辑器/组件/`src/aot` 后：

```bash
cd <webxui>
pnpm build:editor
pnpm tsx spikes/rquickjs-aot/scripts/gen-aot-bundle.mjs
pnpm tsx spikes/rquickjs-aot/scripts/gen-server-helpers.mjs
node scripts/build-export-plan.mjs
node scripts/build-export-assets.mjs
cd <plugin>
node scripts/sync-editor.mjs --webxui <webxui>
cargo test
```

`sync-editor.mjs` 会把上面六个生成物（aot-bundle / server-helpers / export-plan / wx-runtime / wx-helpers / wx-boot）复制到 `assets/`；生成物比 `src/a2ui`、`src/aot`、`src/components`、`src/export`、`src/runtime` 旧时直接失败，提示先跑哪条生成命令——catalog 改了却忘了重新生成，导出就会报「没有声明 prop」。

同步后跑 `cargo test`（引擎渲染三个快照并断言 `css_missing == 0`）和
`webxui --selftest`，再在浏览器里走一遍导入组件/保存页面/预览/导出，不要只看文件
复制成功。
