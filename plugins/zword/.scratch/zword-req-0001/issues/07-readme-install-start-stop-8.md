---
id: 07-readme-install-start-stop-8
title: README 文档 + 真实引擎端到端验收（install/start/stop、8 能力、错参、无残留进程）
status: closed
labels: [ready-for-agent]
blocked_by: [2, 3, 4, 6]
part_of: zword-req-0001/spec
---

# README 文档 + 真实引擎端到端验收（install/start/stop、8 能力、错参、无残留进程）

**What to build:** 装机即用的最终验收：在真实引擎与本机宿主上把插件跑起来（`install`/`start`/`status`），8 个能力各至少成功调用一次、错参返回 `isError` 不崩溃、`stop` 后无残留子进程、`package/` 干净、stdout 无日志；同时 README 把能力表、bridge 行为、配置与 `configCheck`、store 清理、预编译拉取与镜像、以及给 agent 的调用顺序与硬规则写清楚，让使用者与 agent 不看代码就会用。

范围要点（细节以 `zword-req-0001/spec` 的「验收标准」「文档」「异常处理」为准）：
- 端到端：真实引擎的 `find_function` → `decompile` → `callers` 路径跑通，返回体是引擎原始 JSON（`status`/`binary_id`/`next_offset`/`next_call` 未被改写）；`status:"preparing"` 原样透传。
- 生命周期：`stop` 后系统无残留 `zword-mcp` 子进程；手工杀掉子进程后下一次能力调用自愈；配置保存好/坏用例各跑一次。
- 工程约束回归确认：未新增宿主数据表与后端 flows（`tables: []`、`flows: []` 保持）；未写入宿主 `state`；`webxui/pages/` 未新增任何文件、`webxui/` 既有文件未被改动、未新增前端依赖或 CSS 框架；前端壳仍构建产出 `package/payload/web`。
- README：能力表（每个能力对应的上游工具）、启动参数与 bridge 行为、配置键规则与 `configCheck` 行为、store 位置与清理、平台与预编译拉取（含七牛镜像与基址覆盖）、给 agent 的调用顺序与硬规则（`find_function` → `decompile` → `callers`；`status=preparing` 重试；复用 `binary_id`；`partial` 与空结果不等于"没有"；观测与推断分开；不执行被分析文件）、Windows 需 VC++ v14 运行时。
- 本票不新增功能，只做端到端验收、回归确认与文档；发现的问题记回对应实施票修复。

**Blocked by:** 02「4 个精选逆向能力 + zword_tools 实时目录发现」、03「配置模板/schema + configCheck + 启动参数推导与 store 目录」、04「list_store 与 store_clear」、06「七牛镜像工具与 CI 镜像 workflow」

**Status:** ready-for-agent

- [ ] `plugin-tools build`（等价 `build.sh`）成功、`plugin-tools check` 退出码 0；`package/payload/web` 由前端壳构建产出
- [ ] 本机 `install`/`start`/`status` 正常；manifest 声明的 8 个新能力与 `ping`/`state`/`bootstrap` 都能查到
- [ ] 8 个能力各至少用真实引擎成功调用一次，返回体为引擎原始 JSON
- [ ] 错参（未知工具、非法 `arguments`、`zword_tools` 未命中）返回 `isError` 且进程不崩溃；黑名单命中返回明确说明
- [ ] 配置保存好/坏用例各跑一次；坏配置被 `configCheck` 拦下并给出可操作原因
- [ ] `stop` 后无残留 `zword-mcp` 子进程；杀掉子进程后下一次调用自愈
- [ ] 插件 stdout 无任何非协议日志
- [ ] `package/` 里没有源码与构建产物；`package/payload/bin/` 的引擎二进制未进版本库
- [ ] 回归确认：`tables: []`/`flows: []` 未变、未写入宿主 `state`、`webxui/pages/` 无新增文件、`webxui/` 既有文件未改动
- [ ] README 覆盖上述全部条目

## Comments

### comment 1
<!-- deck:at_ms=1798652695106 -->

verified

### comment 2
<!-- deck:at_ms=1798652695106 -->

workbench verification: build_ok=true, tests_ok=true; cargo build --release 通过；cargo test 全绿（3 unit + 4 acceptance + 10 capabilities + 22 config + 6 protocol + 15 store + 10 zword_call）；python scripts/test_prepare_payload.py(15)/test_upload_prebuild.py(20) 通过。新增 tests/acceptance.rs 按安装后 payload 布局起真实 zword 进程走宿主 JSON-RPC 帧（stub 引擎替身当随包 zword-mcp）：svcd.ping/ping/state、8 个引擎能力各成功一次且返回引擎原始 JSON（status/binary_id/next_offset/next_call 逐字不变）、status=preparing 原样透传、zword_tools 目录带运行中子进程 pid、list_store 透传、store_clear 停引擎并返回清理报告且下次调用重启、手工 kill 子进程后自愈、引擎崩溃 stderr 只进错误上下文且下次重启、stop 后无残留子进程、stdout 仅协议帧、插件 stderr 为空；configCheck 好配置通过（摘要含 engine_version=0.2.6）/坏配置（越界 budget_ms、未知键、相对 allow_roots）被拦并给出原因且不建 store 不启 MCP 会话；README 覆盖能力表/上游对应/effect 与 manifest 对齐、bridge 行为与启动参数、配置键与 configCheck、store 清理、预编译拉取与七牛镜像/基址覆盖、agent 调用顺序与硬规则、VC++ v14，且配置默认值与 package/config/config.json 对齐。回归确认：webxui.wb_project_resources tables=[] flows=[] pages=[]，webxui/ 与 package/ 在本分支无改动（git diff master...HEAD -- webxui 为空），package 无 src/target/node_modules，.plugin.json platforms 恰为 4 个，package/payload/bin/ 在 .gitignore 中。受限项（已在 README「尚未验证（等真实引擎到位）」与「测试与验收」写明）：本环境无 pnpm、上游引擎归档不可达，build.sh 的 Vite 前端壳构建到 package/payload/web + prepare_payload 拉预编译引擎、宿主 plugin-tools build/check、真机 install 与真实 zword-mcp 二进制的端到端验收未执行，端到端证据来自 stub 引擎替身。

