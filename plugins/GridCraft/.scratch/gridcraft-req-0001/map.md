---
title: "GridCraft"
status: active
labels: ["wayfinder:map"]
---

# GridCraft

## 目的

把上游开源电子表格 GridCraft（storytold/gridcraft，纯 Rust，v0.20.0，MIT OR Apache-2.0）装进 svcd 的标准 spk 插件：插件能力面把 GridCraft 的 agent 自动化面完整、低门槛地暴露给 agent；浏览器入口用上游的 Web build（WebASM）；上游的大体积构建产物走七牛 prebuild 镜像，打包时校验下载，不 vendor 进仓库。

## Notes

- 上游事实（已核实，v0.20.0）：agent 面 = `gridcraft-cli mcp`（stdio，JSON-RPC 2.0，协议 2025-06-18）；headless 形态 `gridcraft-cli mcp --headless --automation-read-root <dir> --automation-write-root <dir>`（根不存在时退出码 2）；共 23 个 MCP 工具（execute_command/list_commands/list_windows/inspect_workbook/read_range/write_range/set_cell/get_cell/evaluate_formula/select/format_range/insert_chart/create_table/sort_range/filter/open_workbook/save_workbook/new_workbook/undo/redo/screenshot/list_functions/agent_folders）；**没有** command_list/command_run/batch；CLI 另有 info/convert/cat/eval/run/commands/functions/check/mcp/send 子命令；`--control 7979` 为回环控制端口（本次不用）。
- 上游不是 Git 仓库内的依赖：CLI 与 Web build 在 GitHub release 资产里，WebASM 装在 `package/payload/web` 根，因为宿主会给每个 HTML 注入 `<base href="/plugin-ui/<id>/<token>/">`（photocraft 已踩过的坑：放子目录就全部 404）。
- 仓库现成参考：`plugins/photocraft`（无头 MCP 桥 + 内置 WebASM 站做 `ui.entry` + `.cache/prebuild` 校验下载 + 常驻会话/重启/只读重试一次）；`skills/qiniu-prebuild`（`prebuild/<project>/<version>/` + SHA256SUMS + manifest.json，凭据只进环境变量，版本目录不可变）。
- 本项目现状：标准 spk 模板，只有 `ping`/`state`/`bootstrap` 三个能力（由 `webxui-app-runtime` 提供），`webxui/` 是一个没有 `pages/` 的 Vite+Svelte 5 工程。
- 未确认项：上游 `SHA256SUMS.txt` 本次抓不到（重定向被拦）；已确认的只有 web zip 摘要 `0ae1cc078775c692fcdb1f034367024d56f41cd143d9e47086f1b63796f07e4e`（13.8 MB）。摘要必须在实施期逐个下载核对后钉进 prebuild.json。

## Decisions so far

