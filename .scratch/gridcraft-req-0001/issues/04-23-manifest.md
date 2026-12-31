---
id: 04-23-manifest
title: 23 个同名薄封装与 manifest 能力清单同步
status: closed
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

## Comments

### comment 1
<!-- deck:at_ms=1798732386699 -->

verified

### comment 2
<!-- deck:at_ms=1798732386699 -->

workbench verification: build_ok=true, tests_ok=true; 《23 个同名薄封装与 manifest 能力清单同步》—— 能力面：CAPABILITIES = ping/state/bootstrap（语义不变）+ tools + call + 23 个上游同名薄封装（execute_command/list_commands/list_windows/inspect_workbook/read_range/write_range/set_cell/get_cell/evaluate_formula/select/format_range/insert_chart/create_table/sort_range/filter/open_workbook/save_workbook/new_workbook/undo/redo/screenshot/list_functions/agent_folders）。薄封装参数就是上游同名工具的参数（不用套 {tool, arguments}），转发/文件边界/重试语义与 call 共用同一套 bridge 路径。manifest：capabilities 从真 CLI 的 tools/list 重新生成，28 项（= 3 模板 + tools + call + 23 封装），effect 按票面逐个标注（read：tools/list_commands/list_windows/inspect_workbook/read_range/get_cell/evaluate_formula/list_functions/agent_folders/screenshot；其余含 call 为 write），静态 inputSchema 是上游参数的镜像（属性名/required/type/minimum/items/oneOf 齐全，description 收在 desc 键下）。测试：cargo test → 55 passed 零 warning（config_contract 7、cli_lookup 8、manifest_contract 7、mcp_bridge 19、wrappers_contract 10、roots 单测 4）；新增 tests/wrappers_contract.rs 10 条 drift 测试：能力集与票面清单在 manifest 与 Plugin::CAPABILITIES 两侧完全一致；每个封装的 effect 正确且与 bridge::is_read_only 对齐；静态 inputSchema 逐个对着真上游 tools/list 比（属性名集合、required、type、minimum、items）；23 个封装逐个可调且参数原样转发同名工具；上游 isError 变成插件错误；薄封装仍守写入边界（越界不转发不落盘）；agent_folders 由插件直接回答配置里的 read_roots/write_root（不起子进程）；未知工具名（call 传 read_rang 等）报错并给出近似候选 + 可用工具清单且不转发给上游；不暴露任何 CLI 子命令面（info/convert/cat/eval/run/commands/functions）；最后一个用真 gridcraft-cli 走完整薄封装链（new_workbook→set_cell→read_range=[[7,21]]→evaluate_formula=28→save_workbook 真落盘→list_windows）。另新增 tests/common/mod.rs 共享夹具（mcp_bridge 改为复用，不再各自维护一份）；替身 fake_cli 像真 CLI 一样对未知工具名回 -32602。真二进制烟测（宿主 stdio 协议 + 真 CLI）：薄封装 new_workbook/set_cell/read_range 成功；agent_folders 返回插件根；call(read_rang) 报 “上游没有名为 read_rang 的 MCP 工具…名字相近的候选：read_range…可用工具（23 个）”。构建：sh build.sh → out/gridcraft.exe；template.build → .spk 16 文件，template.verify ok:true、capabilities 28 项、warnings:[]（大 manifest 被宿主接受）。两处需要下一票知道的取舍：(1) v0.20.0 只暴露 22 个 MCP 工具，**没有 agent_folders**（跟 --automation-*-root 是上游同一批未实现特性）。票面要求 23 个同名封装逐个可调，所以 agent_folders 由插件自己回答（返回配置里的 read_roots/write_root，并说明上游暂无该工具、边界由插件守）；wrappers_contract 里有一条断言盯着“上游一旦实现了 agent_folders 就该改回转发”，届时改一处即可。(2) 票面说共 29 项（3 模板 + 23 封装 + tools/call/batch），`batch` 是票据 5 的范围，本票未实现也未在 manifest 声明 —— 当前一致地停在 28 项；票据 5 落地时把 batch 加进 CAPABILITIES、manifest 与 wrappers_contract 的期望清单（测试会提示偏差）。

