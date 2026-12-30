# ADR-0143：扩展模式只读预览与 AI Refine 源码编辑的提示词同步

> 更新（WebXUI ADR-0025、插件 ADR-0144）：编辑器预览与 AI Refine 已改为浏览器内编译，不再依赖 Node/pnpm；提示词与技能已同步为“浏览器内编译 + 可选 `svelte_build` 完整构建”，不再把 Node 或 `svelte_build` 作为预览前置。下文关于只读预览/AI Refine 的决策仍有效。

## 背景与事实

- 插件提示词与宿主技能文档在 ADR-0140/0142 后仍宣传 PageDoc 扩展模式支持「页面语法节点」手动字段编辑与同级上移/下移/删除，并要求最终回复声明“属性、事件与表达式可通过页面语法节点编辑”。
- WebXUI ADR-0024 撤回了扩展模式的全部手动字段/节点编辑 UI：`SyntaxPagePanel`、`syntax-structure.ts` 及相关测试删除，`ShadowIslandMount` 不再拦截点击/选中/高亮；扩展页在编辑器中只读预览，`PageInspector` 的 `rawSource` 对扩展页只读。
- WebXUI ADR-0024 同时让 AI Refine 支持扩展页源码编辑：provider 发送并校验真实 `dataModel.rawSource`，应用完整源码或 SEARCH/REPLACE 补丁后生成新的扩展 PageDoc 替换提案；`diffSnapshots` 产生 `$source` 变更，应用后保存源码并自动重建 island 预览。
- 插件侧提示词仍是 Agent 生成原型页时的事实依据，若不更新会继续让 Agent 向用户承诺不存在的可编辑能力。

## 决策

1. 更新 `plugins/webxui/package/prompts/prototype.md`、`skills/webxui/{SKILL.md,REFERENCE.md,reference/frontend.md}` 与 `plugins/webxui/README.md`：
   - 扩展模式页由 Shadow DOM 画布**只读预览**，页面内点击/输入等真实交互正常可用；**不提供**手动字段/节点编辑 UI。
   - 修改扩展页用 **AI Refine**（读取真实 `rawSource`、校验后整页替换）或源码工具；扩展页源码框只读。
   - 不再宣传「页面语法节点」面板、同级上移/下移/删除或整页拖拽编辑；保留经典 PageCodec 子集及其可编辑说明。
   - 继续要求页面保留 `data-wx-id` 锚点与唯一 root，并保持 `svelte_build` 校验；不再要求最终回复声称字段可编辑，改为按需说明只读预览与 AI Refine 修改方式。
2. 更新 `plugins/webxui/src/workbench/tests/prompt_tests.rs`：断言 `prototype.md` 与技能文档含「只读预览」「AI Refine」，并禁止「页面语法节点」「同级上移」重新出现；原有旧技术栈禁词与 `data-wx-id` / `Shadow DOM` / `createPageAction` 断言保留。
3. `docs/adr/0140` 与 `docs/adr/0142` 增加更新说明：扩展模式手动字段/节点编辑与结构操作 UI 已被 WebXUI ADR-0024 撤回；ADR-0142 的 pnpm 工具目录修复仍然有效并继续保留。
4. 同步安装的编辑器资产与宿主共享技能；插件版本仍为 0.3.211，安装后以 bundle/资产哈希与真实页面验证为准。

## 取舍与边界

- 扩展页不再有编辑器内手动字段/节点编辑，用户需要改页面时使用 AI Refine 或源码工具；raw 回退页仍保留 `PageInspector` 手动源码兜底，不属于扩展模式。
- 提示词仍鼓励默认使用经典 PageDoc 可表达的子集，以便获得完整可视化编辑；扩展模式只承诺只读预览 + AI Refine 源码修改，不承诺任意 Svelte 的完整设计器能力。
- `data-wx-id` 仍是锚点与 AI Refine 扩展页校验的必要条件（需要 `root`），不因去掉手动节点面板而放宽。

## 验证方式

- 插件提示词回归测试通过，且 prompt/skill 中不再出现「页面语法节点」「同级上移」；旧技术栈禁词继续通过。
- WebXUI 全量 typecheck / vitest / `build:editor` / 浏览器冒烟通过（浏览器冒烟覆盖只读预览、AI Refine 提案 diff、应用源码写回与自动重建）。
- 重新同步编辑器、打包并替换安装 WebXUI 0.3.211；检查安装 bundle/资产/二进制哈希、宿主三份技能哈希、安装版 prompt 文案。
- 真实 `D:\bd` 验证只读预览与页面输入，`svelte_build({island:true})` 仍成功，`D:\bd` 工作区保持干净。

## 验证结果（2026-12-30）

- 提示词回归：`cargo test --offline workbench::tests::prompt_tests` 通过；webxui 插件 Rust 全量 **210 passed**。`prototype.md`、`skills/webxui/{SKILL,REFERENCE,reference/frontend}.md` 与插件 README 已不再出现「页面语法节点」「同级上移」；旧技术栈禁词断言继续通过。
- WebXUI 全量前端 **192 个文件 / 1447 passed**，typecheck、`build:editor`、`scripts/smoke-old-editor.mjs`（mock 宿主）通过；最终 editor bundle `svelte-Dnm0W_EJ.js` / `svelte-Ce48JfJD.css`。
- 重新同步编辑器、打包并替换安装 WebXUI 0.3.211（PID 17128）；安装资产与构建产物哈希一致、二进制哈希一致，旧 `svelte-EfRjsYmq.js` 资产已移除。宿主三份技能文件已同步且 SHA-256 一致；安装版 prompt 含「只读预览」「AI Refine」，不含「页面语法节点」「同级上移」。
- 真实 `webxui.svelte_build({project_id,island:true})` 返回 `ok:true`（island JS 86,456 / CSS 23,253 字符）；真实 `D:\bd` 的 `home`/`search` 只读预览无 iframe、无语法面板，Shadow DOM 分别 94/121 个 `data-wx-id` 节点；页面输入正常，源码框只读，预览不写源码，`D:\bd` 工作区干净。
- 真实 AI Refine（实际模型）修改 `home.svelte` 第 207 行页脚版权文案，产生 `$source` 差异并写回，仅该行变化且保持 CRLF，island 自动重建后预览更新；脚本结束恢复原始文件，`D:\bd` 干净。
- 已知边界：自动模式运行中不逐个候选构建扩展页预览（停止并保留后构建）；raw 回退页仍保留手动源码兜底；扩展页不再提供隐藏的手动字段/节点编辑入口。
