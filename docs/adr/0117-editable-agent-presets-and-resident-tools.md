# Agent 预置可编辑与编程模式顶层内置工具

- **Date:** 2026-12-30
- **Status:** accepted
- **Related:** [plugins#193](https://github.com/webxxxxx/plugins/issues/193)、[ADR-0116](0116-agent-context-budget-batch2.md)

## Context

`plugins/agent` 的 Agent 预设由 `Preset` 表示：`standard`（Standard）与 `coding`（编程模式）是 `standard_preset()` / `coding_preset()` 生成的内置预设，自定义预设持久化在 `data/presets.json` 的 `PresetState.presets`。

当前事实：

- `preset_save` 对 `id=standard` 或 `id=coding` 直接返回“内置预设不能修改”；`preset_delete` 返回“内置预设不能删除”。
- 设置页 `renderPresetsTab` 只给 `!preset.builtin` 显示“编辑预设”，内置预设没有编辑入口，也没有恢复初始值入口。
- `PresetState` 只保存自定义预设，`find_preset` 对内置 id 总是返回硬编码默认值，内置预设没有覆盖存储。
- #191 后，工具目录存在且 `host_tool_loading` 非 `upfront` 时，内置 `read_file`、`write_file`、`edit_file`、`grep`、`glob`、`exec`、`batch`、`subagent`、`jobs`、`session_note`、`web_search`、`web_fetch` 默认按需加载；正常开发场景会为常用内置编程工具引入额外搜索轮次和截断风险。
- 编程模式当前只通过 `resident_host_tools` 置顶 `svcd.services` 与 Deck 宿主工具，没有控制内置工具常驻的预设字段。

## Decision

### 1. 内置预设允许编辑覆盖与恢复初始值

- `PresetState.presets` 允许保存 `id=standard` / `id=coding` 的覆盖记录；`find_preset` 先查 `state.presets`，未命中再回退内置默认。
- `preset_save` 不再拒绝内置 id；覆盖保存与自定义预设使用同一校验和持久化路径。内置预设仍不允许删除（避免误丢 Standard / 编程模式入口）。
- `presets_list` 返回两个内置预设的**生效值**，并附带 `customized: true|false`；自定义预设 `customized=false`。`active` 仍按 `PresetState.active`。
- 新增 `preset_reset {id}`：仅支持 `standard`/`coding`，删除对应覆盖记录；若该预设当前 active，则按初始定义重建当前核心并恢复会话，否则只保存状态。
- 设置页所有预设行都显示“编辑预设”；内置预设被覆盖后显示“恢复初始预设”；删除按钮仍只对自定义预设显示。

### 2. 预设新增顶层内置工具字段

- `Preset` 新增 `resident_builtin_tools: Option<Vec<String>>`（serde 默认 None）。None 沿用当前全局内置工具加载策略；Some 列表中的内置工具即使处于搜索/延迟模式也保持顶层常驻，空列表表示不额外常驻。
- `CoreConfig` / `SessionDeps` 新增同名列表；`build_core` 把预设列表传入核心。核心的 `available_specs` 对内置工具做延迟判断时排除常驻列表；目录只列出实际被延迟的内置工具；非原生 Chat Completions fallback 同样保留常驻内置工具。
- `preset_save` 校验 `resident_builtin_tools` 名字必须来自 `agent_core::deferrable_builtin_tools()`，最多不设独立条数上限但只允许内置可延迟工具集合。
- 编程模式默认 `resident_builtin_tools = ["read_file","write_file","edit_file","grep","glob","exec","batch","session_note","subagent","jobs"]`，让常用开发工具常驻顶层；`web_search` / `web_fetch` 保持按需。Standard 维持 None 继承全局策略。
- 设置页预设表单新增“顶层内置工具”输入，使用现有逗号分隔/`（空）`/留空语义，保存到 `resident_builtin_tools`。

## Deletions / cleanup

- 删除 `preset_save` 的“内置预设不能修改”拒绝分支；保留 `preset_delete` 的内置保护。
- 不删除现有内置预设默认定义；内置覆盖与默认值并存，便于 reset。

## Verification

- core 测试：配置常驻内置工具时，非原生与原生延迟模式下这些工具均不被 `defer_loading`/不进入待搜索目录，其余内置工具仍按需；目录只列出实际延迟项。
- 插件测试：`preset_save` 可覆盖 standard/coding 并持久化，`presets_list` 返回 customized，`preset_reset` 恢复默认并处理 active 重建；编程模式默认顶层内置工具包含 10 个开发工具；未知内置名被拒绝；内置预设删除仍被拒绝。
- 设置页 DOM 测试：内置预设显示编辑按钮；编程模式编辑表单含“顶层内置工具”并正确回传；自定义预设原有字段行为不变；内置覆盖后显示恢复按钮。
- `node tools/size-lint.mjs` 不新增违规；`git diff --check`；`plugins/agent` 与 core 测试；真实宿主部署验证。

## Verification results

- `plugins/agent/core`：lib 67 项与 `native_deferred` 5 项（含常驻内置工具）及本轮相关集成目标通过；`plugins/agent`：**201 passed**（含内置预设覆盖持久化、未知内置工具拒绝、active 预置 reset 重建、编程模式默认 10 个顶层内置工具）。
- 设置页 DOM：临时 CDP 驱动在真实 headless Edge 中执行 `ui-dom preset tool filters` 场景通过，确认内置编程模式显示“编辑预设”和“恢复初始预设”、自定义预设表单包含“顶层内置工具”并正确提交。
- 真实宿主部署 `agent 0.41.153`（PID 6992）；`presets_list` 返回 `standard` / `coding` 均为 `builtin=true, customized=false`，`coding.resident_builtin_tools = read_file,write_file,edit_file,grep,glob,exec,batch,session_note,subagent,jobs`。
- `node tools/size-lint.mjs`：既有 5 项存量违规未变化（agent.js 保持 9919 行基线）；`git diff --check` 通过。
