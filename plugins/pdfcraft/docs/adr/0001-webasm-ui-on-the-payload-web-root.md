# ADR 0001：WebASM 站占 `payload/web` 根、自带 UI 下跳过 Vite、不传 `--compact`、只做精选薄封装

- 状态：已采纳（实施于需求 `req-0001` / effort `pdfcraft-req-0001`）
- 日期：2027-01-02
- 相关：`README.md`、`GLOSSARY.md`、`package/manifest.json`、`build.sh`、`scripts/prepare_payload.py`、`scripts/prebuild_mirror.py`、`prebuild.json`

本文件记录四个相互咬合的决定。它们单独看都只是「实现细节」，合起来决定了这个插件的形状，改任一条都会牵连另外几条。

## 1. 上游 WebASM 静态站摊平进 `package/payload/web` 根

**背景。** 上游发布物里有一份 WebASM 静态站 `pdfcraft-web-0.23.2.zip`，浏览器内纯前端，可以本地打开/保存/导出 PDF。需求要求「把 webasm 作为 ui 入口」，参考 DeckCraft 之类的先例。

**决定。** 把该 zip 摊平到 `package/payload/web/` 根，入口就是 `package/payload/web/index.html`，manifest 声明 `ui = {"type": "web", "entry": "index.html"}`。

**为什么不是子目录。** 宿主打开插件界面时会往页面注入 `<base href="/plugin-ui/<id>/<token>/">`，站内资源引用（`./pdfcraft-web-*.js`、`./pdfcraft-web-*_bg.wasm` 等）都相对这个 base 解析。站若放在 `package/payload/web/site/` 之类子目录，入口与所有资源一起 404；站内若用根绝对路径（`/assets/...`）也一样会跑飞。所以：**入口在 `payload/web` 根 + 站内引用必须相对**。摊平时若发现根绝对引用，改写为相对并记进构建日志（`normalize_index_html`）。

**为什么 `type` 是 `web` 而不是 `static`。** 宿主只认 `web`；写 `static` 打不开。

**代价。** payload 里多出一棵 116 MB 级 wasm 的静态树，`.spk` 因此是数百 MB 级；这是「打开即进 WebASM 站」这个体验的直接成本，已在 README 写明。

## 2. `self_hosted_ui` 下跳过 Vite，但**绝不**删 `package/payload/web`

**背景。** 标准 spk 模板的 `build.sh` 在「没有 `webxui/pages/*.svelte`」时把 `WEB_UI=0` 并且 `rm -rf "$HERE/package/payload/web"`——对模板项目这没错（页面由模板产出，没页面就没产物）。但本项目是自带 UI 项目：`package/payload/web` 正是第 1 步刚摊平出来的 WebASM 站。照原样跑会**把唯一的 UI 入口删干净**，`ui.entry` 直接 404。

**决定。** `build.sh` 的第 2 步在没有页面时**只跳过 Vite 构建**，明确打印「keeping package/payload/web as prepare_payload.py left it」，不 `rm -rf`、不覆写第 1 步产物。`WEBXUI_NO_WEB_UI=1` 与 `.workbench/project.json` 的 `headless` 判定保留。`build.json` 不动（仍 `sh build.sh {name} {version} {platform}`）。

**代价与守卫。** 这条「矛盾」不会再犯，靠的是 `tests/prebuild/test_build_script.py` 里的静态断言（`no_rm_rf_anywhere_so_the_flattened_web_tree_survives`、`skipping_the_frontend_keeps_payload_web_and_says_so`）与端到端用例（Windows 构建后 `payload/web/index.html` 仍在）。缺 WebASM 树的场景（`PDFCRAFT_SKIP_PREBUILD=1`）则由 `prepare_payload.py` 写一个最小提示页兜底，保证入口可打开。

## 3. 不传 `--compact`

**背景。** 上游 `pdfcraft-cli mcp` 支持 `--compact`，效果是 `tools/list` 只返回约十个核心工具 + `tool_search` / `tool_call`，把百量级工具表压成一个小目录。

**决定。** 本项目**永不**传 `--compact`，所以 `tools` 返回的是上游完整工具表（v0.23.2 实测 217 个工具、1 页、无 `nextCursor`）。

**为什么。** 需求是「提供全部的能力，方便 agent 调用」。`--compact` 换掉的是**可发现性**：模型看不到真实工具名，只能靠 `tool_search` 猜。这与「`tools` 是运行期的事实来源、`call` 能到达上游全部工具」这条设计直接冲突。`--compact` 也被写进 `config::MANAGED_ARGS`，用户不能通过 `extra_args` 偷偷打开它。

## 4. 只做精选薄封装（bridge-curated），其余经 `call` 可达

**背景。** 上游工具表是百量级（217）。有两条路：把 217 个工具逐个薄封装成 217 个能力，或者只挑最常用的十几个、其余留一个通用入口。

**决定。** 采纳操作员选定的 **bridge-curated**：能力面 = 3 模板 + 3 桥（`tools` / `call` / `batch`）+ **13 个薄封装**，共 19 项，上限 32。薄封装清单**由无头实测裁定**，不是照上游 README 猜：候选里 `search_text` 的真名是 `text_find`；`agent_folders` / `page_list` / `doc_export` 上游并不存在（`doc_export` 被拆成 `doc_export_text` / `doc_export_images` / `doc_export_data` / `doc_export_office`，不再做个合并壳）——这几个都不封，只经 `call` 可达。

**为什么。** 三点：① 宿主侧的能力表是模型上下文里的固定开销，217 项会把注意力淹掉，而 19 项一眼能看完；② 薄封装的参数即上游同名工具的参数，**封装本身几乎不写逻辑**，逐个包 217 个只会得到 217 份会漂移的 schema 副本；③ `call` 已经能把**上游全部工具**达到，上游新增工具不需要改插件——覆盖度交给 `call`，便利性交给精选封装。

**代价与守卫。** 「13」这个数字必须三方一致：manifest 的 capabilities、Rust 实现、README 的能力表。`tests/manifest_contract.rs` 的 drift 断言盯着它们（`the_capability_count_is_the_readme_number_and_under_the_thirty_two_ceiling` 等），effect（read/write）逐项与上游 `tools/list` 的 `read_only` 对齐。

**附带的取舍**：不暴露 CLI 子命令面（`info` / `text` / `render` / `combine` / …），只走 MCP，避免两条入口行为漂移。上游自带的 `command_batch` 走同名薄封装或 `call`，**不**与插件侧的 `batch` 混名。

## 影响

- 改了 `build.sh`（不 `rm -rf`）、`prepare_payload.py`（摊平 + 根绝对引用改写 + 缺树时最小提示页）、`package/manifest.json`（`ui` / `icons` / 19 项能力）、`.plugin.json`（4 平台）。
- 新增守卫测试：`tests/prebuild/test_build_script.py`、`tests/prebuild/test_prepare_payload.py`、`tests/manifest_contract.rs`（能力项数 / `ui.entry` / 图标 / 平台）。
- 若要重新考虑其中任一条（例如将来真要薄封装覆盖更多工具），先回到这里改 ADR，再动实现。
