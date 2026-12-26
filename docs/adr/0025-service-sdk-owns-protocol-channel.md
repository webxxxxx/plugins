# 服务型 SDK 拥有协议通道

## Status

Accepted（2026-12-26；Rust SDK 已落地，C/shell/PowerShell 协议壳迁移中）。

## Context

宿主把协议 1/3 放在插件进程的 stdin/stdout 管线上。此前协议循环直接使用进程公共标准流：
插件启动的任何子进程都会继承协议句柄，可能读取请求、向回复流写日志或持有写端让宿主等不到 EOF；
Windows 上子进程的 console/标准句柄还会放大问题。插件自身的 `println!` 也会污染协议。
每个调用点单独写 `Stdio::null` / `CREATE_NO_WINDOW` 只能止血，无法覆盖下一个插件。

## Decision

1. **服务入口私有化协议流**：Rust SDK 的 `serve`/`serve_parallel` 与
   `multiplex::serve`/`serve_parallel_with` 启动时复制 stdin/stdout 为私有句柄，Unix 设
   `FD_CLOEXEC`，Windows 用不可继承的 `DuplicateHandle`；公共 stdin 改为空设备、公共 stdout
   指向 stderr（日志通道），协议循环只读写私有句柄。`serve_on*` 面向测试/嵌入，不接管。
2. **Token 不进入子进程环境**：`Context::from_env` 读出 `SVCD_PLUGIN_TOKEN` 后立即从进程环境
   移除；`Peer` 在内存里持有它。`oneshot`/能力 hook 仍按 hook 契约使用 stdin 参数、stdout 结果，
   不经过上述接管。
3. **其他语言 SDK 同一契约**：C/shell/PowerShell 协议壳需实现等价的“私有协议流 + 公共流惰性化”；
   迁移前其头部注释明确标注仍直接使用标准流。
4. **验证**：Rust SDK `tests/stdio_claim.rs` 用真实进程覆盖子进程继承 stdio 输出、插件自身
   `println!`、spawn token 环境变量三条路径；`cargo test --manifest-path sdk/rust/Cargo.toml`
   全量通过。

## Consequences

- 插件内子进程默认只拿到惰性标准流，协议通道不再依赖每个插件记得清理 stdio；插件误打印不再
  打断协议（公共 stdout 指向日志 stderr）。
- 协议 wire 形状、宿主桥与协议 3 raw 不变；`serve_on*` 与 `oneshot` 行为不变。
- C/shell/PowerShell 协议壳仍可能让子进程继承协议；完成迁移前，这些语言的服务型插件需要
  自己断开子进程 stdio（见 README 对应 SDK 说明）。
- 协议通道的 CLOEXEC/不可继承标志是进程级资源；`serve` 必须在创建 worker/子进程前调用。
