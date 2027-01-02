---
id: 06-tools-call-batch-state-recent-manifest-capabilities-drift
title: 能力面：tools / call / 插件侧 batch + state recent + manifest capabilities 与 drift 测试
status: closed
labels: [ready-for-agent]
blocked_by: [4]
part_of: deckcraft-req-0001/spec
---

# 能力面：tools / call / 插件侧 batch + state recent + manifest capabilities 与 drift 测试

## 范围

在桥地基（票 `4`）上落地能力面：桥 3 项 + `state` 的 `recent` 语义 + manifest capabilities 同步与 drift 测试。薄封装清单由票 `7` 的 headless 实测裁定，本票先把「任意工具都可达」这件事做全。

1. **`tools`**（`effect: read`）：调用上游 `tools/list`，返回名称 / 描述 / inputSchema。
2. **`call`**（`effect: write`）：通用透传 `{tool, arguments?, timeout_ms?}` → 上游 `tools/call`；上游自己的 `batch` 走这里；**未知工具名**先交叉校验 `tools`，报错并列出近似候选。
3. **插件侧 `batch`**（`effect: write`）：一次会话内**按顺序串行**转发最多 **256** 步，逐项返回 `{index, tool, ok, result|error}`；**非原子**；`continueOnError` 默认 `true`；**超过 256 项直接报错、不静默截断**；`continueOnError=false` 时短路并回填 `stoppedAt`；部分失败时逐项标出失败项序号 / 能力 / 错误。
   - 注意：上游 `batch` 语义是「遇到第一个错误就停」，与插件侧 `batch` **不同义**，二者不可混用；插件侧 `batch` 的 `tool` 指向上游工具名（含上游 `batch` 也只能经 `call` 调用）。
4. **`state` 的 `recent`**：`open_presentation` / `save_presentation` / `new_presentation` 成功后，把「最近文稿」记进后端 `state` 的 `recent`：`{path, opened_at, root}`，最多 **20** 条、按时间倒序、同 `path` + `root` **去重置顶**；**只存路径与时间，不存文稿内容**。`state` 写失败只打日志并在**返回体里带 `stateWarning`**，主能力照常成功；`state.json` 缺失或损坏时读作空列表并重建，条目字段缺失则跳过该条。
5. **manifest capabilities 同步**：`package/manifest.json` 的 `capabilities` 与实现逐项一致（名 / `effect` / `inputSchema`），**drift 测试盯着**；`effect` 标注按 spec §1（`tools` / `list_commands` / `inspect_document` / `inspect_slide` / `list_presentations` / `render_slide` / `screenshot` / `agent_folders` 为 `read`；`state` / `bootstrap` 按模板原样；其余含 `call` / `batch` 与所有写类薄封装为 `write`）。
6. **`inputSchema` 静态镜像**：每个能力按上游实际 schema 写静态镜像进 manifest（agent 不用先调 `tools` 就知道参数），运行期仍以 `tools` 的返回为准；上游 `run_command` 的 `params` 结构由 `list_commands` / `deckcraft-cli describe <COMMAND>` 的文档说明。
7. 模板 `ping` / `state` / `bootstrap` 原样保留；不暴露 CLI 子命令面（`commands` / `describe` / `run` / `render` 都被 MCP 覆盖，避免两条入口行为漂移）。

## 明确不做

- 不做 26 个薄封装（票 `7`，按 headless 实测裁定；本票不预设清单）。
- 不做插件侧越界判定、不做 WebASM 与 `state` 的桥接、不建 `webxui/pages`。
- 不建表、不改 `bootstrap`；不引入新依赖。

## 验收标准（`cargo test` / `cargo build`）

1. `tools` 返回上游 27 个工具（名 / 描述 / inputSchema）。
2. `call` 能透传任意工具（含上游 `batch` 与无头不可用的窗口专属工具）；未知工具名报错并列出近似候选。
3. 插件侧 `batch`：串行执行多步并逐项返回；`continueOnError=true` 部分失败不中断并标出失败项；`continueOnError=false` 短路且回填 `stoppedAt`；>256 项直接报错不静默截断（均为单测）。
4. `state` 的 `recent`：写入、20 条上限、时间倒序、同 `path`+`root` 去重置顶、损坏 `state.json` 读作空列表并重建、字段缺失条目跳过、写失败时带 `stateWarning` 且主能力仍成功。
5. **drift 测试**：manifest `capabilities` 的名字集合、每项 `effect`、每项 `inputSchema` 与实现注册表逐项一致（增删任一能力而不改 manifest 时测试必须红）。
6. 模板 `ping` / `state` / `bootstrap` 仍可用；`cargo test` / `cargo build` 全绿。

## 依赖

`4`（配置解析、上游会话、错误语义与 blob 写出是能力面的地基）。

## 验证方式

`cargo test` + `cargo build`；单测覆盖 `tools` / `call` / `batch` / `recent` / drift；真实无头会话的端到端实测在票 `7` 做（本票单测可用假 CLI 桩，但 `tools` 返回 27 个工具这条需一次真实会话核对）。

## Comments

### comment 1
<!-- deck:at_ms=1798864577028 -->

完成并验证（commits 36c98b8 + baf9934）。改动：src/plugin.rs 落地 tools（上游 tools/list，返回 {ok,count,tools}）、call（{tool,arguments?,timeout_ms?} 透传，未知工具名先交叉校验 tools 并给近似候选，timeout_ms 1..300000 校验）、插件侧 batch（一次会话内串行转发最多 256 步、逐项 {index,tool,ok,result|error}、非原子并在返回体标注、continueOnError 默认 true / false 时短路并回填 stoppedAt、>256 项直接报错不静默截断、拒绝把插件侧能力作为步骤）；state 的 recent（open/save/new_presentation 成功后 upsert {path,opened_at,root}，最多 20 条、倒序、同 path+root 去重置顶，只存路径与时间；state.json 损坏读作空列表并重建，字段缺失条目跳过；state 写失败只打日志并在返回体带 stateWarning，主能力仍成功；batch 路径同样记 recent）；src/state.rs 提供 recent 模型；package/manifest.json 的 capabilities 与 Plugin::CAPABILITIES 同步（本票阶段 6 项，票 7 起 30 项）并附 inputSchema 静态镜像。测试：tests/capabilities_contract.rs 20、tests/state_contract.rs 19、tests/manifest_contract.rs 10（含 drift 测试：manifest capabilities ↔ Plugin::CAPABILITIES 名字集合逐项一致、每项有 inputSchema 与 read/write effect、模板三项 effect 不变、manifest 不声明 config/configSchema/configCheck/modes）。验证：cargo test → 141 passed / 0 failed；cargo build 通过。证据见 docs/acceptance-0.1.0.md §3 §4。