1. **桥接形态**：Rust 桥 + 包内 CLI 的 MCP stdio（`gridcraft-cli mcp --headless` + 两个 automation 根）；复用 photocraft 的桥/握手/超时骨架。
2. **能力面两层**：`tools`（动态发现）+ `call`（通用透传）＋ 23 个与上游同名的薄封装 ＋ 插件侧 `batch`（一次会话内串行转发最多 256 项，逐项返回，continueOnError 默认 true，非原子）；模板 `ping`/`state`/`bootstrap` 原样保留。
3. **inputSchema**：23 个能力按上游 docs/mcp.md 写静态镜像 schema，运行期仍以 `tools` 返回为准。
4. **effect 声明**：按工具性质逐个标注（tools/list_commands/list_windows/inspect_workbook/read_range/get_cell/evaluate_formula/list_functions/agent_folders/screenshot = read；其余含 call/batch = write）。
5. **不暴露 CLI 子命令面**：只走 MCP，避免两条入口行为漂移。
6. **会话生命周期**：插件进程内常驻一个 MCP 会话；会话报错/管道断即重启；只读调用在新子进程重试一次，写类不重试，超时一律不重试。
7. **文件边界**：沿用 photocraft 的 config read_roots / write_root，插件只把根目录原样交给 CLI；留空则首次启动创建 `<插件>/data/read`、`<插件>/data/write`；配置里给不存在的绝对路径即报错。
8. **配置**：cli_path / read_roots / write_root / timeout_ms(1..300000，默认 60000) / extra_args / env；configCheck 跑 `gridcraft-cli --version`。
9. **UI 入口**：WebASM（上游 web zip 摊平到 `package/payload/web` 根，`ui.entry=index.html`）；webxui/ 前端工程保留但不新建业务页面（编辑器可预览为空，G2 以 WebASM 站为确认对象）。
10. **打包流程**：build.sh 在 cargo 之前调用 `scripts/prepare_payload.py`：先清空 payload/web 与 payload/bin，再按 prebuild.json 取当前平台 CLI 与 web zip、校验 sha256/size、只把需要的成员摊平落位；纯 WebASM 入口模式下跳过 webxui 的 Vite 构建；`GRIDCRAFT_SKIP_PREBUILD=1` 只编 Rust 桥。
11. **prebuild 镜像**：桶内 prefix `prebuild/gridcraft`；环境变量 `GRIDCRAFT_PREBUILD_BASE`（下载基址）与 `GRIDCRAFT_SKIP_PREBUILD`；域名不写进仓库；七牛优先，镜像缺失时**显式**回退 GitHub release 并在日志打印回退；凭据只进 CI secrets；仓库带 prebuild.json、scripts/qiniu_prebuild.py（skill 复制）、GitHub workflow（dry-run + 上传）与 README 说明。
12. **上游版本固定**：钉 v0.20.0，prebuild.json 钉死资产名/sha256/size，升级另开票。
13. **平台**：x86_64-pc-windows-msvc、x86_64-unknown-linux-gnu、x86_64-apple-darwin、aarch64-apple-darwin。
14. **modes**：["service","tool"]。
15. **state 用途**：记录最近工作簿 `{recent:[{path,opened_at,root}]}`，最多 20 条按时间倒序，不存单元格数据；写 `state/state.json`。
16. **screenshot/大结果**：象 photocraft 的 render_preview，PNG 内容块解码后写宿主 temp incoming/，按 `$blobPath` 交回；超 1 MiB 的 JSON 同样走 blob。
17. **包内 CLI 缺失**：插件照常启动、WebASM 站可用；MCP 类能力返回明确错误（指 cli_path/包内路径与配置提示）。
18. **版本号**：插件保持 0.1.0（模板初始版，首个功能发布）。
19. **WebASM 与 agent 互不打通**：WebASM 站浏览器内纯前端；agent 走无头 CLI 的 MCP 会话；共享 config 的读写根约定但不共享进程。
20. **文档**：重写 README（能力表 25 项、配置、文件边界、WebASM 入口、构建与七牛镜像、许可与体积）、changelog.json 加 0.1.0 条目、仓库内 GLOSSARY.md 与一条 ADR（WebASM 占 payload/web 根 + Vite 构建在纯 WebASM 模式下跳过）。
21. **许可/归属**：随包 `package/NOTICE-gridcraft.md`（MIT OR Apache-2.0 归属与商标说明），并从上游取 app 图标放 payload/icons（取不到则省略 icons 字段）。
22. **验收**：cargo test（配置/cli 查找/--version 下限/能力清单与 manifest 一致）、prepare_payload 单测、qiniu_prebuild.py --dry-run 与 --out-dir 自检、plugin-tools build + check 出一个平台 .spk 并核对 payload 齐全。

## Not yet specified

- 上游 `SHA256SUMS.txt` 不可得：四平台 CLI 资产的 sha256/size 需在实施期从上游 release 逐个下载核对后钉进 prebuild.json（摘要不顺则不写入、不构建）。
- `packaging/web/README.md` 只说 web zip 内是子目录；实际成员名在实施期按 zip 内目录枚举，不靠猜文件名。
- effect 声明一项（第 4 条）用户未表决，先按推荐项 per-tool 落地，若后续否决只需改 manifest 的 effect 字段。

## Out of scope

- 不打包桌面端 GUI（.msi/.dmg/.AppImage/flatpak/deb/rpm/pkg.tar.zst 等），只取 CLI + web build。
- 不发布 linux aarch64 / windows arm64 的 .spk。
- 不做 macOS 公证/签名（沿用仓库未签名 spk 现状）。
- 不做上游版本自动跟随与自动更新（钉死 v0.20.0，升级另开票）。
- 不实现 `--control` 回环端口、远程 MCP 连接与 `gridcraft-cli send`（只 stdio）。
- 业务页面不做：不建 webxui/pages，不做 Svelte 控制台，不做 WebASM 与 state 的轻桥接。
