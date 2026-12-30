# ADR-0163：WebXUI 发布平台补齐 armv7-unknown-linux-musleabihf

- 状态：Accepted（2026-12-31）
- 相关：ADR-0162（QuickJS 下沉 plugin-tools）、ADR-0075（标准 spk 工程）、ADR-0151（QuickJS 前端发布）、ADR-0161（headless 构建）

## 背景与当前事实

- 用户要求先完成 QuickJS/plugin-tools/template 的共享与七平台验证（issue #246，已合并 `015be2a`/`eee5261`），随后“给 WebXUI 自身平台清单新增 armv7，支持七大平台，并做验证”。
- 当前事实（2026-12-31，main `eee5261`）：
  - `plugins/webxui/.plugin.json` 的 `platforms` 只有六个：`aarch64-apple-darwin`、`x86_64-apple-darwin`、`aarch64-unknown-linux-musl`、`x86_64-unknown-linux-gnu`、`x86_64-unknown-linux-musl`、`x86_64-pc-windows-msvc`；**缺** `armv7-unknown-linux-musleabihf`。
  - WebXUI 内部其他平台表已经是七个：`src/standard_project.rs` 的 `PLATFORMS`、`src/publish.rs` 的 `PLATFORMS`、`src/workbench/release.rs` 的 `SUPPORTED_PLATFORMS`、`package/payload/web/projects/app.js` 的 `PUBLISH_PLATFORMS`；`plugins/webxui/README.md` 也写“目标平台（7 个三元组）”。`.plugin.json` 是发布矩阵的事实来源（`tools/ci/matrix.py` 读它），缺 armv7 会让 CI 不构建 WebXUI 的 armv7 包。
  - `tools/cli/src/lib.rs::host_triple`、`plugins/webxui/src/main.rs::publish_platform_host`、`plugins/webxui/src/workbench/release.rs::host_platform` 都缺 `("linux", "arm")` 分支：在 armv7 Linux 上运行 plugin-tools/template/WebXUI 时无法从本机推导平台，会要求 `--platform` 或走默认回退。
  - `plugins/template/.plugin.json` 已是七平台；`tools/cli` 的 `PLATFORMS` 已含 armv7；`tools/cli` 已通过 issue #246 让 `rquickjs-sys` 仅在 armv7 musl 目标启用 `bindgen`，并在 `.github/workflows/release.yml` 的 Linux 构建依赖中安装 `libclang-dev`。WebXUI 现在 path 依赖 `plugin-tools`，所以 WebXUI 的 armv7 构建会编译同一份 QuickJS C 依赖并需要 bindgen 生成绑定。
  - WebXUI 其余依赖（`serde_json`、`zip`（deflate，纯 Rust 后端）、`flate2`、`svcd-plugin`、`webxui-app-runtime`）无已知 armv7 专用限制；需要用实际交叉编译验证。
  - 本机环境：Windows x86_64（rustc 1.99.1）完整构建/测试；WSL Debian（rustc 1.98.1）已安装 `x86_64-unknown-linux-gnu`、`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf` 目标，`/usr/soft` 下有所需交叉工具链，可通过 `tools/cross-env.sh` 配置。macOS 没有 Xcode SDK，本机无法实编。
- 约束：
  - 不手工修改 `docs/plugins.md`、`docs/index.json`、`docs/core.json`（发布 CI 根据发布结果生成）。
  - 不改变 WebXUI 对其他六个平台的现有行为，不添加平台特例代码；宿主 `plugin-manager`、`store`、`template` 的打包逻辑不改。
  - 平台清单变更需要可回归的测试，避免 `.plugin.json` 与代码内平台表再次漂移。

## 决策

1. **`.plugin.json` 声明七平台**
   - 在 `plugins/webxui/.plugin.json` 的 `platforms` 中加入 `armv7-unknown-linux-musleabihf`，并保持现有排序风格（与 `plugins/template/.plugin.json` 一致：`aarch64-apple-darwin`、`x86_64-apple-darwin`、`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf`、`x86_64-unknown-linux-gnu`、`x86_64-unknown-linux-musl`、`x86_64-pc-windows-msvc`）。
   - 发布矩阵自动为 WebXUI 增加一个 `ubuntu-24.04` 上的 armv7 musl 单元；不修改 `tools/ci/matrix.py`。
