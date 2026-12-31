# ADR-0180：WebXUI 项目自带 UI 模式（self_hosted_ui）

- 状态：Accepted（2026-12-31）
- 关联 issue：#265
- 关联 ADR：ADR-0015（工作台 UI，项目树页面分组约定有修订）、ADR-0068（标准 Svelte 工程）、ADR-0158（headless manifest 不含 ui）、ADR-0165（模板与提示词）、ADR-0166（QuickJS 无 Node 构建）、ADR-0179（项目设置收口）
- 关联代码：`plugins/webxui/src/{workbench/store.rs,workbench/requirements.rs,workbench/mod.rs,workbench/prompts.rs,workbench/progress.rs,workbench/decisions.rs,workbench/source_baseline.rs,workbench/prototype_pages.rs,standard_project.rs,project_templates.rs,project_bundle.rs,svelte_pages.rs}`、`tools/cli/src/{webxui_build.rs,frontend_pack.rs,webxui_template.rs}`、`tools/cli/build.rs`、`templates/webxui/common/prompts/*-self-ui.md`、`templates/webxui/backends/{c,powershell,rust}/prompts/guidelines-self-ui.md`、`plugins/webxui/package/payload/web/{workbench.html,workbench.js,workbench-model.mjs,projects/app.js,manifest.json}`。

## 背景与现场事实

1. ADR-0179 把“无页面应用（headless）”当作“自带 payload UI、不需要 Svelte 原型”的项目形态，并写入 README/技能参考“插件包自带 payload/WebASM 等 UI 入口不受影响”。这个结论与实际打包实现冲突：
   - `plugins/webxui/src/standard_project.rs::prepare_build` 在 `headless=true` 时删除 manifest 的 `ui`；在 `headless || (svelte_editor && !project_exposes_web_ui(root))` 时给构建命令套 `inject_no_ui_build_recipe` wrapper，构建后执行 `rm -rf package/payload/web`。
   - `project_exposes_web_ui(root)` 只看 `webxui/pages/*.svelte` 与非 headless；即使 `headless=false`，只要没有 Svelte 页面，也会走 no-UI wrapper。
   - `tools/cli/src/frontend_pack.rs` 对标准构建脚本在无 Svelte 页面/headless 时走 `WEBXUI_NO_WEB_UI=1` 的 no-web 预构建，删除 `package/payload/web`；`tools/cli/src/webxui_build.rs` 的 `project_exposes_web_ui` 同样以 Svelte 页面为唯一 UI 事实源。
2. GridCraft 需求明确：上游 WebASM 站摊平到 `package/payload/web` 根，`ui.entry=index.html`，不建 `webxui/pages`，G2 原计划以 WebASM 站为确认对象（见 GridCraft `.scratch/gridcraft-req-0001/spec.md` 与 map.md）。在当前打包实现下，其 WebASM 入口会被 no-UI wrapper 删除；因此不能把 GridCraft 简单归为 headless。
3. 用户确认：新增独立“自带 UI”开关；`headless` 保持“无 UI”原义；自带 UI 项目跳过原型与 G2。
4. 现有 Svelte 原型提示词（`*-headless.md`）明确写“没有前端工程、无页面、只做后端”，不能直接用于自带 UI 项目；需要独立的提示词变体，避免 Agent 误删 UI 需求或要求 Svelte 页面。

## 决策

