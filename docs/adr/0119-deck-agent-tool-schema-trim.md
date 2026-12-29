# Deck 常驻 Agent 工具 schema 精简

- **Date:** 2026-12-30
- **Status:** accepted
- **Related:** [ADR-0118](0118-resident-tool-schema-trim.md)、[plugins#195](https://github.com/webxxxxx/plugins/issues/195)

## Context

编程模式（`coding`）把 11 个 Deck Agent 工具直接注册为顶层宿主工具：`deck_context`、`deck_issue_list`、`deck_issue_get`、`deck_issue_create`、`deck_issue_patch`、`deck_issue_report`、`deck_map_snapshot`、`deck_map_link`、`deck_map_plan_create`、`deck_work_route`、`deck_probe`（另有 `svcd.services`，不属于 Deck）。

这些工具的模型侧定义来自 `plugins/deck/package/manifest.json` 的 capability `desc` 与 `inputSchema`。Agent 插件在 `plugins/agent/src/plugin/host_tools.rs` 中用 `compose_host_tool_description` 将 `desc` 包装为 `[Deck] …。只读/写操作…；生命周期操作已禁用…`（上限 400 字符），`inputSchema` 原样经校验后传给模型；`readable_host_tool_name` 将 canonical 名转为 `deck_*`。因此本次可压缩的是 manifest 中的描述文本，不能通过删除参数或约束来省 token。

按 `agent-core` 同一字符/token 估算器测量这 11 个 Deck 工具（名称为 `deck_<capability>`，使用 manifest 的 `desc` 与 `inputSchema`）：

- 合计 **3,799 tokens**：顶层 `desc` 553、参数 JSON 3,143、工具名与结构开销 103。
- 参数 JSON 中有大量重复的基础设施字段说明：每个工具都有 `workspace`、`trackerRoot`、`backend`、`sessionId` 四条，共 44 条，仅这些说明文本就约 726 tokens；它们的类型、`maxLength` 与必填规则是准确调用边界，应保留。
- 单工具最大项：`deck_issue_create` 574、`deck_issue_patch` 507、`deck_map_plan_create` 500、`deck_map_link` 343、`deck_issue_list` 320、`deck_issue_get` 317。
- 当前真实宿主（agent 0.41.153，Deck 0.2.44，coding 预设）空会话固定前缀 `context_tokens=10,944`（1,000,000 窗口）。这是本次可直接复测的同环境基线。

现有文本中可去重的内容：`issue_create` 顶层重复列出全部 kind 并说明托管平台字段映射；各 Agent 工具重复解释由宿主自动注入的 `workspace`/`sessionId`、以及由面板带入的 `trackerRoot`；返回值细节和 UI 胶囊说明并非调用前提。`deck_context` 返回的运行时 `HOWTO`/`LOCAL_HOWTO_SUFFIX` 属于工具结果而非请求固定前缀，本次不修改。

## Decision

1. 只精简以下 11 个常驻 Deck Agent 工具的 **描述文本**，工具名、canonical 名、`effect`、参数名、JSON Schema 的 `type`、`required`、`enum`、`minimum`/`maximum`、`minLength`/`maxLength`、`minItems`/`maxItems`、`items`、`additionalProperties` 全部保持不变：
   `context`、`issue_list`、`issue_get`、`issue_create`、`issue_patch`、`issue_report`、`map_snapshot`、`map_link`、`map_plan_create`、`work_route`、`probe`。
2. 顶层 `desc` 保留定位与关键调用规则：
   - `issue_create` 保留 map/spec 与子票的 `parentKey` 关系、地图子票 `label` 要求、bug/issue 分类、本地 `.scratch/<effort>/` 写入且不要手写、托管后端的平台 issue、`parentKey`/`partOf` 写后读回；删除逐项 `Effort/Kind/Type/Part of/Blocked by` 字段映射和兼容调用列表。
   - `issue_patch` 保留整段正文替换的 `bodyDigest`、关规格前实施票非空且全关、同次带 `comment`。
   - `issue_report` 保留开始/切换/完成/释放时上报和 `release=true`；删除胶囊展示描述。
   - `map_plan_create` 保留 `planId` 复用；`map_snapshot` 保留 `detail=thin`；`work_route` 保留默认 24 小时与 `includeStale` 近 30 天；`issue_get` 保留正文/关系/评论与 `parentKey`/`children`。
   - 其余保留用途与关键动作；不重复参数枚举和输出 schema。
3. 删除 11 个目标 `inputSchema` 中 `workspace`、`trackerRoot`、`backend`、`sessionId` 四条重复文字说明，仅保留属性名、类型与约束；四者语义由自描述名称、`deck_context` 和 Agent 运行时处理承载，不改变参数可传性，也不改变宿主注入 `workspace`/`sessionId` 的行为。
4. 不修改非目标 12 个 Deck capability、任何 `outputSchema`、`agent_tools.rs` 运行逻辑、`HOWTO`/`LOCAL_HOWTO_SUFFIX` 文本、Deck 面板代码或 Agent 插件代码。
5. 新增 `plugins/deck/tests/` 下的 manifest schema 结构快照测试：去除描述注解后锁定 11 个目标工具的 `effect` 与完整 `inputSchema` 结构、枚举与范围约束；另测精简文本关键指引与 token 预算。测试去掉 `description` 注解时必须保留 `properties` 下同名参数名。

## Trade-offs

- 11 个工具仍有很大一部分 token 来自不可删除的参数结构（`issue_create` 等工具的枚举、数组项和嵌套对象）；本次目标是去掉重复说明，不通过删约束换 token。
- 删除四个基础设施参数的说明后，模型仍可凭参数名、类型与 Agent 宿主规则正确传参；`deck_context` 继续返回工作区、后端与用法说明。若后续真实模型观察出现 `trackerRoot`/`backend` 误用，可单独恢复短说明，不影响结构契约。
- 本机安装 Deck 0.2.44、源码 manifest/Cargo 为 0.2.45；本轮部署同时把本地 Deck 升级到 0.2.45。

## Verification

- `plugins/deck`：`cargo test --offline`、`node tests/markdown.test.mjs`、`node tests/model.test.mjs`、`node tests/ui-dom.test.mjs`。
- `plugins/agent` 相关 host tool/预设测试（若本地可用）与核心 schema 契约回归；`node tools/size-lint.mjs` 不新增违规；`git diff --check`。
- 同环境真实宿主固定前缀对比：部署前 coding 空会话 = 10,944 tokens；部署 Deck 后复测 coding 空会话，预期下降量与 manifest 11 项 schema 的减少量一致；临时会话删除，active 预设恢复原值。
- 校验 manifest JSON 合法、Deck capability 清单与代码 `CAPABILITIES` 一致；结构快照逐项保留所有 constraints。

## Verification results

- 11 个目标 Deck Agent 工具 schema 估算从 3,799 tokens 降到 2,738 tokens（-1,061，约 27.9%）：顶层 `desc` 553→452（-101），参数 JSON 3,143→2,183（-960），工具名与结构开销 103 不变。删除了 11×4 条基础设施参数说明；各工具 `effect`、参数名、类型、`required`、枚举、范围、嵌套结构和 `additionalProperties` 全部保留。
- 新增 `plugins/deck/tests/resident_agent_tool_schema.rs` 与 `tests/fixtures/resident_agent_tool_schema_structure.json`：去除描述注解后逐项比对 11 个工具的 `effect` 与完整 `inputSchema` 结构；正确保留 `properties` 下同名参数键；检查关键操作指引（`parentKey`/`label`/`bodyDigest`/`comment`/`release=true`/`planId`/`includeStale` 等）、重复参数说明已移除、token 预算。4 项 schema 测试通过。
- `cargo test --offline`（`plugins/deck`）：82 项单元/能力测试与 4 项新增集成测试全部通过。`node tests/markdown.test.mjs`、`node tests/model.test.mjs` 通过。当前 Edge 159 的 `--dump-dom` 对空白页也返回空 stdout（环境限制，与 manifest 改动无关）；使用临时 CDP 驱动跑完 `tests/ui-dom.test.mjs` 的 20 个场景全部通过，原测试文件未修改。
- `plugins/agent` 全量 `cargo test --offline`：201 passed。`node tools/size-lint.mjs` 仅原有 5 项存量违规、无新增；`git diff --check` 通过；manifest JSON 合法，capability 清单与 Rust `CAPABILITIES` 一致。
- 部署 Deck `0.2.45`（PID 11,280），Agent 仍为 `0.41.153`（PID 20,568）。部署脚本实际完成打包、安装和重启并输出“部署完成”，但末尾通用状态探测调用了不存在的 `deck.status` 能力（HTTP 400），命令以退出码 1 结束；`plugin list` 与实际重测确认 Deck 0.2.45 正常运行。此部署脚本探测问题与本次 schema 改动无关。
- 同环境真实宿主：重建 Agent 核心加载新 Deck schema 后，coding 预设临时空会话（1,000,000 窗口）固定前缀从 10,944 降到 **9,883 tokens（-1,061）**，与 manifest 静态差值完全一致。临时会话已删除，active 预设保持原值 `coding`。
