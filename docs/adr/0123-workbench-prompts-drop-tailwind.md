# ADR-0123：工作台阶段 prompt 不再要求 Tailwind

## Context

- ADR-0077 已移除标准工程模板的 Tailwind：`standard_project.rs` 的脚手架 `webxui/package.json` 只写 `svelte`、`@sveltejs/vite-plugin-svelte`、`typescript`、`vite`，`vite.config.ts` 不引入 `@tailwindcss/vite`，`app.css` 只保留 tokens/responsive/interactions 入口；现有测试明确断言没有 `tailwindcss` 依赖。
- 但 `plugins/webxui/package/prompts/` 的需求初始/新增、原型、开发票据、规格复核、完成核对仍把 “Vite + Svelte 5 + Tailwind” 写成架构约束，并要求 “spec/票必须要求标准 Svelte/Tailwind 实现”。`standard_project.rs` 的模块注释与脚手架 README 仍写 Tailwind。
- 宿主共享技能源 `plugins/skills/webxui/`（同步到 `D:/svcd/data/skills/webxui/`）也仍写 Tailwind；原型 prompt/skill 虽已要求直接写 Svelte 页面，但 `.workbench/prototype-confirmation.json` 容易被误解为要 AI 生成 JSON 数据，实际上它只是 G2 的工作台内部只读基线。
- 结果：模型按 prompt 生成 Tailwind class/配置，但新项目没有 Tailwind 依赖或 Vite 插件，页面构建失败或样式不生效；用户看到实施 prompt 与实际脚手架矛盾。

## Decision

- 以 ADR-0077 的脚手架事实为准：各阶段 prompt 统一改为“标准 Vite + Svelte 5 工程（项目现有样式体系）”，不要求 Tailwind；页面布局/样式使用项目已有 CSS、内置组件样式和 `webxui/styles/` 令牌，不写 Tailwind class，除非项目自身已声明并配置 Tailwind（旧项目兼容）。
- 同步清理 `standard_project.rs` 的模块注释与脚手架 README 里的 Tailwind 描述；不向新脚手架增加 Tailwind 依赖，不改旧项目磁盘模板。
- 同步清理 `skills/webxui/` 源与宿主共享技能副本的 Tailwind 文案；原型阶段明确示例数据内联在 `.svelte`/同目录 `.ts` 中，不要求单独 JSON 数据文件、不强制接后端 state，`.workbench/prototype-confirmation.json` 仅作为 G2 内部只读基线，不由 AI 创建/修改。
- 架构约束仍保留：`webxui/pages/*.svelte` 页面源、`webxui/components/*.svelte` + `component.json`、`webxui/lib/webxui/` 宿主 SDK、标准 Svelte 事件/runes、后端 state 持久化、sessionStorage 临时状态、不使用 A2UI/current.json/functionCall/UiStore/旧 AOT。

## Verification

- WebXUI 测试读取 `package/prompts/*.md`，断言不含 `tailwind`（大小写不敏感），且 `standard_project` 仍断言模板无 Tailwind 依赖。
- 重新渲染六个阶段 prompt 变量无缺失；`cd plugins/webxui && cargo test --offline`、`git diff --check`。
- 验证结果（2026-12-30）：`workbench_stage_prompts_do_not_require_tailwind` 通过（同时断言 `skills/webxui` 源/宿主副本无 Tailwind 与 data-wx-id 约束）；WebXUI 串行全量 190 passed；`skills/webxui` 已同步到 `D:/svcd/data/skills/webxui` 并逐文件 SHA 一致；`git diff --check` 通过。
