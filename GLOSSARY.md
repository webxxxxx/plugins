# WordCraft 术语表

- **上游（upstream）**：GitHub 上的 `storytold/wordcraft` v0.22.0 发布产物——`wordcraft-web-<v>.zip`
  与各平台的 `wordcraft-cli`。本插件只分发它，不改它的字节。
- **prebuild 资产**：构建前取回的上游产物（WebASM 站 +平台归档），名/sha256 钉在仓库根
  `prebuild.json`，缓存于 `.cache/prebuild/<version>/`。
- **prebuild 镜像**：七牛桶里的 `prebuild/wordcraft/<version>/` 目录（资产 + `SHA256SUMS` + `manifest.json`）。
  版本目录不可变。
- **自带 UI（self-hosted UI）**：UI 是包里的静态文件（上游 WebASM 站），不是 WebXUI 管的 Svelte 页面；
  本项目没有 `webxui/pages/*.svelte`，也不跑 Vite。
- **UI 入口**：manifest 的 `ui.entry = index.html`（`ui.type = web`），解析到
  `package/payload/web/index.html`。
- **MCP 桥**：`src/bridge.rs` + `src/session.rs`——一条常驻的 `wordcraft-cli mcp` stdio 会话，
  负责转发、超时、重试与重启语义。
- **薄封装（wrapper）**：与上游 MCP 工具同名的能力（18 个），参数就是那个工具的参数。
- **读根 / 写根**：插件配置里的 `read_roots` / `write_root`；默认 `<插件>/data/read` 与
  `<插件>/data/write`。上游自己只认一对 `--automation-read-root` / `--automation-write-root`。
- **automation 根旗标**：`wordcraft-cli mcp --headless --automation-read-root DIR
  --automation-write-root DIR`；两个根缺一个上游就 exits 2。
- **recent**：后端 `state` 里的最近文档列表（`{path, opened_at, root}`，最多 20 条），不是单独的能力。
- **blob**：超过内联上限的结果或图像内容块，写成 `<temp>/incoming/` 下的文件后按 `$blobPath` 交回。
- **薄封装与非原子 batch**：`batch` 在一个会话里串行转发多步，逐项返回；已成功的项不回滚。
