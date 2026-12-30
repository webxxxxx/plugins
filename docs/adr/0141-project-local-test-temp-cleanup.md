# ADR-0141：测试临时文件使用项目内目录并自动回收

## 背景与事实

- 2026-12-30 复盘系统 `%TEMP%` 发现约 5,979 个本项目测试遗留目录：`webxui-workbench-*`、`webxui-ws-*`、`webxui-worktree-test-*`、`webxui-cdp-*`、`wxui-*`、`agent-turn-leases-*`、`agent-ui-dom-*`、`deck-*`、`edge-*`、`Importer_0_4*` 等；另有测试脚本/截图遗留文件。已按精确前缀清理完毕。
- 根因一：Rust 测试 helper 用 `std::env::temp_dir()` 创建系统临时目录并返回裸 `PathBuf`，只在创建前清理同名碰撞，没有结束后删除；`workbench/tests.rs::temp_dir`、`workbench/worktree.rs::temp_repo`、`workspace_publish.rs::temp_root`、`agent/src/plugin/turn_leases.rs::temp_dir` 都是这种模式，测试结束或 panic 后目录继续残留。
- 根因二：插件 WebXUI 的 smoke 脚本与 agent/deck UI 测试用 `os.tmpdir()`/`mkdtempSync` 创建浏览器 profile；正常路径有 `finally`，但异常退出、进程被杀或 Windows 句柄未释放时会留下 profile。
- 根因三：部分临时验证脚本直接落在系统 `%TEMP%`，没有归属项目空间，也不保证清理。当前仓库规则要求任务临时产物写入各自项目空间内的 `.scratch/`、`tmp/`、`target/` 等目录，用完清理；不应继续写系统 `%TEMP%`。
- 生产运行路径（例如 `SVCD_TEMP_DIR`、宿主管理的导出与截图临时目录）不在此次测试 helper 范围内，保持原有清理策略。

## 决策

1. 插件 Rust 测试的临时根目录统一放在各插件项目的 `target/test-tmp/` 下（`target/` 已被各插件 `.gitignore` 忽略）；不再调用 `std::env::temp_dir()` 创建测试目录。
2. 测试 helper 改为 RAII 守卫：
   - worktree：`TempRoot` 持有仓库目录，`Drop` 删除整个根。
   - workspace_publish：`TempRoot` 持有 fixture/release 临时根，`Drop` 删除。
   - agent turn_leases：`TempDir` 持有租约临时目录，`Drop` 删除。
   - webxui workbench：`paths()` 返回带 `Deref<Target = Paths>` 的 `TestPaths` 守卫，test thread 的临时根在其 `Drop` 删除；后续 `temp_dir()` 在该根下创建子目录，避免每个 helper 各建一个系统临时目录。
3. 插件 JS smoke 与 UI 测试的浏览器 profile 改到插件 `target/test-tmp/run-*`，并把浏览器子进程的 `TEMP`/`TMP`/`TMPDIR` 指向 run 根，避免 Edge 把 `Importer_*` 等文件写到系统 TEMP；`finally` 中树终止浏览器并删除整个 run 根（Windows 文件锁失败时重试，失败则留在项目内而不是系统 TEMP）。仓库自检脚本 `tools/size-lint.mjs` 的 selftest 临时目录也改到项目 `target/test-tmp`。
4. WebXUI 仓库的 smoke / perf 脚本同理改到仓库 `.scratch/tmp/`，并保证异常路径清理；测试运行结束不留下系统 TEMP 文件。
5. 已有遗留系统 TEMP 目录已清理；本次只修代码与验证，不将 `target/test-tmp` 或 `.scratch/tmp` 纳入版本控制。历史 ADR/运行记录保留事实，不批量改写。

## 取舍与边界

- 每个测试仍需要独立真实目录（尤其并行测试和 Git 工作树），因此不复用同一份可变根；但每个测试拥有自己的根并负责删除。
- 进程被强杀或测试超时仍可能留下项目内临时目录；这是有界的项目内残留，后续可加启动时清扫，但不会污染系统 TEMP。
- 不修改插件生产临时目录逻辑，不改变用户真实项目与已安装插件行为；只影响开发测试与 smoke 脚本。

## 验证方式

- Rust：对 webxui 与 agent 相关测试运行 `cargo test --offline ...`；确认 `%TEMP%` 不再出现对应前缀，项目 `target/test-tmp/` 在测试后被清空。
- JS/WebXUI：运行相关 smoke/UI 测试/构建；确认临时 profile 只在项目 `target/test-tmp` / `.scratch/tmp`，结束后清理。
- 全量插件 Rust、workbench 前端回归；确认无残留系统 TEMP 目录；记录测试数量与验证结果。
- 验证结果（2026-12-30）：
  - webxui 插件 Rust 全量 **210 passed**，agent 插件 Rust 全量 **213 passed**（含最终重试循环后的复跑），工作台前端 **44 passed**；`node tools/size-lint.mjs --selftest` 20/20 通过。
  - 测试结束后 `plugins/webxui/target/test-tmp`、`plugins/agent/target/test-tmp`、`plugins/deck/target/test-tmp`、仓库根 `target/test-tmp` 均为 0 项；系统 `%TEMP%` 中对应测试前缀为 0；说明 RAII 清理生效。清理重试循环覆盖了测试退出瞬间的背景任务文件锁，避免 `target/test-tmp` 内遗留根目录。
  - 修改的 Node 脚本均通过 `node --check`。agent/deck 的 `tests/ui-dom.test.mjs` 在本轮改动前后都在既有 `runstate`/`worktree` 断言上失败（用 HEAD 基线复制运行同样失败，与本次临时目录改动无关）；它们创建的浏览器 profile 与浏览器临时文件已位于插件 `target/test-tmp/run-*` 并在退出后清空。
  - 遗留系统 TEMP 清理（另行执行）：按精确前缀删除约 5,979 个目录和 16 个文件；后续复扫时系统 TEMP 仅剩非本轮测试产生的 `edge-smoke.html` 等旧文件，已再次清理浏览器测试遗留 `edge-probe-*` 文件。仓库内未新增 `.gitignore` 例外，继续使用已忽略的 `target/test-tmp`。
