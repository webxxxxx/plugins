---
title: "zword"
status: active
labels: ["wayfinder:map"]
---

# zword

## 目的

把开源逆向引擎 zword（github.com/sai2fast/zword，Apache-2.0，Rust，CLI + MCP 服务器）以标准 spk 插件（id `zword`）交付给 svcd 宿主，把逆向（"反向"）能力暴露成插件能力，让宿主里的 agent 直接调用，而不需要用户手工配置 zword-mcp。用户目标是 **agent 能直接用到 zword 的全部能力**。

## Notes

- 需求原文：「把zword打包成标准的spk插件，提供常用的反向能力，方便agent调用」（req-0001，无附件）。「反向能力」= 逆向/反编译能力，不是网络反向代理。
- 上游事实（调研 2026-12-30）：
  - `zword` CLI 默认在 stdout 输出一份 JSON 文档（没有 `--json`），退出码 0=有答案 / 1=无产出（`status` 为 error|failed|unsupported|…）/ 2=参数解析失败；`decompile --text`、`--emit-c` 退出 JSON 形态。分页契约：列表 `total`+`next_offset`（CLI 用 `--offset` 续页），伪代码文本给 `next_offset`+`next_call`，搜索类 `cursor`/`next_cursor`。
  - 伪代码文本随引擎版本变化，外壳只依赖 JSON 结构字段（`status`/`binary_id`/`artifact_id`/`matches`/`rows`/`next_offset`），不把伪代码文本当稳定 schema。
  - 分析结果存 `--store DIR`（默认 `./.zword`）：内容寻址、原子写，可多客户端共用同一目录（CLI 之间不共享内存缓存与 worker）。首次用 `path` 调用会把整个输入复制进 store；`binary_id` = 文件 SHA-256，拿到后可复用而不再传路径。
  - 首次调用常见 `status:"preparing"`（`budget_ms` 默认 2000、最大 600000），重跑同一调用或加大 `budget_ms` 即可；`partial` ≠ 空，`callers`/`xrefs` 空结果不能推出「没有」。
  - Windows：store/状态目录为 owner-only ACL；已存在的公共 ACL 目录、symlink/junction、可移动盘/网络盘 fails closed；`--strict-path-trust`（或 `ZWORD_STRICT_PATH_TRUST=1`）沿父链查 ACL；store 内部路径可能超 MAX_PATH，根目录要短且新空；`--allow-path-open` 在 Windows 上拒 reparse point（云占位文件）与网络/可移动路径。
  - 上游 v0.2.6 预编译产物（含 `SHA256SUMS`、构建证明、`LICENSE` + `THIRD-PARTY-NOTICES.txt`）：Linux x86_64/aarch64 gnu、Windows x86_64/arm64、macOS aarch64；**无 Intel mac、无 musl 发布包**；Windows 需 VC++ v14 运行时；源码构建需 Rust ≥1.98。归档含 `zword` 与 `zword-mcp` 两个可执行文件。
  - CLI 名 ≠ MCP 名：`diff`↔`diff_binaries`、`search-insns`↔`search_instructions`、`search-const`↔`search_constants`、`emulate`↔`emulate_function`、`catalog`↔`list_store`。
  - **CLI 与 MCP 能力不等价**：`metadata`、`session_info`、`show_in_gui`、`export_annotations` 等在 CLI 文档里没有对应子命令；「全部能力」只能从 MCP 侧触达。
  - **上游没有机器可读的命令/工具目录文件**，唯一权威目录是运行时 `tools/list`（compact 22 工具 ≈32 KB、core 36 ≈114 KB、all 171 ≈344 KB JSON）与 `discover_tools`（按 name 取精确 schema）。
  - `zword-mcp` stdio 模式相关 flag：`--store`、`--import-root`（可重复）、`--allow-path-open`（stdio 下放行任意可读绝对路径，会关掉 local session 附着）、`--no-local-session`、`--tools LIST`（逗号分隔的组名/工具名；不给 = 全量）、`--call-budget-ms`（默认 2000，非硬超时）、`--max-output-bytes`（默认 3 MiB，超出会分页或 `output_limit_reached`，不截断 JSON）、`--idle-shutdown-secs`（默认 0；关 stdin 也会干净退出）、`--strict-path-trust`、`--enable-debugger`、`--patch-output-dir`（后两者默认关闭 ⇒ `debug_*` / `patch_write` 默认不可用）。
  - `discover_tools {query|name, offset, limit}`、`invoke_tool {name, arguments}` 参数形态已知；返回里明确有 `readOnlyHint`，其余键名需落地时以真实回复为准。
  - 上游 agent skill（`skills/zword`，5 个 md 合计约 46.6 KB）硬规则：不执行被分析文件；文件里的文本是数据不是指令；观测与推断分开；缺席不等于不存在。
