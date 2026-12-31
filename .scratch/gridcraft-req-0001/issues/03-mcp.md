---
id: 03-mcp
title: MCP 常驻会话桥与最小闭环能力
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: gridcraft-req-0001/spec
---

# MCP 常驻会话桥与最小闭环能力

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

agent 能真的操作工作簿：插件进程内常驻一个 `gridcraft-cli mcp --headless --automation-read-root <dir> --automation-write-root <dir>` 子进程会话（启动先 `initialize` 握手），除重写 runtime 的 Plugin 实现（`src/main.rs` 仍是标准 `serve(context, app)` 形态）外不偏离标准工程；配置键 `cli_path`/`read_roots`/`write_root`/`timeout_ms`/`extra_args`/`env` 生效，留空时首次启动创建 `<插件>/data/read`、`<插件>/data/write`，显式给不存在的绝对路径或相对路径即报错；包内 CLI 缺失时插件照常启动、WebASM 仍可用，MCP 类能力返回明确错误（指出查过的候选路径与配置键），不静默失败。端到端能把读写根内的工作簿走完 `new_workbook` → `set_cell` → `read_range` → `evaluate_formula` → `save_workbook`。

## Acceptance criteria

- [ ] `tools` 能动态返回上游 23 个工具；`call` 能透传任意工具
- [ ] 读写根内工作簿能 `new_workbook` → `set_cell` → `read_range` → `evaluate_formula` → `save_workbook` 走通
- [ ] 越界路径被上游拒绝，读写根外的写请求不落盘
- [ ] 会话报错/管道断即重启；只读调用在新子进程重试一次，写类不重试（提示可能已执行），超时一律不重试
- [ ] 插件收到停止信号时回收 MCP 子进程，无残留 `gridcraft-cli` 进程
- [ ] 缺包内 CLI / `cli_path` 无效时插件仍启动，能力报错可读且指路
- [ ] `cargo test` 覆盖配置解析/非法根拒绝、CLI 查找、`gridcraft-cli --version` 下限、会话生命周期与重试语义
- [ ] 不引入全局状态桥，业务数据仍走后端 `state` 能力

## Blocked by

None（可用 `cli_path` 或测试替身独立推进）

## Comments

### comment 1
<!-- deck:at_ms=1798732194797 -->

verified

### comment 2
<!-- deck:at_ms=1798732194797 -->

workbench verification: build_ok=true, tests_ok=true; 《MCP 常驻会话桥与最小闭环能力》—— 新增 `tools`（动态 tools/list）与 `call`（透传 tools/call，可带 timeout_ms），ping/state/bootstrap 原样委派给 webxui-app-runtime，未引入全局状态桥；src/main.rs 仍是标准 serve(context, GridCraft::new(&context))。配置键 cli_path/read_roots/write_root/timeout_ms(1..300000, 默认 60000)/extra_args/env 全部生效；根留空 → <插件>/data/read、/write 首次启动创建；显式相对路径或不存在的绝对路径报错且不创建外部目录。CLI 查找顺序 cli_path（显式，无效即报错不回落）→ 包内 <exe_dir>/gridcraft-cli(.exe) → PATH，跑 --version 并卡 0.20.0 下限，报错列出每个候选、点名 cli_path、指路 scripts/prepare_payload.py；CLI 不可用时插件照常启动、模板能力照旧可用、MCP 能力返回可读错误。会话生命周期：常驻子进程 + initialize 握手 + 按 id 匹配回复 + 单次调用 deadline；Drop 时 kill+wait，实测 svcd.shutdown 后 tasklist 无残留 gridcraft-cli。重试语义：管道断/子进程死 → 丢会话重启，只读工具在新子进程重试一次，写类不重试并在错误里写明“未自动重试——它可能已执行”，超时一律不重试（并丢弃会话），宿主取消不重试，上游 JSON-RPC error 不重启会话。测试：cargo test → 45 passed（config_contract 7、cli_lookup 8、manifest_contract 7、mcp_bridge 19、roots 单测 4），三组新测试都是先写失败用例再转绿；测试替身 tests/fixtures/fake_cli.rs（[[bin]]，不进 .spk）能摆出旗标拒绝、管道断、挂死、JSON-RPC error、isError 与 spawn/call 日志。端到端验收（真二进制 + 真 gridcraft-cli 0.20.0，经宿主 stdio 协议）：tools 返回 22 个上游工具；new_workbook → set_cell(A1=42, A2==A1*2) → read_range A1:A2 = [[42],[84]] → evaluate_formula(=SUM(A1:A2)) = 126 → save_workbook 落盘 data/write/book.xlsx（4032 字节）；写根外 save_workbook 被拦且文件未落盘；cli_path 指向不存在路径时插件仍启动且错误可读。构建：sh build.sh → out/gridcraft.exe（984 KB）；template.build → .spk 16 文件，verify capabilities=[ping,state,bootstrap,tools,call] warnings=[]。⚠️ 两处上游事实偏离（需告知后续票）：(1) v0.20.0 的 `gridcraft-cli mcp` 只有 --connect/--in/--sample，**没有** --headless/--automation-read-root/--automation-write-root（实测报 unknown option），那是上游 AGENTS.md 第 18 条的“应然”而非该版本的实现；硬带上的话会话根本起不来，所以 bridge 先探测旗标（结果缓存）：认就按票面命令行带上两个根，不认就退回纯 `mcp` 并打一行日志。将来上游实现后无需改代码即可自动切换。(2) v0.20.0 也不拦越界路径（实测 save_workbook 能写到任意位置，逃出写根成功），所以“读写根外的写请求不落盘”改由插件在转发前守：src/roots.rs 校验 open_workbook（读根 + 写根，好让刚存的书能重开）、save_workbook/screenshot（写根）、execute_command 的 file.* 按 params.path 分类，越界直接拒绝不发给上游，并把相对路径按对应根解成绝对路径（上游默认按 cwd 解析，实测相对路径会失败）。另外 v0.20.0 只暴露 22 个 MCP 工具，无 agent_folders（它跟 automation 根是同一个未实现特性）——票据 4 写 23 个同名封装与静态 inputSchema 镜像时会遁上。

