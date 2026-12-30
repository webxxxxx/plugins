# ADR-0150：发布构建临时注入工具链 PATH 与 CARGO/RUSTUP 环境

## 背景与事实

- 2026-12-30 用户发布简单项目 `proj-fe8f063a987b`（app id `test`）失败：`系统组件 template 调用失败：the hook exited exit code: 1: template.build: sh exited 1 (implementation_error, code -32000)`。`D:\svcd\logs\template-hooks.log` 显示 `2026-12-30T15:37:14.744Z` 的 `sh build.sh test 0.1.0 x86_64-pc-windows-msvc` 输出 `WebXUI frontend build requires pnpm (Node.js); install Node/pnpm before building`，即 `build.sh` 的 `command -v pnpm` 失败，并非页面或 Rust 编译错误。
- `svcd` 当前是 `LocalSystem` 的 Windows 服务（Win32_Service StartName=LocalSystem），模板 hook 的环境被清空后只保留系统级 PATH 等变量。用临时工程探测 `template.build` 实际环境：PATH 含 `D:\soft\nodejs`、`D:\soft\Git\bin` 等机器级目录，`node=/d/soft/nodejs/node`、`npm=/d/soft/nodejs/npm` 存在，但 `pnpm`、`cargo`、`rustc` 均缺失；HOME/USERPROFILE 是 `C:\WINDOWS\system32\config\systemprofile`，没有用户的 `NPM_HOME`、`CARGO_HOME`、`RUSTUP_HOME`。
- 本机的用户级工具链：`pnpm` 位于 `D:\soft\npm`（Node 安装目录 `D:\soft\nodejs` 的同级 `npm` 目录，也是用户 PATH 中的条目）；`cargo`/`rustc` 是 `D:\soft\rust\cargo\bin` 下的 rustup shim，用户环境配置 `CARGO_HOME=d:\soft\rust\cargo`、`RUSTUP_HOME=d:\soft\rust\rustup`、`NPM_HOME=D:\soft\npm`。这些用户环境变量在 LocalSystem 服务中不可见。
- WebXUI 插件已有 `svelte_pages::build_tool_dirs` 工具发现：从 PATH、`NPM_HOME`/`PNPM_HOME`/`NODE_HOME` 等环境变量、标准安装位置以及 Node 安装目录同级目录收集 node/pnpm 目录，但没有用于发布 hook；`prepare_build` 目前只临时改 manifest、Cargo.toml、src/main.rs 与 `webxui/` 数据库字符串，没有给 template 的构建命令提供工具链 PATH。
- `plugin-tools` 的 `build.json` 支持 `build.env["*"]` 与按平台的 env 层，命令执行时会 `command.env(key, value)`；`template.build` 读取项目根的 `build.json` 并运行其中命令。WebXUI 的工作区 `build.sh` 以 `command -v pnpm` 与 `command -v cargo` 判断工具是否存在。
- 前端预览（编辑器浏览器内 Svelte 编译）与源码编辑不依赖 Node；发布打包仍需要 Node/pnpm 执行 Vite 生产构建，并需要 Rust/cargo 编译后端。彻底去掉 Node 需要另行设计生产编译器/bundler 或预构建 dist 发布流程，不在本 ADR 范围内。

## 决策

1. 在 WebXUI `standard_project::prepare_build` 中临时向项目 `build.json` 注入构建环境，构建结束后由 `BuildGuard` 恢复原文件：
   - `build.env["*"].PATH`：把发现的工具目录放在当前 PATH（或项目已有 `build.env["*"].PATH`）之前。发现目录包括节点/pnpm 目录（复用 `svelte_pages::build_tool_dirs`，改为 crate 可见）与 cargo 可执行文件所在目录。
   - `build.env["*"].CARGO_HOME` / `RUSTUP_HOME`：仅当项目 build.json 没有显式设置时写入；优先使用进程环境中的值，否则由 cargo 路径推断（`<cargo_home>/bin` → cargo_home；其父目录下的 `rustup` 或 `.rustup` → rustup_home）。
   - 保留 build.json 里用户自定义的其他 env 键与构建命令；不动全局 PATH 和服务配置，也不修改缓存的 template hook 环境。
2. cargo 候选目录（按顺序找到第一个可执行的 `cargo.exe`/`cargo`）：进程 PATH、`CARGO_HOME/bin`、HOME/USERPROFILE 的 `.cargo/bin`、PATH 中 node/pnpm 目录同级的 `rust/cargo/bin` 与 `cargo/bin`；Windows 额外检查系统盘 `Users/*/.cargo/bin`。这样服务进程看不到用户环境时，仍能从 Node 的同级工具目录与本机用户目录找到工具链。
3. `BuildGuard` 增加 `build.json` 备份，成功或失败都恢复；临时注入只作用于发布构建，不写回项目。
4. 不改变 `template` 插件对 hook 环境清空的策略；不修改系统/机器级 PATH 或 `svcd` 服务配置。发布仍需 Node/pnpm 与 Rust 工具链，只是让 hook 能发现它们。无 Node 生产打包作为独立议题另行评估。

