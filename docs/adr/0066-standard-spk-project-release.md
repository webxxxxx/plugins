# ADR-0066：项目根目录标准 spk 工程与发布接口切换

- 状态：Accepted（2026-12-27；实施票 [#164](https://github.com/webxxxxx/plugins/issues/164)）
- 关联：`plugins/webxui/src/standard_project.rs`（新增）、`plugins/webxui/src/workbench/store.rs`、`plugins/webxui/src/main.rs`、`plugins/webxui/package/prompts/dev-ticket.md`、`plugins/webxui/README.md`

## 背景

用户指出当前复杂项目发布打包的是 WebXUI AOT 渲染产物，不是项目自己的前端代码，导致 todo 应用按钮事件不生效；要求标准流程：项目目录下生成标准 spk 结构（`package/`、后端 `src/`、前端代码、`build.sh`/`build.json`/`Cargo.toml`/`.plugin.json` 等），发布就是把 `package` 目录交给 `plugin bundle`。

QuickJS 集成的是 WebXUI 自己的 Svelte/AOT 编译器和运行时；它不编译 Vite + TypeScript 前端。`plugin bundle` 本身不依赖 Node；当前项目 `src/*.ts` 生成 `dist/` 仍需要前端工具链（本方案把它留在开发步骤，发布构建链不调用 Node）。

## 事实

- `publish_workspace` 标准包路径：`workspace_publish::assemble` → 临时目录 `export_project_source`（把 `webxui/targets/aot` 复制到 `package/payload/web`）→ `template.build` → `store.publish`。项目自己的 `dist/`（Vite 构建产物）从未进入发布包。
- D:\\test（complex 项目 `proj-7be8eac837a9`，app `todo`）已有 Vite 前端源码（根 `src/`、`index.html`、`package.json`、`vite.config.ts`）和 `dist/`，但没有 `package/manifest.json`、Rust 后端、`build.sh`、`build.json`、`Cargo.toml`、`.plugin.json`。
- `plugin-tools build` 契约：读取 `build.json`，在工程根执行命令（`{name}/{version}/{platform}` 占位），再对 `package/` 执行 `plugin bundle`；`template.build` 会把仓库外工程的 `../../sdk/rust` 自动 vendor 到工程内并改写 Cargo.toml（ADR-0048）。
- 标准模板工程（`plugins/template`）根目录含 `package/`、`src/`、`tests/`、`.plugin.json`、`build.json`、`build.sh`、`Cargo.toml`、`Cargo.lock`、`changelog.json`、`README.md`。
- `export_project_source` 生成的临时标准工程把后端 `src/main.rs`、`package/manifest.json`、`build.json` 放在一起；其 `package/payload/web` 是 AOT 产物。

## 决策

1. 复杂项目根目录生成标准 spk 脚手架（`standard_project::ensure_scaffold`，新建项目在 `wb_project_create` 时生成；老项目在首次发布时补齐；D:\test 本次迁移）：
   - `package/manifest.json`（app 元数据、`exec` 指向 `payload/bin/<id>`、`ping` read capability、`ui: web/index.html`）；
   - `package/payload/web/` 前端代码；已有 `dist/` 时优先复制其内容；
   - `src/main.rs` Rust 后端（与前端 `src/*.ts` 可共存，不覆盖已有文件）；
   - `Cargo.toml`、`build.json`、`build.sh`、`.plugin.json`、`README.md`、`changelog.json`、`.gitignore`（ merge 已有条目）。
2. `build.sh` 不调用 Node：若根 `dist/index.html` 存在则同步到 `package/payload/web`；执行 `cargo build --release --target <platform>` 并产出 `out/<name>[.exe]`；`build.json` 命令调用它，之后由 `plugin-tools`/`plugin bundle` 打包 `package/`。
3. 发布接口切换（标准包 + 本地目标）：`publish_workspace` 不再走临时 AOT 导出，改为把 `projectDir=工作区根` 交给 `publish_app`；`publish_app` 在标准本地路径临时把 `package/manifest.json` 的版本/身份更新为发布计划值、执行 `template.build(dir=工作区根)`、继续 `store.publish`，成功后恢复 manifest/Cargo.toml（保留工作区干净）；不再把 AOT 渲染产物写进 payload。
4. 复合包、非本地目标（GitHub/Gitee）保持现有导出/装配路径，避免本次改动扩大影响面（已列为限制）。
5. 开发提示词：前端最终代码必须同步到 `package/payload/web`（若用 Vite，先在开发步骤 `npm run build` 再同步 `dist/`）；后端在 `src/main.rs`；不要依赖发布时运行 Node。
6. 测试：脚手架幂等/保留已有文件/`build.sh` 无 npm/`build.json` 契约；发布准备 guard 恢复 manifest/Cargo.toml；全量 webxui 测试。

## 取舍

- 发布构建链无 Node 依赖，但前端源码改动需要开发者/agent 在开发步骤构建 `dist` 并同步 `package/payload/web`；发布包以 `package/payload/web` 为最终前端代码。
- `src/` 同时容纳前端 TS 源与 Rust 后端 `src/main.rs`，避免迁移现有 Vite 布局和打断进行中的 worktree；标准截图中的目录结构仍然齐全。
- 本次不改变复合包与远程发布管线；后续如需统一再另开票。

## Implementation

- 实施分支 `fix/164`；新增 `standard_project.rs`：`ensure_scaffold` 生成/保留标准文件并同步根 `dist/index.html` 到 `package/payload/web`；`prepare_build` 把发布计划版本/身份临时写入 manifest 并用 Drop guard 恢复 manifest/Cargo.toml。
- `workbench/store.rs::create_project` 对新的 complex 项目生成脚手架；`main.rs` 标准包 + 本地目标走 `projectDir=工作区根`，`publish_app` 跳过导出/AOT，直接 `template.build(dir=工作区根)` → `store.publish`；复合包/远程保持旧路径。
- dev-ticket prompt 明确最终前端同步到 `package/payload/web`、后端 `src/main.rs`、发布构建链不运行 Node。
- 脚手架 `.gitignore` 忽略 target/out/dist/node_modules/sdk/package/payload/bin。

## Verification

- webxui 全量 `cargo test`：**253 passed**（新增脚手架幂等/保留源码与 guard 恢复 2 个单测）。
- `template.build(dir=D:\test, platform=x86_64-pc-windows-msvc, verify=true)` 成功：产物 `todo-0.1.0-x86_64-pc-windows-msvc.spk` 含 `manifest.json`、`payload/bin/todo.exe`、`payload/web/index.html` 与 `payload/web/assets/index-6_IihLt2.js`/CSS，确认打包的是项目 Vite 前端而不是 AOT 页面；Cargo.toml 由 template vendor 改写后人工恢复为仓外布局。
- D:\test 已补标准结构并提交（含当前相对路径构建的 Vite `dist/` 前端代码）；待发布 webxui 新版本后用本地发布接口复验。

## 修订（2026-12-28，票 #165）：src 只放后端，前端源码放 front/

- 事实：首版把现有 Vite 前端源码留在根 `src/`，与后端 `src/main.rs` 混放；用户要求 `src/` 只放后端代码，前端源码统一放 `front/`。
- 决策：前端源码目录为 `front/`（Vite/TS、tests、node_modules、dist 均在此）；根 `src/` 只保留 `main.rs` 后端。`build.sh` 优先同步 `front/dist/` 到 `package/payload/web/`；无构建产物的纯静态前端可从 `front/` 复制 `index.html`、`src/`、`assets/`、`public/`。生成器、README、dev-ticket prompt 同步更新；D:\test 迁移 Vite 工程到 `front/`；构建后清掉 `package/payload/web` 根目录残留 `.spk`。

## Verification（票 #165）

- webxui 全量 `cargo test`：**253 passed**（含脚手架/build.sh 单测）；根 `src/` 只生成 `main.rs`，前端源码/构建产物在 `front/`，build.sh 优先同步 `front/dist/`、其次静态 `front/`，并清理 payload/web 根 `.spk` 残留。
- `template.build(dir=D:\test)` 成功：spk 仅含 `manifest.json`、`payload/bin/todo.exe`、`payload/web/index.html`、`payload/web/assets/index-6_IihLt2.js`、`...css`；无残留 spk。
- D:\test 已迁移：`front/` 含 Vite 工程（`src/tests/package.json/node_modules/dist`），根 `src/` 只有 `main.rs`；`front/dist/` 已同步到 `package/payload/web/` 相对资源路径版本。


