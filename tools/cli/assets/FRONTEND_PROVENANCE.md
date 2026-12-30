# Node-free 前端生产构建资产

本目录的 `production-compiler.js` 与 `production-runtime.js` 由 WebXUI 仓库生成，不是手写文件：

```bash
cd <webxui>
pnpm run build:frontend-builder -- --out <plugin-repo>/tools/cli/assets
```

- `production-compiler.js`：IIFE，入口 `spikes/editor-prototype/src/quickjs-frontend-build-entry.ts`，打包当前整站生产编译器、`svelte/compiler` 与 `sucrase`。暴露 `globalThis.WebxuiFrontendBuild.build(inputJson)`，由 plugin-tools 的 `src/frontend_build.rs` 在 rquickjs 0.15 中执行。
- `production-runtime.js`：IIFE，入口 `spikes/editor-prototype/src/production-runtime-entry.ts`，暴露 `globalThis.__WEBXUI_PRODUCTION_RUNTIME__` 的 Svelte 客户端运行时模块；发布时写入应用 `assets/svelte-runtime.js`。
- 运行时不依赖 Node/pnpm/Vite；plugin-tools 只在构建/打包时读取这两个资产（`include_str!`）。维护者改 WebXUI 编译器/runtime 后必须重新生成并同步此目录。
- 当前版本由 WebXUI 2026-12-31 的源码生成（`svelte@5.60.2`、Sucrase 3.x）。Svelte 与 Sucrase 使用 MIT 许可。

| 文件 | 字节 | SHA-256 |
| --- | --- | --- |
| `production-compiler.js` | 1,044,924 | `a06c759969608b3b7ed657df8aa51230ae233623f48087dbdad061c2b0175100` |
| `production-runtime.js` | 139,714 | `1a4e971eec645af03617f0fa18ad6f476efd7387c3ebafe98a56e905a531d146` |
