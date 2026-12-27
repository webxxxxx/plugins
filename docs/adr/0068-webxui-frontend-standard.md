# ADR-0068：WebXUI 复杂项目前端标准（webxui 根、Actions/State、项目组件）

- 状态：Proposed（2026-12-28；实施票待开）
- 关联：`plugins/webxui/src/standard_project.rs`、`plugins/webxui/src/main.rs`、`plugins/webxui/src/workbench/editor.rs`、`plugins/webxui/src/edit.rs`、`plugins/webxui/src/components.rs`、`plugins/webxui/package/prompts/*`、`skills/webxui/SKILL.md`、ADR-0066
- 取代：ADR-0066 中 `front/` + Vite + `front/dist` 作为复杂项目前端/构建的过渡方案

## 背景

复杂项目原先把 `front/` 当 Vite 前端构建路径；实际 WebXUI 框架没有“事件脚本/全局状态桥”概念，前端根应是项目现有的 `webxui/`。todo 的 Vite SPA 是开发漂移产物，平台应恢复框架原生做法，而不是继续给 Vite 打包。

## 事实

- 复杂项目页面的唯一源是 `<workspace>/webxui/current.json`；G2 确认快照在 `.workbench/prototype-confirmation.json`。开发票在独立 worktree；当前 `wb_bind_workspace`/`wb_editor_*` 写死 `project.workspace/webxui`，没有 worktree 目标。
- `page_apply`/`draft_*` 操作插件 files 存储，且 `page_context`/`page_outline` 等同理；工作台 editor 栈操作工作区 `webxui/current.json`，两套语义/存储不一致。
- 页面 action 只有 `event`（派发 window CustomEvent）和 `functionCall`（内置动作 `setData`/`callComponent`/`openOverlay`/`closeOverlay`/`plugin.action`/`runActions`、宿主动作 `capability.invoke`/`flow.*`、组件命令）；框架没有业务事件脚本、`window.wxPage` 状态桥、页面脚本注入接口。
- `export_site` 生成 AOT 交互站点（`wx-runtime/helpers/boot/loader` + 页面/岛 chunk），没有自定义脚本注入点；`source_export`/`export_aot_source` 生成需要 Node/Vite 的可编辑源码工程；`ui_pack_compile` 只在 QuickJS 里编译已安装 UI Pack 的 Svelte/TS/CSS。
- 项目内没有自定义组件来源：`components::Catalog::load` 只加载插件内置组件与插件 data 目录的导入组件。
- 内置组件在 `package/payload/web/components/*.svelte`；AOT 组件 catalog/assets 生成与 WebXUI 源码仓同步（`source-kit.json`、`component-client.json`、`assets/aot-bundle.js`）。
- 宿主现有 `file` 能力只有 `file.list/read/write`，路径受 `file_roots`/调用方数据目录限制；页面外部调用的默认根是 `<data>/temp`，无 JSON 状态语义、无原子合并/损坏回退；插件→builtin 反向调用文档标注未开放。
- 插件 SDK `Context::data_dir()` 提供插件自己的持久 data 目录，Rust 后端可直接读写。

## 决策

