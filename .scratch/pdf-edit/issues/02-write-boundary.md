# 02: 写回边界与参数校验

Status: closed
**What to build:** 让 `pdf-edit` 的文件访问受配置约束，并让编辑写回安全：`read_root`/`write_root`/`max_bytes` 生效；`path` 相对路径从 `read_root` 解析、越界拒绝；`edit` 默认另存到 `write_root`，`overwrite: true` 才覆盖；先写临时文件再原子替换；同一路径文件锁；参数缺失/非法返回 `isError` 不崩溃。

**Blocked by:** 01（inspect 骨架）

**Status:** done（已实现：10 个测试通过 + 协议调用验证）

- [x] `read_root` 非空时相对 `path` 从该目录解析；越界（`..` 逃逸）拒绝并返回 `isError`
- [x] `max_bytes` 生效：超过上限的 PDF 拒绝打开
- [x] `edit` 默认另存到 `write_root`（显式 `out` 路径也可）；`overwrite: true` 才覆盖原文件
- [x] 写回先写临时文件再原子替换；目标已存在且未 `overwrite` → 报错
- [x] 同一路径文件锁：并发编辑同一文件不会互相踩
- [x] 缺参/非法参数返回 `isError`，不 panic

## Comments

### comment 1

done —— 核对通过：cargo test 10 passed（含 read_root 越界/相对解析、max_bytes、overwrite 默认拒绝、原子写+无临时残留、显式 out、写回默认到 write_root、同路径锁、缺参 isError）

### comment 2

收编核对（2026-12-21）——已实现，逐条对上验收项：

| 验收项 | 证据 |
|---|---|
| `read_root` 相对 `path` 解析 / 越界拒绝 | `src/main.rs:56-73`（"路径越出 read_root"）；测试 `read_root_relative_path_is_resolved`、`read_root_escape_is_rejected` ✔ |
| `max_bytes` 生效 | `src/main.rs:126,198`（含默认 64 MiB，`:14`）；测试 `oversize_file_is_rejected` ✔ |
| `edit` 默认另存到 `write_root` / 显式 `out` / `overwrite:true` 才覆盖 | `:80-111`（"输出路径越出 write_root"）、`:222`（"目标…已存在（需要 overwrite: true 才覆盖）"）；测试 `edit_default_saves_under_write_root`、`edit_explicit_out_path_is_honoured`、`edit_refuses_overwrite_by_default` ✔ |
| 先写临时文件再原子替换、无残留 | `:232` `temp_sibling(&target)` → `:240` `fs::rename`；测试 `edit_writes_atomically_no_temp_leftover` ✔ |
| 同路径文件锁 | `:249` `lock_path`（锁在存在性检查之前拿 —— 即 commit `83af4d6` 修 TOCTOU 的那处）；测试 `edit_lock_serializes_same_path` ✔ |
| 缺参 / 非法参数 `isError` 不 panic | 测试 `missing_path_is_error` ✔ |

`cargo test --offline`：**10 passed / 0 failed**（其中 1 条是 01 的 drift 测试）。状态改 done 并关闭。

