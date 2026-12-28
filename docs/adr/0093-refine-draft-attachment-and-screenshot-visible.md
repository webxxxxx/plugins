# 0093 草稿模式重复截图与自动截图可见

## 背景与事实

- 草稿模式开始自动 refine 时 `extraAttachments` 会抓当前草稿画板；同时 `startAuto`/`send` 会在没有待发附件时复用上一条用户消息附件（`lastUserAttachments`），并直接把两者拼接。之前带过页面截图的会话会把旧截图/旧生成截图一起带入新消息，造成“第一次发消息两张图”，其中旧图可能与当前草稿无关。
- 自动模式周期截图目前只追加到 provider 入参，不写入 `RefineRoundRecord`，自动日志不展示，用户看不到“第 3 个生效轮后发送了当前截图”。
- 草稿画板截图 DOM 截取可能返回纯白/内容缺失时目前仍直接使用；生成名 `draft-canvas.png` / `draft-layout.png` 可用于识别生成截图。

## 决策

- 新增 `mergeRefineAttachments` 到 `refine-attachments.ts`：
  - 若本次 extra 已包含图片截图，过滤 carried 中由系统生成的截图（`draft-canvas.png` / `draft-layout.png` / `canvas.png`），避免旧生成截图重复进入新消息；
  - 保留用户手动附件/参考图；
  - 按 dataUrl 或 URL 去重；
  - `RefineChat.svelte` 与 `refine-chat.svelte.ts` 统一使用。
- `RefineRoundRecord` 增加可选 `screenshot`（该轮发送给模型的当前截图）；自动运行截取后保存到该轮记录，并在 `RefineAutoLog` 轮次卡片显示可点击放大的缩略图（复用 RefineChat 图片查看器）与“当前截图”标签；AI 轮次详情默认折叠，截图缩略图放在折叠容器外保持可见，用户能看到每 3 个生效轮发送的图。
- 草稿 DOM 截图失败或返回空白时仍走既有线框兜底（保留现有降级路径）；后续如需像素级完整性再调整截图器。

## 验证

- 单测：合并逻辑去重/过滤系统旧截图/保留用户图；自动运行第 4 轮记录带 screenshot。
- 完整 vitest、构建安装。
