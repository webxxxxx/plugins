# ADR-0072：refine 后续指令保留图片上下文

- 状态：Accepted（2026-12-28；实施票 #171）
- 关联：WebXUI 源码 `spikes/editor-prototype/src/refine-chat.svelte.ts`、`RefineChat.svelte`、`src/edit-core/prompts/express.ts`、`tests/editor-refine-chat.test.ts`、ADR-0068、ADR-0070

## 背景

用户先用「修改为如图」上传参考图，因 Express 解析错误失败；随后在同一 refine 会话里发「如上图优化页面」（未重新传图），自动 refine 跑了 9 轮只做少量微调，用户反馈复刻度不到 50%。

## 事实

- refine 的 provider 每次只发送 system + 当前 user 消息（`refine-remote.ts` 的 `messages`），不会发送会话历史；当前 user 消息的图片只来自 `input.attachments`。
- `RefineChat` 发送后清空 `pendingAttachments`；`RefineChat` 单步与 `startAuto` 都把 `pendingAttachments + extraAttachments` 作为本次附件，但没有从历史 user 消息延续图片。
- 最新 refine session `refine-b2f...`：历史 user 消息「修改为如图」带 1 张图片（asset 仍在会话里），随后的 run「如上图优化页面」`attachments: []`，所以 9 轮都没有看到参考图；同时 Express prompt 第 12 条把图片写为“只作参考”，弱化了视觉复刻。
- 既有测试只覆盖「本次上传的图片进入当前 provider 输入」，没有覆盖后续消息沿用上一条图片。

## 决策

1. **后续指令沿用上一条图片**：`createRefineChat` 增加 `lastUserAttachments()`；当本次没有新待发附件时，`send()` 把上一条 user 消息的附件（含图片）带入本次 provider 输入；`RefineChat.startAuto()` 同样沿用。用户上传新图片时优先用新附件，不重复带旧图。
2. **视觉复刻提示**：Express 系统提示把附件图片明确为“目标视觉”，要求按图复刻整体布局、颜色、间距、圆角、字体层级、图标和背景；指令为“修改为如图/按图优化”时重建整页或选中子树，不要只做少量属性微调；保留已有 functionCall、数据绑定与 dataModel，除非目标要求改变。
3. **测试**：新增 refine chat 用例：先上传图片发送，再发不带附件的新指令，断言第二次 provider 输入仍带该图片且 kind=image。
4. 重新生成 edit-core/editor 资产并同步插件，发布 webxui 新版本。

## 取舍

- 只在本次没有新附件时沿用上一条图片，避免无界累积历史图片和请求体膨胀；用户要换图仍可上传新图。
- 不引入完整聊天历史到 refine provider（模型每轮仍是单轮视觉修改）；只补上图片上下文与视觉复刻指令。
