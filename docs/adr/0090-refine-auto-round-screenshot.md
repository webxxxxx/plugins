# 0090 AI refine 自动模式每 3 轮附带当前页面截图

## 背景与事实

- 自动 refine 引擎 `src/editor/refine-run.ts` 每一轮把 `state.attachments` 原样传给 provider；用户附件只在开始时抓一次，长自动运行期间模型看不到当前画布结果。
- 草稿模式在开始时通过 `extraAttachments` 截一次草稿画板；标准画布没有截图附件。
- 画布表面 `[data-canvas-surface]` 包含当前（含自动预览）PageRenderer 渲染；`modern-screenshot` 已用于草稿截图制，可过滤 `.canvas-overlay` 等编辑叠加层。
- 前端 blob 上传通道已接好，截图附件会自动 uploadBlob 走 `$blob`，不把 base64 塞进 RPC。

## 决策

- `RefineRunOptions` 增加 `screenshot?: () => Promise<RefineAttachment | null>` 与 `screenshotEveryRounds?: number`（默认 3）；`createRefineAuto` 透传。
- 自动运行按“有实际改动的轮次”（acceptedIds 非空）计数；累计 3 个生效轮后，在下一轮调用 screenshot，将返回的图片附件追加到该轮 provider input.attachments；空提案/跳过轮不推进周期；截图失败返回 null 不阻断运行。
- 新增 `spikes/editor-prototype/src/refine-screenshot.ts` 的 `canvasScreenshotAttachment()`：截取当前 `[data-canvas-surface]`，白底、过滤画布叠加层，返回 PNG 附件。
- App 的 screenshot 回调：草稿模式继续截草稿画板（`draftScreenshotAttachment`），标准画布调用 `canvasScreenshotAttachment`。
- 交互聊天单轮模式（无 `round`）不自动附图；用户附件行为不变。

## 验证

- 单测：自动运行 4 轮，screenshot 只在第 3 轮被调用并追加到该轮 attachments；第 1/2/4 轮不带自动截图。
- 完整 vitest、编辑器构建安装；真实自动 refine 3 轮冒烟确认请求中截图走 blob。