2. **补齐本机平台推导**
   - `tools/cli/src/lib.rs` 的 `host_triple` 增加 `("linux", "arm") => Ok("armv7-unknown-linux-musleabihf")`；抽出纯函数 `host_triple_for(os, arch)` 并加单元测试，覆盖新分支和既有分支。
   - WebXUI 在 crate 根新增纯函数 `host_platform_for(os, arch)`，`publish_platform_host` 与 `workbench/release.rs::host_platform` 共用它，并补 `("linux", "arm") => armv7-unknown-linux-musleabihf`；显式 `--platform`/应用元数据优先级不变。
3. **回归测试**
   - WebXUI 增加测试：读取 `plugins/webxui/.plugin.json` 的 `platforms`，断言其集合与 `src/publish.rs::PLATFORMS` 完全一致（七平台，含 armv7）。
   - `tools/cli` 增加 `host_triple_for` 的单测，覆盖 `linux/arm`、既有 linux/windows/macos 组合和未知组合的错误。
   - WebXUI 增加 `host_platform_for` 单测，覆盖 armv7、既有平台组合、未知 OS 与未知架构。
4. **验证**
   - Windows 本机：WebXUI 全量 Rust 测试（记录两个已知基线时序用例）、`tools/cli` 库测试、`plugin-tools units --dir plugins/webxui` 或 `tools/ci` 矩阵确认 WebXUI 的 armv7 单元；构建并安装 WebXUI 0.3.211 SPK，安装二进制与 `out/` 哈希一致。
   - WSL Linux：对 `plugins/webxui` 至少执行 armv7-unknown-linux-musleabihf 的 `cargo check --locked` 与 `cargo build --release --locked`；条件允许时同样检查/构建 x86_64 gnu/musl、aarch64 musl。记录实际产物与结果；如果某目标失败，记录原因，不删除平台。
   - 七平台的 macOS 两个目标仍无法在本机实编（原因见上），记录为发布 CI `macos-15` runner 的验证项，不冒称本机通过。
   - 文档：同步 WebXUI README 的本地验证说明（如实际验证了 armv7 交叉构建则写明），ADR-0163、runbook §127；回写 issue 验证结果，合并 main 并推送。
5. **不修改**插件版本号/`changelog.json`（由发布工具在发版时处理），不修改生成目录文件。

## 取舍与边界

- 不把 armv7 做成变体或特例；WebXUI 只声明平台并确保 Rust 代码/依赖跨平台编译，宿主管理安装与运行环境。
- WebXUI 内部两个宿主映射合并为一个 `host_platform_for(os, arch)` 并加单测；`tools/cli` 仍保有自己的 `host_triple_for`（跨 crate，错误语义不同）。平台清单测试只保证 `.plugin.json` 与 `publish.rs::PLATFORMS` 一致，宿主映射由各自单测覆盖。
- WebXUI 发布仍依赖宿主 `plugin bundle` 与模板 core；本票不修改发布流程或目录生成。
- macOS 本机缺口与 WebXUI `publish_app` 端到端（需要宿主 store/catalog）不在本票冒称已验证；后者沿用 ADR-0162 的 template 契约测试与真实 `template.build` 覆盖。

## 实施与验证结果（2026-12-31）

### 代码变更

- `plugins/webxui/.plugin.json` 增加 `armv7-unknown-linux-musleabihf`，平台列表现在为七项并与 `plugins/template/.plugin.json` 的排序一致。
- `tools/cli/src/lib.rs` 抽出 `host_triple_for(os, arch)`，`host_triple()` 调用它；新增 `("linux", "arm") => armv7-unknown-linux-musleabihf`，Windows/Linux/macOS 既有映射不变。WebXUI 把 `publish_platform_host` 与 `workbench/release.rs::host_platform` 的重复映射合并到 `crate::host_platform_for(os, arch)`，同样新增 armv7。
- 新增回归测试：`tools/cli` 的 `host_triple_for_maps_known_hosts_to_release_triples` 覆盖六个已知平台组合以及未知 OS/架构错误；WebXUI 的 `plugin_platforms_match_the_publish_platform_table` 断言 `.plugin.json` 的平台集合等于 `src/publish.rs::PLATFORMS` 并包含 armv7，`host_platform_for_covers_seven_platforms_and_rejects_unknown` 覆盖 armv7 与未知 OS/架构。
- `plugins/webxui/README.md` 的本地验证说明更新为：Windows 完整验证、armv7 已通过 WSL 交叉 release 构建、macOS 仍由 `macos-15` runner 验证。
- 未修改 `docs/plugins.md`、`docs/index.json`、`docs/core.json` 等发布生成文件，未升级插件版本号。

### 验证数据（本任务工作树）

