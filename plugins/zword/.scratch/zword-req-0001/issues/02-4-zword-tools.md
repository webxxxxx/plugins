---
id: 02-4-zword-tools
title: 4 个精选逆向能力 + zword_tools 实时目录发现
status: closed
labels: [ready-for-agent]
blocked_by: [1]
part_of: zword-req-0001/spec
---

# 4 个精选逆向能力 + zword_tools 实时目录发现

**What to build:** agent 在宿主工具目录里一眼看到 `find_function`、`decompile`、`callers`、`find_string` 四个逆向能力（带 schema），并能用 `zword_tools` 实时问出上游 171 个工具的权威目录（按 `name` 取单个工具的完整描述与 `inputSchema`、按 `query` 检索、`offset`/`limit` 分页、无参返回 server instructions + 分页目录），从而不必猜参数名就能调用 `zword_call` 转发的任意工具。

范围要点（细节以 `zword-req-0001/spec` 的「能力清单」「异常处理」「待确认」为准）：
- 4 个精选能力映射上游同名 MCP 工具，参数名与上游 schema 一致，不新增语义；manifest 的 `inputSchema` 以上游 v0.2.6 `tools/list` 的对应 schema 整段抄写，不额外加 `additionalProperties: false` 之类收紧。
- `zword_tools` 的目录**只能实时向运行中的子进程要**，打包期不落任何目录快照文件。
- `name` 未命中返回"未找到 + 可用 query 检索"的明确说明；`query` 无匹配返回空目录 + 说明，不报崩溃。
- 返回体保持上游 JSON 原样（`status`/`binary_id`/`next_offset`/`next_call` 等字段不被改写）；`status:"preparing"` 原样透传，不当作错误。
- 完成「待确认」里那两条对齐：上游 `initialize` 结果的 `_meta` 键名与 `discover_tools` 返回的真实键集合，按真实回复定 `zword_tools` 的返回字段名，并把结论回填到规格。

**Blocked by:** 01「引擎桥 + zword_call：把内置 zword-mcp 起成常驻子进程并打通一次转发」（需要桥与握手先跑通）

**Status:** ready-for-agent

- [ ] manifest 声明 4 个精选能力与 `zword_tools`（含 inputSchema），能力名与 Rust 实现分支一一对应
- [ ] 走 stub 引擎断言 4 个精选能力映射到上游同名工具且参数原样透传
- [ ] `zword_tools` 的 `name`/`query`/无参三条路径与分页各自成立；`name` 未命中给出明确说明
- [ ] 目录完全来自运行中的子进程（仓库内不存在工具目录快照文件）
- [ ] 上游返回的 `status:"preparing"` 结果原样透传给 agent，未被包装成错误
- [ ] 4 个能力与 `zword_tools` 的 manifest 能力名与实际实现无遗漏、无多余

## Comments

### comment 1
<!-- deck:at_ms=1798652056761 -->

verified

### comment 2
<!-- deck:at_ms=1798652056761 -->

workbench verification: build_ok=true, tests_ok=true; cargo build --offline --release --target x86_64-pc-windows-msvc 通过（无告警）；cargo test --offline 全绿（合并 master 后两轮）：tests/capabilities.rs 10 条 + tests/zword_call.rs 10 条 + tests/protocol.rs 6 条 + tests/config.rs 22 条（03 票既有）。本票覆盖：manifest 声明 4 个精选能力（find_function/decompile/callers/find_string，inputSchema 为上游 v0.2.6 请求结构体经 rmcp 3.12 + schemars 1.2.3 生成的整段抄写，含 $schema 与上游 required，不额外加 additionalProperties 收紧；effect=write 按上游 readOnlyHint false）与 zword_tools（effect=read，inputSchema 为 name/query/offset/limit），能力名与 CAPABILITIES、实现分支、manifest 三方一一对应（含 CURATED_CAPABILITIES⊆CAPABILITIES 断言）；4 个精选能力映射上游同名工具且 arguments 逐字原样透传；status:"preparing" 原样透传（能力路径与 zword_call 路径都不当错误）；zword_tools 四条路径——无参（instructions/serverInfo/_meta[zword/launch] + 分页目录）、name（完整 description+inputSchema+annotations 原样；未命中给「未找到 + N 个工具 + 可用 query 检索」）、query（多词全命中、空结果为空目录+提示不报错）、offset/limit 分页（limit 1..=20 默认 10、next_offset/next_call 形状同上游）；检索排序按上游 discover_tools 四档、summary 180 字符截断保留换行；参数错误（未知键、name 与 query 同用、limit 越界、query>128 字节）不启动引擎；目录只来自运行中的子进程（首项工具名带子进程 pid，并扫描仓库确认无任何文件含该名字，佐证不落快照）。上游对齐取自 v0.2.6 源码（本机无法访问 GitHub release 资产），真机逐字核对留给 07 票；结论已回填 .scratch/zword-req-0001/spec.md 的「待确认 → 对齐结论」。code-review 双轴审查后已按发现修复（tools/list 错误文案点名能力并给重试提示、CallSubject 收拢工具名、ToolsList::tools()、抽出 forward_tool、MatchRank 类型化、测试助手搬进 tests/common、空 query 按目录模式、blob 失败补字节数、补排序与截断断言）。约定缝：ZwordApp 的能力调用边界（4 个精选能力 + zword_tools + zword_call）与 manifest 声明。

