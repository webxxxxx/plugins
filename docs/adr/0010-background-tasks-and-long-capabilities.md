# 插件后台任务与长能力：SDK 后台运行时、结果/通知与重启语义

## Status

Accepted（2026-12-26，S2 前置 spike；workbench 主线接线前的最小实现）。

## Context

插件默认是前台协议进程：`serve` 读 stdin 上的 JSON-RPC，能力调用在 worker 池里执行；`Plugin` 用 `&mut self` 把调用串行在一把锁后。真实插件（尤其 webxui 的 workbench 模块）需要**页面关闭时仍运行**的后台职责：自动 resolver、按会话轮询审批、对账、git 变更集提交，以及发布/构建这类超过 30s 预算的长任务。`on_pause` 回调也不能被长调用堵死。

SDK 已有 `ParallelPlugin`/`serve_parallel`、`Peer`（插件调宿主能力）、`emit`（通知宿主镜像给 UI）与 `Context::cancel`，但没有「后台任务」这一层：任务不留状态、重启后不知道上次做到哪、不能按幂等键去重、长能力只能占用能力调用线程。

## Decision

1. **SDK 提供 `BackgroundRuntime`**（`svcd_plugin::background`）：
   - 在插件 `main` 里、`serve` 之前用 `BackgroundRuntime::new(&context)` 创建，`spawn(kind, idempotency_key, work)` 启动独立线程；任务不占协议 reader/worker 池。
   - 服务停止由 `Context::cancel()` 广播；任务通过 `TaskContext::cancel`（`is_cancelled` / `sleep`）协作退出。宿主仍会在进程停止后 10s 强杀；不依赖任务在退出前收尾。
   - 默认并发上限 4（`with_limit` 可调）；超限 `spawn` 返回错误，不排队。终态历史最多保留 200 条。
2. **异步能力契约（长任务）**：长能力不应在能力调用线程里同步做。能力应立即返回 `{ "accepted": true, "task_id": "..." , "state": "running" }`；实际工作在后台任务完成。这样宿主 30s 调用预算不会切掉长任务，也不阻塞同插件其他能力（含 `on_pause` 回调）——插件应使用 `serve_parallel`/`ParallelPlugin`，或让能力只做短动作后立刻返回。
3. **持久化与重启**：任务记录原子写到 `<plugin>/data/background-tasks.json`（临时文件 + rename）。插件重启/崩溃后再次创建运行时，旧的 `running` 任务标为 `interrupted`（带原因）；`completed`/`failed`/`cancelled` 保留结果。`idempotency_key` 同 kind + key 在 `running`/`completed` 时返回原任务（不重复执行），`failed`/`interrupted`/`cancelled` 允许重试新建。
4. **完成通知与 flow/UI**：任务进入终态时 `emit("background/task", <任务信息>)`；宿主把它镜像给该插件的 UI 订阅者（SSE/WS）。要唤醒 flow，任务在其闭包里用 `Peer::call("svcd", "flow_run_signal", ...)`（webxui 的桥权限由宿主权限模型 S1 授权）；`on_pause` 反向回调仍是 flow → 工作台能力的轻量调用，不得做长 IO/LLM。
5. **取消**：`cancel(id)` 发出任务级取消信号；协作退出的任务状态变 `cancelled`（未退出的保持 `running`，由并发上限约束）。`wait(id, timeout)`/`get`/`list` 提供状态查询（测试与运维/插件自检用）。
6. **状态查询面**：后台任务状态在 SDK 层可查（`get`/`list`/`wait`）并落盘；本 spike 不新增宿主管理工具。workbench 主线可在 `wb_*` 能力里暴露任务视图与审计。

## Consequences

- 插件无需自己搭线程池/状态文件即可承载后台职责；长任务与协议循环解耦，`on_pause` 与普通能力在并行服务下互不阻塞。
- 重启语义是「旧 running → interrupted」；自动恢复/续跑由业务层根据任务记录决定（例如 workbench 启动时对账后重试），SDK 不自动重放闭包。
- 持久化是每插件一个 JSON 文件（上限 200 条）；写入失败只记日志、不改变已完成的内存状态；数据目录由宿主（`SVCD_PLUGIN_DIR/data`）管理。
- 新增 serde 依赖（derive）到 SDK；template 的 vendored SDK 副本需要随主线同步（本 spike 未改模板副本）。
- 限制：任务闭包不跨进程迁移；进程崩溃时正在运行的任务只能标 interrupted；`ParallelPlugin` 的并发安全由插件自己保证（内部锁/分离资源）；`cancel` 是协作式的。

## 后续接线（不在本 spike）

- webxui workbench 模块启动时创建 `BackgroundRuntime`，注册自动 resolver、审批轮询、对账、git 提交、发布/构建任务的常驻/异步任务；长能力按第 2 条返回 accepted + task_id。
- workbench 的 `wb_*` 能力暴露任务状态与审计；`main` 改为 `serve_parallel`（或把长工作全部移入后台任务）。
- flow 完成信号由任务闭包调 `svcd.flow_run_signal`（需 S1 权限与 S3 发布/事件契约），UI 由宿主镜像 `background/task` 或聚合事件刷新。

## 修订（2026-12-26）：当前接线状态

- webxui workbench 已用 `BackgroundRuntime` 承载 approval-watch、reindex 等任务；`wb_*` 已暴露任务视图。
- webxui `main` 仍是 `serve(context, App)`，不是 `serve_parallel`；宿主调用作业只改变调用方等待方式，不解除 `Plugin` 单锁。`publish`/`publish_app`/`publish_workspace` 已改为 `{accepted:true, task_id}`，在 BackgroundRuntime 的隔离快照里执行（独立导出目录/缓存；共享 Engine worker 池），页面经 `wb_tasks_get` 轮询；同一应用/工作区并发提交复用运行中的任务，发布任务不可中途取消；`export_site` 等其余长能力仍同步执行。
