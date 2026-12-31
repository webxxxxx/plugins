---
id: 03-mcp
title: MCP 常驻会话桥与最小闭环能力
status: claimed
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