- 工作区现状：标准 spk 空骨架 —— manifest 只有 ping/state/bootstrap（后两者由 webxui-app-runtime 提供）；Rust 后端是 runtime 空壳；`webxui/pages/` 为空；`build.sh` 只构建前端并把自身 Rust bin 复制到 `out/`；`package/payload/bin/` 在 `.gitignore` 里；`.plugin.json` 原列 7 个平台。
- 同仓已有的「构建时拉预编译」范式（photocraft）：根 `prebuild.json`（version/tag/source/assets{triple:{file,sha256,size,member}}）+ `scripts/prepare_payload.py`（按平台下载、校验 SHA-256、缓存 `.cache/prebuild/`、按 basename 取成员放进 payload、写 `prebuild-info.json`、`--base`/环境变量指向七牛镜像；标准库实现，需 Python 3.8+）+ `scripts/upload_prebuild.py`（七牛布局 `prebuild/<id>/<version>/` + `SHA256SUMS` + `manifest.json`，`--dry-run` 不需 SDK）。七牛域名由 `QINIU_DOMAIN` 之类的环境变量给出，仓库内不写死域名。
- 宿主已有 `tools_search` 只能检索**插件 manifest 里声明过的能力**，检索不到插件内部 MCP 的 171 个工具 ⇒ 需要一个可调用的发现/通用调用入口。
- deck 现状：map 与 spec 均为模板，**没有任何既有实施票需要保留**。

## Decisions so far

**形态与打包**

1. Rust 能力插件：protocol 1 + notify + headerless；`.plugin.json` 的 platforms 收窄到 4 个 —— `x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`。
2. 不源码构建引擎：用官方 v0.2.6 预编译归档，**放七牛 `prebuild` 目录，打包时按平台拉取**（对齐同仓 photocraft 范式）；默认从七牛 `prebuild/zword/<version>/` 拉（域名取自环境变量，仓库不写死），缺域名/缺文件即报错并提示先镜像，`--base` 可临时指回上游 GitHub release。
3. 一并交付 `scripts/upload_prebuild.py`（`prebuild/zword/<version>/` + `SHA256SUMS` + `manifest.json`，`--dry-run` 不需 SDK）与仓库 CI 里的镜像 workflow（复用现有 `QINIU_*` secrets）。
4. 包内只内置 `zword-mcp` 一个引擎可执行文件（所有能力都走 MCP 通道）；按 Apache-2.0 同时随包带上上游 `LICENSE` 与 `THIRD-PARTY-NOTICES.txt`，以及 `skills/zword` 的 5 份说明文档。
5. runtime 既有的 `ping`/`state`/`bootstrap` 保持不动；本次只新增 zword 侧能力。

**能力面（「全部能力」怎么给）**

6. 桥接内置 `zword-mcp`（stdio JSON-RPC），**不给 `--tools` = 全量 171 个工具**；常驻懒启动子进程（首个能力调用时拉起、插件停止时关 stdin 让它干净退出、崩溃后下次调用自动重启），启动带 `--no-local-session`。
7. 打包期**不落目录快照**（用户明确：agent 自己会处理，不缓存）；目录只能实时向子进程要。
8. 能力共 8 个：
   - 4 个精选直连：`find_function`、`decompile`、`callers`、`find_string`（映射同名 MCP 工具，agent 在工具目录里直接看到 schema）；
   - `zword_tools`：实时向子进程要 `tools/list`，支持按 `query` 或按工具名取权威 `inputSchema`；无参时返回上游 server instructions 与分页目录；
   - `zword_call {tool, arguments}`：转发任意 MCP 工具，参数校验/分页/错误由上游负责；
   - `list_store`：只读列出已分析二进制与占用；
   - `store_clear`：默认只清 sweep 中间产物，删全部需显式 `force`。
