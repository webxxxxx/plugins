# 0094 草稿 refine 上下文改为 Svelte 语义且消息摘要不暴露上下文 JSON

## 背景与事实

- 草稿模式 `draftPromptContext()` 仍输出旧 A2UI 文案“最终请还原为标准 A2UI 流式布局”，并在 `RefineRun` 中拼到 `providerInstruction` 后面；`refine-remote` 用整个 `input.instruction` 作为提案 summary，自动日志的轮次 summary 就把整段草稿画板 JSON 显示在消息里。
- 当前 refine 输出协议是 `.svelte` 源码 / SEARCH-REPLACE 补丁，草稿坐标只是空间意图，不是要求模型输出 A2UI JSON。

## 决策

- `draftPromptContext()` 文案改为“最终请还原为可编辑的标准 Svelte 页面结构（PageDoc）”，去掉 A2UI 表述；坐标/节点信息仍作为模型内部上下文。
- `RefineInput` 增加可选 `goal`（用户原始目标）；`refine-chat` 与 `refine-run` 传入，`refine-remote` 提案 summary 优先使用 `goal`，避免把内部上下文 JSON 作为消息摘要展示。
- 用户消息仍显示原始指令；模型仍收到页面源码 + 草稿意图上下文。

## 验证

- 单测：草稿上下文不含 A2UI 且含 Svelte/PageDoc；provider 在 instruction 含上下文时 summary 只取 goal。
- 完整 vitest、构建安装。
