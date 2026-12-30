---
id: 04-list-store-store-clear-sweep-force
title: list_store 与 store_clear：只读列库、清 sweep 中间产物、force 才删整库
status: closed
labels: [ready-for-agent]
blocked_by: [3]
part_of: zword-req-0001/spec
---

# list_store 与 store_clear：只读列库、清 sweep 中间产物、force 才删整库

**What to build:** agent 能用 `list_store` 只读看到分析库里已有哪些二进制及占用（在新会话里恢复现场），也能用 `store_clear` 清掉 sweep 中间产物把磁盘还给系统；只有当用户显式 `force` 时才删整库，而且删之前会先把常驻子进程停干净。

范围要点（细节以 `zword-req-0001/spec` 的「能力清单」「异常处理」为准）：
- `list_store` 映射上游 `list_store`，结果原样透传（不改字段、不改分页语义）。
- `store_clear` 由**插件自己**在解析出的那个 store 目录里按上游布局删除，不依赖上游 MCP 提供"清理"工具：默认只清 sweep 中间产物，`force` 才删整库。
- 删除前必须停止桥接子进程（或由本能力停掉），删完不自动重启子进程，下次能力调用会重新拉起。
- 只允许操作插件解析出的那个 store 目录，不受 `allow_roots` 影响；不允许借参数删任意路径。
- 失败语义：目录被占用、ACL 拒绝、路径不可写都返回明确错误，不谎报成功；部分删除时说明删了什么、剩下什么。

**Blocked by:** 03「配置模板/schema + configCheck + 启动参数推导与 store 目录」（需要已解析出的 store 目录与配置路径规则）

**Status:** ready-for-agent

- [ ] manifest 声明 `list_store` 与 `store_clear`（含 inputSchema），`store_clear` 的 `effect` 为 write
- [ ] `list_store` 结果透传（stub 断言返回体未被改写）
- [ ] `store_clear` 默认只清 sweep 中间产物，非 sweep 的分析产物仍在
- [ ] `force:true` 才删除整个 store 目录；`force` 未给时不删整库
- [ ] 删除前桥接子进程已停止，删除后无残留子进程；下一次能力调用重新拉起子进程并成功
- [ ] 无法用参数把删除目标指到 store 目录之外
- [ ] 删除失败（占用/ACL/不可写）返回明确错误，不谎报成功

## Comments

### comment 1
<!-- deck:at_ms=1798652237609 -->

verified

### comment 2
<!-- deck:at_ms=1798652237609 -->

workbench verification: build_ok=true, tests_ok=true; 已在 worktree 内 git merge master（解决 app.rs / bridge.rs / lib.rs 冲突：list_store 与 store_clear 接进 master 的 CallSubject + is_engine_capability 分发，同名前转函数改名 same_name_tool 供 4 个精选能力与 list_store 共用；桥的闸门对象 Wait 改为借 CallSubject，store_clear 停子进程用 Wait::Stop），cargo build + cargo test 全绿（66 项：lib 单测 3、tests/capabilities 10、tests/config 22、tests/protocol 6、tests/store 15、tests/zword_call 10，无告警）。本票 7 条 checklist 全部落地：1) manifest 新增 list_store（effect=read，inputSchema 不额外收紧）与 store_clear（effect=write，additionalProperties:false，只接受 force 布尔、无 path 参数），测试断言 manifest 能力名（现 11 项）与 ParallelPlugin::CAPABILITIES 一一对应；2) list_store 映射上游同名工具，参数与结果原样透传（stub 断言字段集合与 received_arguments 未被改写、next_offset 保留）；3) store_clear 由插件自己在配置解析出的 store 目录里删，默认只删 store 根下 sweep 中间产物（sweep/sweeps 及 sweep-…、sweep_…、sweep.… 派生名），binaries/、index.json 等分析产物保留；4) 只有 force:true 才删整个 store 目录（未给 force 时 store_removed=false 且目录仍在）；5) 删前在桥的串行化闸门临界区内停掉常驻 zword-mcp 子进程（返回体带 engine.stopped/pid/forced_kill；stub 记下 exit 事件），删完不自动重启，下一次能力调用重新拉起并成功（新 pid，force 时并重建 store 目录）；6) 只接受 force 参数，path/store_dir/target 等一律明确拒绝且不删任何东西，另挡住相对路径、文件系统根、等于或包含包内引擎/宿主临时目录的路径（真实路径比对）；7) 占用/ACL/不可写时返回明确错误并说明删了什么、剩下什么，不谎报成功（Windows 用不共享 delete 的句柄占用 sweep 产物触发部分删除）。其它：删除逐顶层项进行并在项间响应取消；配置非法时 8 个引擎/store 能力一律回报配置错误（不静默用默认值，避免删错目录）；无新增第三方依赖，未改 webxui/ 与 pages。未对齐假设（本环境只有 stub 引擎，已在 README「分析库（store）与清理」与代码注释写明，留票 07 用真实引擎核对）：sweep 产物布局为「store 根一层、名字以 sweep 起头」；list_store 的 offset/limit 参数名与 effect=read（取自上游 readOnlyHint）。

