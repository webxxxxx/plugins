# ADR-0125：原型/开发阶段 prompt 保持 PageCodec 可编辑约束

## Context

- WebXUI 编辑器以 PageDoc 为内存模型，通过 PageCodec 把 `webxui/pages/*.svelte` 双向映射到 PageDoc；无法映射的页面以 rawSource 占位加载，只能在源码模式修改，不能做画布/属性/拖拽等可视化编辑。
- PageCodec 要求 `data-wx-id="root"` 的根组件、每个组件/原生元素都有非空唯一的 `data-wx-id`；组件只能来自内置目录（从 `../components/<Name>.svelte` import）或原生 HTML 标签（无需 import，必须带 id）。项目自定义组件 import 会报 `UNKNOWN_IMPORT`（自定义组件暂不支持可视编辑），页面会退到源码占位。
- 当前 `prototype.md` 还写着“新增节点可省略（编辑器/校验器会分配）”并鼓励自定义组件与“复杂动态按代码模式”，与真实编辑器行为冲突；原型阶段也没有要求单独 JSON 数据文件，示例数据应留在 Svelte/TS 源码中，`.workbench/prototype-confirmation.json` 是 G2 内部只读基线，不是 AI 产出。

## Decision

- 原型及会改页面的 prompt/skill 统一要求“保持编辑器可编辑”：根组件 `data-wx-id="root"`，每个节点都需要唯一 `data-wx-id`，不修改/删除已有 id；只用内置组件或带 id 的原生 HTML，页面不 import 项目自定义组件，避免 raw 回退。
- 页面遵循 PageCodec 可往返子集：组件 props 用静态字面量/component.json 声明字段；需要动态数据时写 `let data = $state({ ... })`（静态 JSON 字面量置于 Svelte 源码），绑定用 `bind:<prop>={data.xxx}`、只读动态用 `prop={data.xxx}`；示例数据直接写在源码或同目录 TS helper，不要求单独 JSON 数据文件，也不强制原型接后端 state；不写复杂 JS 表达式、keyed each、each else、任意页面级 script 副作用或 `{@html}`。
- `.workbench/prototype-confirmation.json` 仅作为工作台 G2 确认快照，不由模型创建/修改；完整 JSON 能力 schema 等平台元数据仍可按需使用，但不应要求原型产物为 JSON。
- 同步更新 `skills/webxui/` 源与宿主共享技能副本；不改 PageCodec/编辑器能力本身，不放宽现有 raw 回退语义。

## Verification

- WebXUI prompt 测试断言六个阶段 prompt 不含 Tailwind，并断言 prototype/dev 等页面 prompt 包含 `data-wx-id="root"`、唯一锚点、内置组件/原生元素、禁止自定义组件 import 与“不生成单独原型 JSON 数据文件”的约束。
- `cd plugins/webxui && cargo test --offline`、Agent 前端/后端既有测试与 `git diff --check`。
- 验证结果（2026-12-30）：`workbench_stage_prompts_do_not_require_tailwind` 扩展断言通过（含 prototype 的 root/自定义组件/JSON 约束）；WebXUI 串行全量 190 passed；`skills/webxui` 已同步宿主并一致；`git diff --check` 通过。

## 更新：PageCodec 事件与源码模式例外

- ADR-0125 只补齐了锚点、组件与数据形状约束，仍沿用“标准 Svelte 事件”的泛化说法，导致原型代理生成函数事件后落入源码模式。事件必须 `createPageAction`、模板文字限制和源码模式例外由 [ADR-0138](0138-prototype-real-preview-and-codec-prompt.md) 补充；不放宽 PageCodec。
