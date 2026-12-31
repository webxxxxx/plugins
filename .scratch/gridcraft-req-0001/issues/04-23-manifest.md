---
id: 04-23-manifest
title: 23 个同名薄封装与 manifest 能力清单同步
status: claimed
labels: [ready-for-agent]
blocked_by: [3]
part_of: gridcraft-req-0001/spec
---

# 23 个同名薄封装与 manifest 能力清单同步

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

把上游 23 个 MCP 工具全部、低门槛地暴露给 agent：23 个与上游同名的薄封装逐个可调，`inputSchema` 按上游文档写静态镜像进 manifest（agent 不用先调 `tools` 就知道参数，运行期仍以 `tools` 返回为准），`effect` 逐个标注（`tools`/`list_commands`/`list_windows`/`inspect_workbook`/`read_range`/`get_cell`/`evaluate_formula`/`list_functions`/`agent_folders`/`screenshot` = read，其余含 `call` = write），`package/manifest.json` 的 capabilities 与实现对齐（共 29 项 = 3 模板 + 23 薄封装 + `tools`/`call`/`batch`），模板 `ping`/`state`/`bootstrap` 原样保留。不暴露 CLI 子命令面（info/convert/cat/eval/run/commands/functions）。

## Acceptance criteria

- [ ] 23 个同名薄封装逐个可调，参数与上游文档一致（含 `call` 传入未知工具名时报错并给出近似候选）
- [ ] manifest capabilities 与实现逐项一致，有 drift 测试（数量、名称、effect、inputSchema 存在性）
- [ ] `ping`/`state`/`bootstrap` 仍可用，语义不变
- [ ] 静态 inputSchema 覆盖 23 个工具，无遗漏无多余字段
- [ ] 不新增 CLI 子命令入口，只走 MCP

## Blocked by

- #3 MCP 常驻会话桥与最小闭环能力
