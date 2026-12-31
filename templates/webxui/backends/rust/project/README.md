# __APP_NAME__

标准 spk 工程（ADR-0075 / ADR-0165）：前端由前端模板提供，后端为 Rust。

- `package/manifest.json`：插件声明（能力/入口）
- `src/main.rs`：Rust 后端；标准工程 `src/` 只放后端
- `build.json` / `build.sh`：有页面时先调用前端模板的构建 helper 构建到 `package/payload/web`，再构建 Rust 后端；无页面/headless 项目跳过前端，不要求 Node/pnpm；运行时不依赖 Node
- 前端工程与模板相关文件由所选前端模板提供

业务持久化走后端 `state` 能力；不要引入与所选模板不一致的前端框架或目录。
