# __APP_NAME__

标准 spk 工程（ADR-0075 / ADR-0165）：前端由前端模板提供，后端为 PowerShell。

- `src/main.ps1`：薄入口；`package/payload/lib/SvcdPlugin.ps1`、`WebXuiAppRuntime.ps1` 由 SDK vendor
- `package/manifest.json`：ping / state / bootstrap 由 SDK runtime 提供；`platforms/unix.json` 用 `pwsh`，`platforms/windows.json` 用 `powershell`
- `build.sh`：有页面时调用前端模板的构建 helper，再把入口脚本复制到 `out/<name>.ps1`；headless 跳过前端

业务持久化走后端 `state` 能力；不要手改 vendor 的 SDK 文件。
