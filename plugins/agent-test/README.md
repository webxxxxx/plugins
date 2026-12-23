# agent-test

本地测试插件，plugin id 为 `agent-test`，与生产 `agent` 完全分离。

- 复用 `../agent/package` 的后端、capabilities、配置与 UI 资源；构建时只把 manifest 的 `id/name/version` 与 `ui.entry` 换成测试插件，并复用 `payload/web/agent-test/` 的 WebXUI AOT 页面。
- 构建产物：`dist/agent-test-<version>-<platform>.spk`；安装后是独立插件、独立数据目录，不会覆盖或重启 `agent`。
- 构建：`plugin-tools build --dir plugins/agent-test --platform x86_64-pc-windows-msvc`（需要能运行 `node`、`cargo`，并会顺带重编 Agent WebXUI AOT 页面）。
- `package/` 下除 `manifest.json` 与 `payload/web/agent.svg` 外的文件由构建脚本生成，不入库。
