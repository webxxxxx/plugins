# 0086 AI refine 图片走宿主 blob 上传

## 背景

- refine 之前把截图压缩成 base64 data URL 放进 `messages`，大图会触发宿主 plugin-ui RPC 1 MiB 帧限制/模型 HTTP 413，压缩又会糊。
- 宿主/openai 组件已支持图片 blob：插件参数里的 `{"$blob":"<id>"}` 由宿主物化为 `{path,size}`，openai.chat 支持内容块 `{"type":"image_url","blob":{...}}`（读取本地文件并转模型所需图片），单张上限 20 MiB。
- WebXUI `refine` capability 会原样把 messages 透传给 `openai.chat`，因此只要编辑器先 uploadBlob，再把 `$blob` 放进 refine 参数即可。

## 决策

- `PluginApi` 增加可选 `uploadBlob(file)` 与 `blobArg(id)`；插件宿主适配器/独立标准适配器转发到 plugin-ui 的 `uploadBlob`/`blobArg`。
- `refine-remote` 构造用户消息时：若宿主支持 blob 上传，把附件 data URL 还原为 Blob 上传，内容块使用 `{type:"image_url", blob:{$blob:id}}`（或 blobArg 返回对象）；不再把图片 base64 放进 RPC 帧，也不压缩画质。
- 无 blob 能力的环境（测试/旧宿主）保留压缩 data URL 兜底。
- 宿主/模型限制：单张图片仍受附件校验 5 MiB 和 openai 单图 20 MiB 限制；blob 走 `/api/v1/blobs` 传输面。

## 验证

- 单测：有 uploadBlob 时 refine 消息使用 blob 引用并上传 Blob；无 blob 时保留原图 data URL。
- 真实编辑器附截图 refine：消息成功送达模型，无 413；服务日志无超大帧。
