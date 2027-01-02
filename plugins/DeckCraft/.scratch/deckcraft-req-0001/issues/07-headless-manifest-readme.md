---
id: 07-headless-manifest-readme
title: headless 实测裁定薄封装清单 + 能力落地 manifest/README + 端到端链路与验收记录
status: closed
labels: [ready-for-agent]
blocked_by: [6]
part_of: deckcraft-req-0001/spec
---

# headless 实测裁定薄封装清单 + 能力落地 manifest/README + 端到端链路与验收记录

## 范围

**headless 实测是薄封装清单的唯一裁判**（操作员授权 `impl-volunteers`）。本票用真实无头会话裁定 26 个候选工具哪些能做同名薄封装，并把结论落进 manifest、README 与验收记录。

1. **实测**：起真实无头会话（插件自带 `payload/bin/deckcraft-cli` + 独立 automation 读/写根 + `--headless`），逐个调用 26 个候选工具并记录返回值或报错**原文**：
   `list_commands`、`run_command`、`new_presentation`、`open_presentation`、`save_presentation`、`export`、`inspect_document`、`inspect_slide`、`list_presentations`、`render_slide`、`add_slide`、`go_to_slide`、`add_shape`、`add_text_box`、`set_text`、`insert_picture`、`insert_table`、`insert_chart`、`select`、`pointer`、`select_tool`、`key`、`type_text`、`screenshot`、`call_app`、`agent_folders`。
2. **薄封装落地**：跑通的做同名薄封装 —— 参数就是上游同名工具的参数（**不再套 `{tool, arguments}`**），`inputSchema` 静态镜像上游实际 schema；跑不通的**不做包装**，保留经 `call` 的可达性（`call` 报什么就透传什么），并在 README 能力表逐项标注「需要桌面窗口，无头不可用」及替代路径（例如 `render_slide` 出图、`export` 出 PDF/PNG）。
3. **同名冲突**：上游第 27 个工具 `batch` 与插件侧 `batch` 同名 → **不做薄封装**，只能经 `call` 调用（与 WordCraft 处理同名 `batch` 的先例一致）。
4. **能力计数上限 32 项**（3 模板 + 3 桥 + 26 薄封装），不得超出；manifest `capabilities` 与实现逐项同步，`effect` 按 spec §1 标注，drift 测试保持绿。
5. **端到端链路（验收走一遍）**：`tools` 看面上有什么 → `new_presentation` → `add_slide` → `add_text_box` / `set_text` → `insert_table` / `insert_chart` → `save_presentation` → `export` PDF/PNG → `open_presentation` → `inspect_document`；核对 `state` 的 `recent` 在 `new/open/save` 后更新且 ≤20 条、去重置顶生效。
6. **验收记录**（工作区内的一个文件，由本票决定落地位置并把路径写进 README）：至少含 —— 每个候选工具的实测结论与报错原文；上游 MCP **协议版本字符串**；26 个工具的**实际参数 schema** 来源（`tools` 输出与 `deckcraft-cli describe <COMMAND>`）；哪些工具无头不可用及替代路径；端到端链路的实际调用记录。
7. README 能力表与 manifest capabilities 必须与实测结论**逐项一致**（能力表含无头可用性标注）。

## 明确不做

- 不连桌面窗口、不做窗口专属工具的插件侧模拟或降级实现（跑不通就只留 `call` + 文档标注）。
- 不为了让工具跑通而扩大权限（不加插件侧越界判定、不放开根限制）。
- 不改上游版本（仍钉 v0.21.0）。

## 验收标准

1. 26 个候选逐个有实测结论（成功或报错原文），写进验收记录。
2. manifest `capabilities` 与 README 能力表逐项一致，跑不通的工具在 README 有「无头不可用 + 替代路径」标注；drift 测试绿；能力总数 ≤32。
3. 端到端链路在读写根内跑通，PDF/PNG 能导出，`inspect_document` 能校验结构；`recent` 语义核对通过。
4. `call` 仍能触达全部 27 个上游工具（含无头不可用的窗口专属工具与上游 `batch`），报错原样透传且可读。
5. `cargo test` / `cargo build` 全绿。

