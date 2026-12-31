# __APP_NAME__

标准 spk 工程（ADR-0075 / ADR-0165）：前端由前端模板提供，后端为 C。

- `src/main.c`：薄入口；`src/svcd_plugin.h`、`src/webxui_app_runtime.h` 由 C SDK vendor
- `package/manifest.json`：ping / state / bootstrap 由 SDK runtime 提供
- `build.sh`：有页面时调用前端模板的构建 helper，再用 `$CC`（默认 gcc）编译 `src/main.c`；headless 跳过前端
- Windows 构建需要 MinGW/MSYS 的 `gcc` 或设置 `CC`；交叉编译通过 `CC` 指定编译器

业务持久化走后端 `state` 能力；不要手改 vendor 的 SDK 头文件。
