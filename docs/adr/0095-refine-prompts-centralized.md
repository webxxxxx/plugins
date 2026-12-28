# 0095 refine prompt 集中到 src/editor/prompts

## 背景与事实

- refine 相关提示词此前分散在 `refine-remote.ts`（系统提示/重试）、`refine-source-repair.ts`（组件指南）与 `draft.ts`（草稿规则文案）中；修改 prompt 需要跨业务文件搜索。
- 工作台 prompts 已在 `plugins/webxui/package/prompts/*.md`，是随包可配置模板，和编辑器前端 refine prompt 生命周期不同。

## 决策

- 新增 `src/editor/prompts/`：
  - `refine-system.ts`：`SOURCE_REFINE_SYSTEM_PROMPT` 与 `refineSystemPrompt(catalog)`；
  - `refine-component-guide.ts`：`refineComponentGuide(catalog)`；
  - `refine-retry.ts`：`refineRetryPrompt(reason)`；
  - `refine-draft.ts`：草稿上下文标题与规则常量；
  - `index.ts` 统一导出。
- 使用纯 TS 字符串/函数模块，不用 `?raw`，保证核心库测试与独立构建不依赖 Vite 资源导入。
- 原 `refine-source-repair.ts` 保留 `refineComponentGuide` 的 re-export 以兼容既有引用；业务文件只调用 prompt 模块。
- 工作台 `package/prompts` 不动。

## 验证

- 新增 prompt 模块测试：系统提示组合指南、重试提示带原因和 SEARCH 引导。
- 完整 vitest、构建安装。