1. **新增独立项目字段 `self_hosted_ui`（布尔，默认 false）**：复杂项目专用，与 `headless` 互斥；两者同时为 true 时 API 拒绝。`headless` 的“不生成前端、不声明 ui、打包去掉 payload/web”语义完全保持；`self_hosted_ui` 表示“项目自带 WebASM/payload UI，不要求也不生成 WebXUI 管理的 Svelte 页面，跳过原型/G2，但保留自带 UI 入口与产物”。字段保存到宿主项目注册记录、`.workbench/project.json`，并随项目能力返回。
2. **项目设置 UI**：工作台“项目设置”增加“自带 UI”复选框；与“无页面应用”互斥（勾选一个自动取消另一个）。无页面应用或自带 UI 时都禁用并强制关闭 G2。保存通过现有 `wb_project_rename` 写入 `self_hosted_ui`（新增可选参数）；简单项目仍不显示项目设置入口。主应用创建/复杂项目重命名入口本轮不新增该字段，统一在工作台项目设置中修改。
3. **流程与工作台行为**：引入统一谓词 `project.skips_prototype()`（`headless || self_hosted_ui`），用于 G1 后路由（直接到 spec）、进度阶段（prototype 视为跳过）、需求 `prototype_confirmed`、失败恢复起始阶段、G2 自动确认跳过、G1 选项文案；原型页面保存/源码确认等 Svelte 原型能力对自带 UI 项目拒绝。工作台隐藏“原型设计”页签、选择器和新增按钮；项目树不显示 Svelte 页面分组；项目头部元数据标注“自带 UI（跳过原型/G2）”。切换开关不改写、不删除工作区已有 `webxui/pages` 或 `package/payload/web`。
4. **提示词**：新增 5 个 `*-self-ui.md` 公共提示词变体（requirement-initial/added、spec-review、spec-complete、dev-ticket）和 3 个后端 `guidelines-self-ui.md` 变体（Rust/C/PowerShell），沿用无 Svelte 前端片段的组合方式，但明确允许并保留自带 UI，并覆盖原后端指南中“不要改成自定义构建脚本”的冲突：
   - 不要求、不创建 `webxui/pages` 原型或 G2 快照；
   - 允许修改 `package/manifest.json` 的 `ui`、`package/payload/web`、根目录构建脚本/打包前置脚本与预构建资产；
   - 实施票仍要覆盖自带 UI 入口可用性与打包验收。
   提示词选择优先级：headless 用 `*-headless`；self_hosted_ui 用 `*-self-ui`；两者互斥。`prototype` 提示词对两者都拒绝。
5. **打包保留自带 UI**：
   - `tools/cli/src/frontend_pack.rs` 对 `self_hosted_ui` 项目绕过 Svelte QuickJS/Vite 预构建：标准构建脚本下先把现有 `package/payload/web` 暂存，再注入现有 `PREBUILT_BUILD_SH`（`WEBXUI_NO_WEB_UI=1` 执行后端构建后从暂存目录恢复 web），不删除自带 UI；自定义 `build.sh` 原样执行，由项目自行产出/保留 `package/payload/web`。返回 frontend 模式 `self-ui` 以便发布元数据区分。若标准脚本项目缺少 `package/payload/web/index.html`，直接报错，避免产出无 UI 的误导性成功包。
   - `plugins/webxui/src/standard_project.rs::prepare_build` 对 `self_hosted_ui`：跳过 Svelte entry-page 写入、保留 manifest 既有 `ui`（不主动补写，由项目 build.sh/项目清单负责）、不注入 no-UI 删除 wrapper；`ensure_scaffold` 的 `sync_manifest_ui` 也不得清掉它的 `ui`。`sync_manifest_ui` 中的 Svelte UI 规则保持只针对普通页面项目。
   - `project_exposes_web_ui(root)` 继续保持“只有非 headless 且有 Svelte 页面才由 WebXUI 暴露 UI”的原义，不作为自带 UI 的真假来源；新增独立的 `scaffold_project_self_hosted_ui(root)` 读取字段。
   - 边界：标准后端 `build.sh` 本身仍按“无 `webxui/pages` 即无 UI”处理，直接执行会被清理；保留能力只由 WebXUI / plugin-tools 的打包链路（`prepare_frontend` 暂存并恢复）提供。构建期生成 UI 或需要直接 `sh build.sh` 保留 UI 的项目应使用自定义 `build.sh`。自带 UI 也不安装内置 Svelte 组件库。
6. **导出/导入与文档**：`.wxui` 归档保留 `self_hosted_ui` 字段；README/技能参考/ADR 修正 ADR-0179 的错误结论，runbook 增加本节验证记录；GridCraft 不得通过 headless 修复，需设置自带 UI 后重启/续跑流程，并由需求实施票自行接入 WebASM 打包。
7. **测试与验证**：补 Rust 单测（注册/元数据往返、互斥校验、路由/进度/G2/提示词、打包 manifest 保留与 no-UI wrapper 不注入、frontend_pack 标准/自定义路径、归档字段）；补 JS 单测（设置互斥、headless 保留、自带 UI 隐藏原型入口、无需求行为不回退）；真实宿主 Edge/Playwright 验证项目设置保存/读回、原型页签隐藏、主应用树/分组、提示词渲染与临时 SPK 的 `payload/web/index.html`、`ui.entry` 保留；清理临时项目与工作区。