- Windows x86_64-pc-windows-msvc（rustc 1.99.1）：
  - `cargo test --locked --manifest-path tools/cli/Cargo.toml`：lib **35**、bin **0**、build 集成 **36**、template 集成 **13**、doc **0**，合计 **84 passed / 0 failed**。
  - `cargo test --locked --manifest-path plugins/template/Cargo.toml`：单元 **11** + core 集成 **6** = **17 passed / 0 failed**。
  - `cargo test --locked --manifest-path plugins/webxui/Cargo.toml -- --skip dev_run_wakes_on_ticket_completion_before_fallback_interval --skip dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat`：**244 passed / 0 failed / 2 filtered**；两个被跳过的已知基线时序用例单跑各 **1 passed**。新平台/宿主映射回归测试通过。
  - `plugin-tools units --dir plugins/webxui` 输出 **7 行**，包含 `armv7-unknown-linux-musleabihf webxui-0.3.211-armv7-unknown-linux-musleabihf.spk`。
- WSL Debian（rustc 1.98.1，仓库 `tools/cross-env.sh` 交叉工具链）：
  - 对 `plugins/webxui` 的 `armv7-unknown-linux-musleabihf`、`x86_64-unknown-linux-gnu`、`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl` 四个目标 `cargo check --locked` **全部通过**（前两个在首次运行时因 rsproxy 504 下载超时失败，重跑后通过，不是代码问题）。
  - `cargo build --locked --release --target armv7-unknown-linux-musleabihf --manifest-path plugins/webxui/Cargo.toml` 真实编译并链接成功：**4,340,668 B**，`file` 为 `ELF 32-bit LSB executable, ARM, EABI5 ... statically linked, stripped`。
  - 在 WSL 中用 Linux 版 `plugin-tools`（release，从本分支构建）实际执行 `build --platform armv7-unknown-linux-musleabihf --no-verify` 并用 Windows 宿主 `/mnt/d/svcd/plugin.exe` 打 SPK（WSL 自带的 `/usr/soft/svcd/plugin` 是 0.2.6，低于包要求的 0.2.18，不能用；Windows 宿主经 WSL interop 打包成功）：产物 `plugins/webxui/dist/webxui-0.3.211-armv7-unknown-linux-musleabihf.spk` **9,967,616 B**、sha256 `c17570fde4f682d050c3e55519b7aa3e0b1002ec9e6757e55385490524f1a8e3`；ARM 可执行 `plugins/webxui/out/webxui` 4,340,668 B、sha256 `d6aa9c0def7eb2770ce24d50beb76c2cd06283fa6c6d25a55e018e4fe7c68e17`；Windows `plugin verify --json` 返回 `ok:true`、`platform:"armv7-unknown-linux-musleabihf"`、`files:294`、unsigned，`host.matchesHost:false`（符合跨平台包在 x86_64 宿主上的预期）。
- Windows 构建安装（工作树）：WebXUI 0.3.211 SPK **12,855,808 B**、sha256 `e7525de79c14068304e0eb7f8b7457e689a2808f1a86853a157d11519233adb9`，安装二进制 hash `339dacb58ef063d647a0079f39d10404aded14efa49f43ed32a7bec8531d775d` 与 `plugins/webxui/out/webxui.exe` 一致，安装后运行 PID **16136**。
- 合并后 main（`96cab6f`）重建：plugin-tools release 二进制 hash `4bdf95c7a43f376ff75bd21ebba276cccd7f10c2dc22d5b9df6f7ebbafd9f37b`；template core 0.1.8 SPK **3,116,032 B**、sha256 `5ffbfe89c6697942d4e208f1e5ae9921bc7bb27b35f30f3bba33961d030a6df5`，安装二进制 hash `d1f9b6fd1a2442ae402475a3847f74fa132960653f0a737c86d48a1343ea69e7` 与 main `out/template.exe` 一致（plugin-tools `host_triple` 变更后同步重建）；WebXUI 0.3.211 SPK **12,836,864 B**、sha256 `ef11268e92d48347654c40b445e46820f99b302f1552dea2a31016df456f1783`，安装二进制 hash `216142f78c514cdcbfc898e88cf8ca83eb424636910d581c10802ad02953ded1` 与 main `out/webxui.exe` 一致，安装后运行 PID **2716**。
- **macOS** 两个目标本机仍无法实编（Windows 无 Xcode SDK），沿用发布 CI 的 `macos-15` runner 验证；本轮不冒称 macOS 通过。
- `refine_sessions::tests::saves_lists_filters_and_reads` 的跨毫秒偶发失败沿用 ADR-0162 的记录：与本票改动无关，单跑与全量重跑均通过。
