# ADR-0140：PageDoc 常见 Svelte 语法扩展开关与原型提示词

> 更新（WebXUI ADR-0024）：扩展模式的手动字段编辑、`SyntaxPagePanel` 及 ADR-0023 的同级上移/下移/删除 UI 已撤回；扩展页改为只读预览，修改由 AI Refine 通过真实 `rawSource` 完成或使用源码工具。`prototype.md`、`skills/webxui/{SKILL,REFERENCE,reference/frontend}.md` 已同步（见 ADR-0143）；下文的可编辑说明仅作历史记录。

## 背景与事实

- WebXUI 源码仓 ADR-0021 新增 PageDoc 常见语法投影：`parseSyntaxPage` 用官方 `svelte/compiler.parse` 投影元素/组件、动态属性、函数事件、`bind:`/`class:`/`style:`、spread、`{#if}`/`{#each}`/`{#key}`/`{#snippet}`/`{#await}`、`{@render}`/`{@html}`/`{@const}` 和 RAW 节点，并保留脚本、模块脚本、样式与源码区间。
- WebXUI 编辑器把经典 PageCodec 解析失败的合法页面载入为 `rawSource` + `rawSyntax` 扩展 PageDoc：Shadow DOM island 画布保持真实 Svelte 运行，右侧 `SyntaxPagePanel` 可编辑静态/动态属性、事件与指令表达式、文本/插值和控制流表达式；脚本正文与节点增删/拖拽仍需源码。旧 AST 孤岛 UI 已删除。
- 插件现有原型提示词与 `skills/webxui` 仍写着“源码模式只能用 AST 孤岛编辑静态属性和静态文本，其余请用源码/真实预览”，会低估扩展模式能力，也会误导 Agent 把动态表达式/函数事件视为完全不可编辑。
- `svelte_build` 默认为主应用构建，`island:true` 额外返回 `island.js/css` 供 Shadow DOM 画布；编辑器产物内嵌在插件 `payload/web/editor/`，需要随本次 WebXUI 编辑器构建同步。

## 决策

1. 保留经典 PageCodec 优先规则：默认原型仍按可完整可视化往返的子集生成（内置组件/原生元素、`createPageAction`、静态数据模型、单组件列表/单分支条件）。
2. 允许按 PageDoc 扩展模式交付常见 Svelte 语法（动态表达式、函数事件、keyed each、each else、if else、await/key/snippet、html、自定义组件等）；提示词明确扩展模式可编辑的字段范围和不可结构增删/拖拽的边界。不承诺“整页可视化编辑”，也不删掉必要交互去迁就经典子集。
3. 同步 `plugins/webxui/package/prompts/prototype.md`、`skills/webxui/SKILL.md`、`skills/webxui/REFERENCE.md`、`skills/webxui/reference/frontend.md`、`plugins/webxui/README.md` 和 `docs/workbench-runbook.md`；新增 prompt 回归断言（PageDoc 扩展模式、Shadow DOM、页面语法节点、边界说明）。
4. 把 WebXUI 编辑器最新构建同步到插件 `payload/web/editor/` 并重新构建安装 0.3.211；不改变 `svelte_build` 的默认构建语义和 manifest。

## 取舍与边界

- 扩展模式不是整页结构设计器：节点增删、拖拽、移动、脚本正文和无法投影的 RAW 节点仍走源码或真实预览；提示词必须如实说明。
- 经典快速路径不变：经典 PageDoc 页面不构建 island；只有扩展语法页进入 Shadow DOM 画布。
- 提示词仍以 PageCodec 可完整编辑为默认，避免 Agent 把所有页面都写成只有有限字段可编辑的形式。

## 验证方式

- 插件 Rust prompt 回归测试与 `cargo test --offline -- --test-threads=1`；工作台前端回归不变。
- WebXUI `pnpm run typecheck`、目标 vitest、`pnpm run build:editor`、`node scripts/smoke-old-editor.mjs`。
- 同步编辑器产物并安装 0.3.211；对比安装包与构建产物哈希；宿主共享技能同步；真实 `D:\bd` 两页加载扩展模式、画布挂载、节点编辑写回并恢复源码；`D:\bd` 工作区保持干净。
- 验证结果（2026-12-30）：
  - 提示词/技能：`prototype.md`、`requirement-initial.md`、`requirement-added.md`、`dev-ticket.md`、`spec-complete.md`、`spec-review.md` 与 `skills/webxui/{SKILL,REFERENCE,reference/frontend}.md` 描述 PageDoc 扩展模式和可编辑边界；全部提示词与技能文件已去掉 A2UI/AOT/QuickJS/functionCall/UiStore/current.json/Express 等旧技术栈强调，prompt 回归测试新增“不得出现这些词”的断言并通过。安装版 `prompts/prototype.md` 中旧词计数为 0。
  - 插件测试：Rust 全量 **210 passed**（含新增提示词断言），工作台前端 **44 passed**；`docs/adr/0140`、runbook 本条目及 README 已更新。
  - 编辑器同步：WebXUI 最新 editor bundle `svelte-i59kmcSH.js` / `svelte-CI4yXXi4.css` 已同步到 `plugins/webxui/package/payload/web/editor` 并重新打包安装 WebXUI 0.3.211（PID 53252）；安装 bundle 与 `.scratch/editor-dist` 构建产物 SHA-256 一致（JS `8F971122...CBC0807`、CSS `18AC9593...44D6A`），二进制哈希一致。宿主 `D:\svcd\data\skills\webxui` 三份技能文件与仓库源哈希一致。
  - WebXUI 验证：`pnpm run typecheck`、`pnpm run build:editor`、浏览器冒烟通过；全量前端 **192 个文件 / 1442 passed**（含本次 34 项定向测试）；真实 `D:\bd` 的 `home`/`search` 进入扩展模式，Shadow DOM 94/121 个带锚点节点、无 iframe，`home-footer-copy` 文本写回并恢复原文，`search` 的 `s-submit` 可选并显示 class；`D:\bd` 工作区保持干净。