1. **前端根**：复杂项目前端根是 `<workspace>/webxui/`；页面源 `webxui/current.json`；项目内自定义组件 `webxui/components/*.svelte`；可复用 UI Pack 源 `webxui/ui-pack/`。取消 `front/`，不兼容、不迁移旧 front，`D:\test/front` 及根 Vite 文件由平台票删除。
2. **标准工程**：根目录保留 `package/`、`src/`（只放 Rust 后端 `src/main.rs`）、`webxui/`、`build.json`、`build.sh`、`Cargo.toml`、`Cargo.lock`、`.plugin.json`、`README.md`、`changelog.json`、`.gitignore`。新 complex 项目生成 `webxui/current.json` 骨架 + `webxui/components/` 占位（无 events 目录）。
3. **Node 边界**：打包/发布/运行时完全不依赖 Node；开发/测试允许 Node（纯前端测试放 `webxui/tests/*.test.mjs`）；标准工程不放 Vite/`package.json`。
4. **构建/发布**：WebXUI 插件用 QuickJS 统一编译 `webxui/current.json` 页面 + `webxui/components` 项目组件为 AOT 交互站点，写入 `package/payload/web`；标准本地发布在 `template.build` 前执行该编译；`build.sh` 只做 Rust 构建与 `out/<name>` 产出，不再同步 front、不清空 payload/web；编译失败阻塞发布。复合 spk、非本地标准包、简单项目保持旧路径。
5. **页面工具**：不新增工具名，优化现有工具。默认目标 `<workspace>/webxui`；可选 `workspace` 指向票据 worktree 根；草稿、修订/CAS 按 workspace 隔离；`wb_editor_submit` 提交对应 worktree。`page_context/page_outline/page_apply/draft_*/page_propose` 等语义工具与 `wb_bind_workspace/wb_editor_*` 统一落到 `webxui/current.json`。项目本地组件加入项目级 catalog，供页面校验与 AOT 使用。
6. **前端交互**：只用框架 action。客户端/后端状态变更用 `functionCall`：内置 `setData`/`callComponent`/`openOverlay` 等；持久化/业务用宿主动作 `capability.invoke` 调项目后端能力；项目自定义组件默认客户端岛（`only`），显式声明才 SSR。禁止事件脚本、`window.wxPage`、注入脚本。
7. **后端 state 能力**：标准 complex 项目的 Rust 后端自带 `state` 能力（`load/save/delete/get/set/patch`），JSON 文件写插件 data 目录，原子写、读取缺失/非法回空状态、写失败静默降级内存态；只做持久化，不塞业务语义。页面通过 `functionCall` → `capability.invoke` 调用；不新增宿主级 state 能力。
8. **UiStore**：保留一个内置前端组件 `UiStore`，只存前端临时 UI 状态（sessionStorage，刷新保留、关标签清除），通过现有 `callComponent` 命令读写；不存任务等持久业务数据，不暴露全局状态桥。项目自定义组件可保留本地临时 UI 状态，但业务持久化统一走 `state`。
9. **原型/开发**：原型确认页是开发基线；G2 快照只读保留；开发票可在 worktree 修改页面，页面 hash 变化显示 draft，不强制重走 G2；交付说明记录页面变更。
10. **Skill/提示词**：`skills/webxui/SKILL.md` 增加项目前端标准、自定义组件专章/参考、functionCall/state/UiStore 用法，删除旧 AOT 临时导出作为标准路径的误导；更新 `dev-ticket`、`prototype`、`spec-review`、`spec-complete`、`requirement-initial`、`requirement-added` 提示词架构约束/复核；同步 `D:\svcd\data\skills\webxui`。
11. **todo 迁移**：不在平台票迁移旧 Vite 代码；平台前端完成后另开 todo 前端调整需求，按标准流程由主 AI 在 `webxui/` 重新生成，验收无 Vite/无 Node 发布、基于确认页、现有功能不回退、安装后交互可用。todo 0.1.3 为过渡版本，迁移前不发布。

## 取舍/边界

- 不在平台票做 front 兼容/自动迁移；旧项目需重新生成 WebXUI 前端。
- 项目内自定义组件不做 npm 依赖/相对外部库；保持 Svelte 单文件与 QuickJS 编译约束。
- 复合/远程标准包仍旧 AOT 导出路径，后续如需统一另开票。
- UiStore 只做临时 UI 状态，业务数据必须走后端 state；避免两份状态源。

## Verification

- 待实现后补充（脚手架无 front、build.sh 不碰 payload/web 无 Node、QuickJS 编译页面+项目组件、页面工具 worktree/CAS、UiStore/sessionStorage、后端 state 原子写与降级、提示词/skill、D:\test 清理与发布验证）。

## Implementation（进行中）

- `standard_project.rs`：移除 front 同步/占位；脚手架生成 `webxui/components/.gitkeep`；`build.sh` 只做 Rust 构建；生成的 `src/main.rs` 带 `state` 能力与原子 JSON 文件持久化，manifest 增加 `state` 写能力。
- `main.rs`：`export_site` 支持 `workspace`（读 `<workspace>/webxui/current.json`、临时加载 `webxui/components/*.svelte` 为项目级 imported catalog）；标准本地 `publish_app` 在 `template.build` 前用 QuickJS 编译前端到 `package/payload/web`。
- `edit.rs`：`page_context`/`page_outline`/`page_apply`/`draft_*`/`page_propose` 支持 `workspace` 目标（读写 `<workspace>/webxui/current.json`，草稿/revision 按 workspace 隔离）；`workbench/editor.rs` 的 `wb_bind_workspace`/`wb_editor_*` 支持可选 `workspace`（worktree 根）；项目组件根改为 `webxui/components`。
- 后续：UiStore 内置组件、项目组件的页面校验/预览、独立测试与共享 skill 同步待本轮继续。

