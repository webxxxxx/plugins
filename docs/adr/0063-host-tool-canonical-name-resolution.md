# ADR-0063：搜索模式下宿主工具 canonical 名自动解析

- 状态：Accepted（2026-12-27；实施票 [#160](https://github.com/webxxxxx/plugins/issues/160)）
- 关联：ADR-0043（batch 元工具）、`plugins/agent/core/src/session/{tools,batch}.rs`、`plugins/agent/core/src/tools/catalog.rs`

## 背景

开发会话里模型通过 `batch` 调用 `webxui.wb_releases_list` / `webxui.wb_artifact_get`，返回 `kind:"unknown"`：“未知工具……宿主能力请先调用 tools_search 搜索 canonical/可读名，再用 tools_call 调用”。batch 本身成功返回，不是执行或权限失败。

## 事实

- 宿主工具处于 `host_tool_loading: "search"` 模式时，目录条目 `webxui.wb_releases_list` 只在 `tools_call` 后可执行；直接顶层工具只暴露 `tools_search` / `tools_describe` / `tools_call`。
- `resolve_tool_call` 只在 `deps.tools`、top-level 与已加载 deferred 工具里查找名字，找不到就返回 unknown；不查统一工具目录。`batch` 子调用复用 `resolve_tool_call`，所以把宿主能力 canonical 名作为 `name` 时同样 unknown。
- `tools_call` 的 `permission_for` 已按目标条目的权限判定；`tools_call` 的 `applies_to` 与 `execute` 已做工作区/白名单/只读/禁用校验。把 canonical 名解析成 `tools_call` 调用可复用同一套规则。
- `tools_search` 结果里 `name` 是 `webxui.wb_releases_list`，`display_name` 是 `webxui_wb_releases_list`；模型容易误把 `name` 当顶层工具名。

## 决策

1. `ToolCatalog` 增加 `has_entry(name)`（按 canonical 或 display_name 匹配）；`resolve_tool_call` 在直接查找失败后，若目录存在该条目且 `tools_call` 已注册，则把本次调用改写为有效调用 `tools_call { name, arguments }`，权限/并发判定按 `tools_call` 的目标参数执行。
2. `ResolvedToolCall::Ready` 返回有效 `ToolCall`；生命周期、审批、审计与执行都使用有效调用（tool_name 为 `tools_call`，id 保持原子调用 id），模型看到的 assistant 调用名与 batch 子结果 `name` 仍保留原 canonical 名。
3. 不绕过目录权限：`tools_call` 执行时继续做 `find` / `check_entry` / `ensure_workspace` / 只读与禁用校验；未知名称仍返回原 unknown 提示。
4. 回归测试：搜索模式下直接调用 `webxui.list_pages` 与在 `batch` 子调用里写该 canonical 名都能命中宿主工具并返回结果；顶层工具列表仍不暴露宿主能力。

## 取舍

- `tools_call` 的 `is_concurrency_safe` 默认 false，fallback 到 tools_call 的批量读会串行执行；优先保证权限与审批语义一致，后续可单独为只读目标优化并发。
- 调用事件/审计的工具名会记为 `tools_call`（审批与 webxui 规则已按代理入口处理），原始 capability 名仍保存在参数里。

## Implementation

- 实施分支 `fix/160`；`ToolCatalog::has_entry`、`ResolvedToolCall::Ready` 增加有效 `call`；`resolve_tool_call` 直接查找失败时调用 `catalog_proxy_call` 生成 `tools_call {name, arguments}` 有效调用；`tools.rs` 与 `batch.rs` 使用有效调用做授权、执行与审计，batch 子结果仍用原 `name`。
- 测试：`host_tool_loading.rs` 增加搜索模式顶层 canonical 调用与 batch 子调用两个用例；测试 helper 传入 `with_tool_catalog`。

## Verification

- agent-core 全量 `cargo test` **passed**（lib 37、host_tool_loading 7 passed（含新增 2 个用例）、batch 6 等）；`cargo test --test host_tool_loading` 7 passed。
- 待部署后真实宿主验证 batch 子调用 `webxui.wb_releases_list` 可直接返回结果。

