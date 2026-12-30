# GridCraft

标准 spk 工程（ADR-0075）。

- `package/manifest.json`：插件声明（能力/入口）
- `webxui/`：Vite + Svelte 5 前端工程根（`pages/*.svelte` 页面源、`components/*.svelte` 项目组件、`lib/`、`tests/`）；样式使用项目现有 CSS、`styles/` 令牌与内置组件样式
- `src/main.rs`：Rust 后端；标准工程 `src/` 只放后端
- `build.json` / `build.sh`：先执行 Vite 构建到 `package/payload/web`，再构建 Rust 后端；Node/pnpm 只用于构建/预览，运行时不依赖 Node

页面交互使用标准 Svelte 事件与宿主模块 SDK；业务持久化走项目后端 `state` 能力，临时 UI 状态用 Svelte runes + sessionStorage；不使用旧声明式动作协议、旧 UI 状态桥或 window 全局状态桥。
