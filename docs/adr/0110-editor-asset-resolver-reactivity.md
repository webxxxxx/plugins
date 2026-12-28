# 0110 编辑器资源解析器就绪后重算图片地址

## 背景与事实

- 编辑器页面图片 `src="assets/<stored>.png"` 由 `Image.svelte` 通过全局 `__wxResolveAssetUrl` 解析到预览服务 `http://127.0.0.1:7788/svelte/<project>/assets/...`；解析器由 `App.svelte` 在 `previewBase` 异步返回后安装（`src/shared/asset-url.ts::setAssetResolver`）。
- 重新进入编辑器时，页面先渲染、`previewBase` 后返回；Image 的 `resolvedSrc` `$derived` 没有依赖任何响应式信号，解析器晚安装也不会重算，浏览器请求了错误的相对地址，图片显示为空白/消失。
- 预览服务 `/svelte/<project>/assets/...` 会优先从 dist 提供，dist 没有时从 `webxui/public/assets` 兜底；实测资产 URL 200，问题在前端解析时序。

## 决策

- `setAssetResolver` 在浏览器环境通过 `queueMicrotask` 异步派发 `wx-asset-resolver` window 事件；安装/切换/清空解析器时通知，避免在 Svelte `$effect` 执行中同步写下游状态导致 effect 深度循环。
- `Image.svelte` 维护 `$state` 版本号，在 `$effect` 监听该事件；`resolvedSrc` 读取版本号，保证解析器就绪后重算图片 src。
- `AssetField.svelte` 的预览图同样监听版本并重算；保留无解析器时输出原始逻辑路径（最终标准页仍走相对地址）。
- 不改 final 页面组件语义，不改变上传/存储路径；仅编辑器与预览资源解析响应性。

## 验证

- 新增测试：Image 先以无解析器渲染 `assets/a.png`，随后 `setAssetResolver` 设置前缀，img src 自动变为解析后的 URL；
- 完整 vitest、编辑器构建、插件同步安装。