## 依赖

`6`（`tools` / `call` / `batch` / manifest capabilities 同步与 drift 测试）。真实实测还依赖票 `2` 落位的 `deckcraft-cli`。

## 验证方式

真实无头会话逐工具实测 + 端到端链路实跑，记录写进验收记录；`cargo test` / `cargo build` 回归；manifest 与 README 对照检查。

## 开发期需注意的风险

- `render_slide` 在 spec 里 `effect` 定为 `read`：若实测发现它必须向写根写文件（而不是只写 temp），该 `effect` 需要按实际行为复核，并同步改 README 与 spec 注释，不得留不一致。
- 窗口专属工具（预期 `screenshot` / `call_app`）的报错文本以实测为准，README 里写实测原文而不是转述。
- `select` / `pointer` / `select_tool` / `key` / `type_text` 是「与 UI 相同的选择/鼠标/键盘路径」，无头下可能部分可用、部分报错，必须逐个实测，不按组一刀切。

## Comments

### comment 1
<!-- deck:at_ms=1798864585755 -->

完成并验证（commits baf9934 + 84f88d4）。改动：新增 scripts/headless_probe.py 作为可重跑的实测工具（起真实无头会话、按上游 inputSchema 取参、逐候选记录返回原文）；实测结论落地：WRAPPER_TOOLS 24 个薄封装（26 候选减去 screenshot 与 call_app）、HEADLESS_UNAVAILABLE_TOOLS = [screenshot, call_app]、Plugin::CAPABILITIES 30 项（3 模板 + 3 桥 + 24 薄封装，上限 32）、manifest capabilities 与实现逐项一致（inputSchema 取自真实 tools/list 的静态镜像）、README 能力表按实测逐项标注无头可用性与替代路径。真实实测证据（deckcraft-cli 0.21.0，package/payload/bin/deckcraft-cli.exe，--headless + 独立 automation 读写根）：initialize 协商协议版本 2025-06-18；tools/list 报 27 个工具；26 候选逐个结论见 docs/acceptance-0.1.0.md §3 表格（24 可用：list_commands/run_command/new_presentation/open_presentation/save_presentation/export/inspect_document/inspect_slide/list_presentations/render_slide/add_slide/go_to_slide/add_shape/add_text_box/set_text/insert_picture/insert_table/insert_chart/select/pointer/select_tool/key/type_text/agent_folders；2 无头不可用，报错原文：screenshot → "screenshot: it needs the open DeckCraft window: open DeckCraft with AI agents on (ArtCraft Launcher › Settings › AI agents) and run `deckcraft-cli mcp` without --headless. Use render_slide to see a slide headlessly."；call_app → "`app.info`: it needs the open DeckCraft window: …"）；render_slide 只回 PNG 内容块、不写写根，故 effect: read 成立（票面风险项已核实）；端到端链路在读写根内实跑通过（tests/e2e_real_cli.rs：tools → new_presentation → add_slide → add_text_box → set_text → insert_table → insert_chart → save_presentation(相对路径按写根解析) → export PDF(%PDF 开头)/PNG(PNG 魔数) → 把 pptx 放进读根后 open_presentation(slides>=2) → inspect_document；另有越界写被上游拒绝且不落盘、call 透传两个窗口专属工具的真实报错、recent 在 new/open/save 后更新且去重置顶 ≤20 条）；call 仍可达全部 27 个上游工具（含上游自己的 batch 与两个窗口专属工具）。验证：cargo test → 141 passed / 0 failed（wrappers_contract 13、capabilities_contract 20、e2e_real_cli 6、manifest_contract 10）；cargo build 通过。证据见 docs/acceptance-0.1.0.md §3。