## 验证结果（分支）

- WebXUI：`node --check` 通过；`workbench-ui-test.mjs` **64 passed**；完整 Rust 单测 `--test-threads=1` **274 passed**（含新增自带 UI 注册/互斥、路由/进度、G2 自动确认跳过、提示词、打包 manifest 保留与 `.wxui` 往返测试）；`git diff --check` 通过；`size-lint` 无新增违例（仍为既有 5 条）。
- plugin-tools / template：`tools/cli` 全量 **98 passed**（lib 48 + integration 37 + template 13）；template core 全量 **17 passed**（11 单测 + 6 集成）；`sdk-stdio-test.py` 未改动。构建 plugin-tools release **3,536,896 B**（sha256 `61a5d47c…34f84ab1`）；template core 0.1.8 SPK **3,262,464 B**（sha256 `55b5b2f8…31462239`），安装二进制 `c465716f…08fb6939` 与构建产物一致。
- 真实宿主（分支）：WebXUI 0.3.211 SPK **13,244,928 B**（sha256 `daa3877d…a56030ba`），安装二进制 `919b1ff1…1f50a290` 与分支 release 一致，WebXUI PID **13916**；Agent 无代码改动，保持 0.41.153 PID **5552**。Edge + Playwright **24/24**：创建表单不暴露自带 UI；项目设置默认值、与 headless 双向互斥、G2 禁用、保存/宿主读回/工作区元数据/刷新读回一致；保存后原型页签隐藏并回到需求页；G1 后直接路由到规格；进度把 prototype 视为跳过；拒绝 Svelte 原型页面和 prototype 提示词；`spec-review` 使用自带 UI 提示词并保留 `package/payload/web`；无 console/page error。
- 真实打包：`template.build(frontend=auto)` 对自带 UI 临时项目返回 `frontend:self-ui`，生成临时 SPK **694,272 B**，归档内存在 `payload/web/index.html`、`payload/web/assets/self-ui.js`，包内 `manifest.json` 的 `ui.entry=index.html` 保留；源码 `build.json` 构建后恢复，源码 `package/payload/web` 与 manifest `ui` 保留。临时项目登记、工作区和浏览器 profile 已清理；活动会话保持 `session-1798724363358342104`，Agent 全局 `auto_approve=false`。
- 边界：未用真实模型驱动整条自带 UI 开发流程（本轮覆盖设置、路由/G2、提示词与真实打包）；标准 `build.sh` 直接执行仍按无页面分支清理 payload，需要直接构建保留或构建期生成 UI 时使用自定义 `build.sh`（这在 README、源码使用说明和本节中明确记录）；WebASM 的 G2 确认按用户选择本轮跳过。

## 取舍与边界

- 不修改 headless 的打包语义，也不新增“无 Svelte 页面等于无 UI”的隐式判断；同一项目不能同时声明两者。
- 自带 UI 的 UI 源码/资产由项目自身负责；WebXUI 只保留其 `package/payload/web` 与 manifest `ui`，并跳过 Svelte 原型/G2。标准构建脚本只支持“构建前已存在自带 UI 树”的快照恢复；需要在构建期生成 UI（如 GridCraft 的 `prepare_payload.py`）时使用自定义 `build.sh`，该脚本必须自行产出/保留 `package/payload/web`。
- 现有 `.workbench/project.json`/注册记录没有 `self_hosted_ui` 时按 false 处理；迁移不做隐式开启。旧标准构建脚本、旧提示词和旧 runbook 记录不追改，由本节与 ADR 说明事实变化。
- 进行中的 flow 不追溯修改路由；用户需重启/续跑需求流程。自带 UI 的 G2 确认门本轮按用户选择跳过，不实现 WebASM 截图的 G2 确认。

## 修订（2027-01-01，ADR-0181 / #266）

- 现场 GridCraft 的 `publish_workspace`/`publish` 五次任务均落到旧 `workspace_publish::assemble` 的 0 页检查；`publish_plan` 的 workspace 分支也同样未走已登记复杂项目标准计划。现已统一：`publish_plan`/`publish_workspace` 在解析到已登记 `self_hosted_ui` complex 项目（含串行 linked worktree）时走标准 spk 分支/标准元数据计划，不要求 `webxui/pages/*.svelte` 或占位页面；发布历史写回项目主工作区。旧未登记工作区仍保留原兼容检查。
