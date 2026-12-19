# 02: 写回边界与参数校验

**What to build:** 让 `pdf-edit` 的文件访问受配置约束，并让编辑写回安全：`read_root`/`write_root`/`max_bytes` 生效；`path` 相对路径从 `read_root` 解析、越界拒绝；`edit` 默认另存到 `write_root`，`overwrite: true` 才覆盖；先写临时文件再原子替换；同一路径文件锁；参数缺失/非法返回 `isError` 不崩溃。

**Blocked by:** 01（inspect 骨架）

**Status:** done（已实现：10 个测试通过 + 协议调用验证）

- [x] `read_root` 非空时相对 `path` 从该目录解析；越界（`..` 逃逸）拒绝并返回 `isError`
- [x] `max_bytes` 生效：超过上限的 PDF 拒绝打开
- [x] `edit` 默认另存到 `write_root`（显式 `out` 路径也可）；`overwrite: true` 才覆盖原文件
- [x] 写回先写临时文件再原子替换；目标已存在且未 `overwrite` → 报错
- [x] 同一路径文件锁：并发编辑同一文件不会互相踩
- [x] 缺参/非法参数返回 `isError`，不 panic
