# Agent 预设工具字段改为可搜索的分组多选

- **Date:** 2026-12-30
- **Status:** accepted
- **Related:** [plugins#197](https://github.com/webxxxxx/plugins/issues/197)、[ADR-0117](0117-editable-agent-presets-and-resident-tools.md)、[plugins#194](https://github.com/webxxxxx/plugins/issues/194)、[ADR-0119](0119-deck-agent-tool-schema-trim.md)

## Context

Agent 预设编辑页当前用 4 个逗号分隔文本框维护工具配置（`plugins/agent/package/payload/web/agent.js` 的 `renderPresetForm`）：

- `tool_groups`：`null` 继承插件配置，`[]` 表示全部工具组，非空数组表示仅启用这些组；候选包括内置 `core`/`web` 与宿主工具组（`host_read`、`flow`、插件/服务 id）。
- `host_tools`：`null` 不限制，`[]` 禁用全部宿主工具，非空数组仅允许这些宿主工具；候选是宿主工具目录中的 canonical 名或可读名。
- `resident_host_tools`：`null` 继承插件配置，`[]` 不注册顶层宿主工具，非空数组直接注册这些宿主工具；上限 16，当前编程模式默认 12 个（`svcd.services` + 11 个 Deck Agent 工具）。
- `resident_builtin_tools`：`null` 继承全局策略，`[]` 不额外常驻，非空数组选择要常驻的内置工具；候选来自 `agent_core::deferrable_builtin_tools()`（当前 12 个，含 `web_search`/`web_fetch`）。

这些字段的 UI 用空字符串表示 `null`，用输入 `（空）` 表示显式空数组（`presetListArg`）。该交互无法发现候选、容易拼错名字、截断长列表、看不到最新插件/工具，也不容易正确处理 `null` 与 `[]` 的不同语义。Deck 当前有 23 个 capability，编程模式只选 11 个 Agent 工具；宿主工具目录中已经包含每个工具的 `name`、`display_name`、`plugin`、`plugin_display`、`description`、`permission` 与 `group_names()`，可直接作为选择器数据源，不能继续依赖用户手输。

## Decision

### 1. 四个字段统一为“三态模式 + 可搜索分组多选”

- 模式明确区分继承/不限制、显式空语义、自定义选择；只有自定义模式显示选择器。
- 自定义模式用可搜索输入、按来源插件（宿主工具）或内置组（core/web）分组的结果列表、可删除徽标（chip）组成。
- 分类与空值语义不变：
  - `tool_groups`：继承 / 全部工具组 / 仅所选；
  - `host_tools`：不限制 / 禁用全部宿主工具 / 仅允许所选；
  - `resident_host_tools`：继承插件配置 / 不使用顶层宿主工具 / 自选；
  - `resident_builtin_tools`：继承全局策略 / 不额外常驻 / 自选。
- 自定义模式至少选一个；`tool_groups` 尤其不能让“仅所选但为空”被误保存成 `[]` 后变成“全部”。保存前统一校验，超过 `resident_host_tools` 16 个上限时阻止保存。
- 提供“全选本组当前项”快捷操作，但**持久化仍是具体工具/组 id 数组**，不保存插件级常驻开关。插件升级新增工具不会自动进入预设。

### 2. 候选由后端只读接口提供

新增 Agent 只读 capability `preset_tool_options`（无参数），从当前宿主工具目录读取候选并返回：

- `host_tools`：每个工具含 canonical `id`、可读 `label`、来源插件 `group`/`group_label`、只读标记与描述；
- `tool_groups`：`core`、`web` 与从宿主目录派生的组（`host_read`、`flow`、插件/服务 id），含 id 和人类可读说明；
- `builtin_tools`：`deferrable_builtin_tools()` 的每个内置工具，附 core/web 分组；
- `host_tool_limit`（16）、`host_catalog_available` 与 `warnings`。

候选不按当前 active 预设自己的 `tool_groups`/`host_tools` 过滤，否则编辑预设时看不到“解除筛选后可选的工具”。宿主目录未加载或全局关闭宿主工具时，返回内置候选与警告，不阻断预设编辑。

**候选列表不得写死插件或工具名。** 前端只固定四个字段的名称、模式和文案，具体工具、来源插件、插件显示名和工具组均来自每次读取的宿主目录；新增插件注册 capability 后无需改 Agent UI 就会出现在对应分组中。编程模式默认值仍显式列已知 Deck 工具，但新插件工具只进入候选供用户选择，不自动常驻进已有预设。

前端把该接口与现有 `presets_list` 一起加载；候选为空、失败或仍有未知已选值时，保留已有字符串为徽标并标识不可用，不用静默丢弃。

### 3. 持久化兼容与值格式

- `preset_save`/`presets_list` 字段结构和运行解析不变；继续接受 canonical 与可读名。
- 已有预设字符串原样显示为选中徽标；匹配候选后展示可读标签。用户新增宿主工具时写入 canonical 名，删除按选项的全部别名精确移除；未触碰的旧值不强制改写。
- 内置工具写入名称；工具组写入组 id。未知值保留并显示为不可用，允许用户手动移除。
- 现有 `standard`/`coding` 默认值、继承/空数组语义、16 个上限与真实宿主注入 `workspace`/`sessionId` 的行为不变。

### 4. 模块与边界

- 新增 `plugins/agent/package/payload/web/agent-preset-tools.js` 承载选择器组件；`agent.js` 只负责传值、挂载和保存。不得突破 `agent.js` 既有 9,919 行基线。
- 新增必要样式到 `agent.css`，含暗色主题与移动端布局；不引第三方依赖。
- 不改宿主工具目录加载规则、工具 schema、审批或调用行为；本需求只改变预设编辑 UI 与为 UI 提供候选的只读接口。

## Verification

- Agent 插件测试：`preset_tool_options` 返回内置候选、工具组、按来源分组的宿主候选与上限，目录不可用时仍返回内置候选/警告；manifest capability 集合与 `CAPABILITIES` 一致。
- UI DOM 测试：三态模式、继承/空数组/数组回填，搜索过滤、添加、删除、分组全选，未知旧值保留，校验空自定义和 16 上限，保存参数精确为 `null`/`[]`/名称数组；使用一个不在 Deck/svcd 清单内的虚拟新插件验证候选项来自数据而非前端硬编码。
- `cargo test --offline`（`plugins/agent`）、Node 语法检查、`node tools/size-lint.mjs`、`git diff --check`。
- 本地部署 Agent 后验证 `preset_tool_options` 可调用，设置页实际加载；确认 `agent.js` 行数不超过基线。

## Verification results

- `preset_tool_options` 已作为只读 capability 加入 manifest、`CAPABILITIES` 与 dispatch。Rust 测试覆盖：无宿主时返回内置/组候选与警告；mock 宿主返回任意来源（测试用 `demo` 新插件）的工具、插件显示名、只读标记、工具组及 `flow`/`host_read`，并按来源分组。
- `plugins/agent`：`cargo test --offline` **203 passed**（含新增的 2 项选项接口测试与 schema/manifest 一致性测试）。
- 新增/更新的两个 UI DOM 场景通过（用临时 CDP 驱动真实 headless Edge）：四种字段的 `null`/`[]`/自定义数组回填，搜索添加、按来源全选当前项、徽标删除、未知旧值保留并标不可用、空自定义阻止保存、16 个上限禁用继续添加并保留 16 项保存，以及一个虚拟 `acme` 插件自动出现在工具组/宿主工具候选中。原测试脚本在当前 Edge 159 下 `--dump-dom` 空输出，故通过临时 CDP 驱动运行；测试文件未改 runner。
- 额外设置场景回归通过：session model selector、extension settings、host tools settings、MCP top_level、mobile layout。另行发现的既有 `ui-dom general suggestion setting test` 文案断言（期待“工具仍正常注册”）与当前卡片文案不一致，与本改动无关，未改该断言。
- 实机部署 `agent 0.41.153`（PID `13844`）：调用 `agent.preset_tool_options` 返回 `host_catalog_available=true`、`host_tool_limit=16`、`builtin_tools=12`、无警告；宿主候选共 244 个并按真实来源分组（`webxui` 143、`svcd` 46、`deck` 23 等），证明候选来自实时目录而非前端写死。
- `agent.js` 从 9,919 行降到 9,904 行；新模块 449 行。`node tools/size-lint.mjs` 仍仅原有 5 项存量违规、无新增；`git diff --check` 通过；前端 JS 语法检查通过。