## 取舍与边界

- 工具发现采用环境变量 + 标准安装目录 + 同级目录 + 用户目录扫描的启发式；布局非常规且未在环境中暴露的安装仍可能找不到，可在 build.json 显式配置 env 兜底。
- 注入的 PATH/CARGO_HOME/RUSTUP_HOME 会出现在构建期的项目 build.json 中，但构建结束（成功或失败）由 guard 恢复原字节，不污染工作区。
- 不设置 NPM_HOME/PNPM_HOME 本身；pnpm 作为可执行文件加入 PATH 后由 build.sh 调用。若某些 Windows pnpm 只有 `.cmd` shim，依赖现有 PATH/PATHEXT 行为；本机 `D:\soft\npm` 同时有 pnpm shell 脚本。
- 该 ADR 解决的是“工具链在用户环境、svcd 服务看不到”的发布失败；不是 Svelte 页面错误，也不是迁移/数据库路径问题。
- 无 Node 打包（把 Svelte/Vite 生产编译移至浏览器/宿主或发布预构建 dist）不在本次实现中；当前预览已无 Node 依赖。

## 验证方式

- Rust 单测：`build.json` 合并工具链 env 时保留自定义键、PATH 前缀与 cargo/rustup 推导；`prepare_build` 在 guard 内写入注入 env、guard 释放后 build.json 恢复原字节。
- 插件 Rust 定向/全量测试；重装 WebXUI 0.3.211。
- 真实发布重试：用当前项目再次触发发布，`template-hooks.log` 应能看到 pnpm 安装/Vite 构建、cargo 编译成功，产出未签名 spk 并写入本地 catalog；`D:\bd` 保持用户原有 `home.svelte` 改动。
- 若重试失败，继续读取 `template-hooks.log` 与构建目录定位，不把失败掩盖为“环境问题已修复”。

## 验证结果（2026-12-30）

- Rust：`standard_project` **10 passed**（含新增的 build env 合并保留自定义键、cargo/rustup 家目录推导、build.json 在 guard 内注入并在释放后恢复）；插件全量 `cargo test --offline --manifest-path plugins/webxui/Cargo.toml -- --test-threads=1` **221 passed**（123.43 s）。
- 安装：`plugin-tools build --dir plugins/webxui --platform x86_64-pc-windows-msvc` → `plugin stop webxui` → `plugin install ... --strategy replace` → `plugin start webxui`，WebXUI 0.3.211 PID **2036**；安装二进制与 `plugins/webxui/out/webxui.exe` SHA-256 一致（`4a80a606...179dd4`）。
- 真实服务环境发布重试：以当前项目 `proj-fe8f063a987b`（app `test` 0.1.0）向**隔离的临时本地目标** `D:\learn\harmess_workspace\webxui\.scratch\publish-catalog` 调用 `webxui.publish`，后台任务 `bg-1798645385191-1` 由 `running` 变为 `completed`（约 73 s，`template-hooks.log` 记录 `2026-12-30T15:43:05Z build start`、`$ sh build.sh test 0.1.0 x86_64-pc-windows-msvc`，随后 Vite 编译输出）；产物 `test-0.1.0-x86_64-pc-windows-msvc.spk` 876,544 字节、SHA-256 `ead77f7d...59c50e9`。`plugin verify`：5 files，签名 valid（keyId dev，trusted true）。工作区 `out/test.exe` 与 `target/x86_64-pc-windows-msvc/release/test.exe` 均为 688,128 字节（23:44:35），证明 cargo 编译成功。用户随后重装后重试**真实本地 catalog 目标**也成功：任务 `bg-1798645473036-2` completed，写入 `d:\svcd\data\catalog\packages\test-0.1.0-x86_64-pc-windows-msvc.spk`（876,544 字节、SHA-256 `dca37d44...ce29ab9`）、`changelog/test.json`、`details/test.md`；`plugin verify` 结果 valid（keyId dev，trusted true）。
- 发布隔离验证：构建出的 `package/payload/web/assets/index-zw6M4m7w.js` 只包含 `webxui/apps/test.db`，不包含 `webxui/test-proj-fe8f063a987b.db` 或旧名 `webxui/proj-fe8f063a987b.db`；SPK 二进制中也能找到 `webxui/apps/test.db`。
- 构建后恢复：`build.json` 恢复为原始 build/command/artifact（没有临时 `env`），`webxui/pages/test.svelte` 的 database 仍为 `webxui/test-proj-fe8f063a987b.db`；项目 app 元数据仍为 `test 0.1.0`、revision 未变。`D:\bd` 仍只有用户原有 `home.svelte` 改动；临时发布目录/探针已清理。
