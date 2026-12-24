# agent-test

长期保留的 WebXUI 验证插件，plugin id 为 `agent-test`，与生产 `agent` 插件分离。

- 前端：`plugins/agent-test/webxui/`（WebXUI AOT 页面 + Agent UI Pack），构建产物在 `package/payload/web/agent-test/`。不保留旧版手写 `agent.js` 页面；`package/payload/web/` 其余文件只有 WebXUI/扩展运行需要的共享支持资源（如 `plugin-ui.mjs`、`agent-settings.css`、`agent-panel-bridge.js`、`agent-extensions.json`、`extensions/`）。
- 后端：`plugins/agent-test/src/` 与 `plugins/agent-test/core/` 的独立 Rust 工程，自行编译，不再构建或依赖 `../agent` 的后端和页面。
- `package/` 的配置、技能、manifest、WebXUI 页面与共享资源随分支提交；`payload/bin`、`target`、`dist` 由构建生成。
- 构建：`plugin-tools build --dir plugins/agent-test --platform x86_64-pc-windows-msvc`。构建会尝试调用 `../webxui`（或 `WEBXUI_ROOT`）重新生成 WebXUI AOT 页面；缺少 WebXUI 时使用 `package/` 里已提交的前端产物。
- 安装后的插件独立运行、独立数据目录，不覆盖或重启 `agent`。