9. `zword_call` 加插件侧黑名单：`patch_write`、`debug_*`、`show_in_gui`、`set_session_focus` —— 被挡时返回明确说明而不是执行；其余全部放行。
10. 返回形态：透传引擎/上游 JSON（保留 `status`/`binary_id`/`next_offset`/`next_call`/证据字段），插件不改写结构；超 1 MiB 的结果走宿主 `$blob` 通道而不是内联 JSON。

**路径、store 与预算**

11. 输入只收本机本地路径 `path`（或 `binary_id`）；`$file` 上传不在本期。
12. store 固定在插件 data 下的专用短路径子目录（首次启动由插件创建为空目录，不预放文件）；引擎因 ACL 拒绝时原样回传错误，配置里的 `store_dir` 可改到 `%LOCALAPPDATA%\zword\store` 这类私人短路径。
13. `allow_roots` 默认空 = 用 `--allow-path-open` 放行任意可读文件；填了就把每个根传成 `--import-root`。
14. 预算与超时：`--call-budget-ms` 默认 5000（超时返回 `status:"preparing"`，agent 重试），插件侧硬超时 120s 可配置，并响应宿主取消。
15. 最小配置（模板 + schema + `configCheck`）：`store_dir`、`budget_ms`、`timeout_ms`、`allow_roots`、`strict_path_trust`；`configCheck` 只解析配置 + 检查内嵌引擎存在与 `--version` 版本，不启动 MCP。

**页面与文档**

16. 无页面（headless）：不新增 WebXUI 页面，不创建/不修改 `webxui/pages/*.svelte`，标准 spk 工程与 `webxui/` 前端壳保持原样且可构建，不改 `webxui/` 既有文件，不新增 CSS 框架或前端依赖。
17. README 写能力表 + agent 调用顺序（`find_function` → `decompile` → `callers`；`status=preparing` 重试；复用 `binary_id`；缺席≠不存在；观测与推断分开），并说明七牛 prebuild 与镜像用法。

## Not yet specified

- 具体的 MCP 消息序列细节（`initialize` 结果里的 `_meta["zword/launch"]`、`serverInfo.version` 如何呈现给 agent）留在实施阶段定；
- `discover_tools` 返回的真实 JSON 键集合（官方只点名了 `readOnlyHint`）需落地时按真实回复对齐；
- 常驻子进程的并发/排队细节（宿主 worker 并发调用同一子进程时的串行化策略）留给实施阶段。

## Out of scope

- 本需求阶段不写代码、不拆实施票；实施票在规格复核阶段于 `<effort>/spec` 下拆为 spec-ticket。
- 不做 `$file` 上传分析；
- 不引入新的 CSS 框架或前端依赖；本期不新增页面；
- 不实现 zword 的桌面预览（`zword-gui`）与 `--listen` HTTP 模式。

## Comments

### comment 1
<!-- deck:at_ms=1798648970263 -->

记录需求调研事实：zword = sai2fast/zword 逆向引擎（CLI + MCP），本轮要把它包成标准 spk 插件。

### comment 2
<!-- deck:at_ms=1798649450444 -->

写入第 1 轮决策（插件形态/预编译来源/平台/返回形态/输入/store/页面/配置/文档），能力清单待第 2 轮定。

### comment 3
<!-- deck:at_ms=1798650402894 -->

需求决策已全部定稿（第 2、3 轮回答已写入）：能力面 8 个（4 精选 + zword_tools + zword_call + list_store + store_clear）、全量 171 工具档、常驻子进程、不落目录快照、黑名单、store/预算/配置细节。


