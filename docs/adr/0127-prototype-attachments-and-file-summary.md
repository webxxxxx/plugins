# ADR-0127：原型参考图直达 Agent，并修正改动文件汇总

## 背景与当前事实

- 2026-12-30 05:09 的原型生成会话中，Agent 通过 `webxui.svelte_file_write` 成功写出 `D:\test\webxui\pages\home.svelte`（9,354 字节，新 hash `85bb34e1cb0a1267`），`webxui.svelte_build` 构建通过；12 个 `imgprobe*.ps1`/`ascii.ps1` 是临时探针，已在结束前删除。
- Agent 最终回复也写明页面路径与构建结果，但 Agent 首页“改动文件 12 个”卡片全部是 PS1，没有 `home.svelte`，导致用户以为只交付了脚本。
- `plugins/agent/package/payload/web/extensions/produced-files/index.js` 只扫描本轮顶层 `write_file`/`edit_file` 的工具入参；真实页面通过 `tools_call` 包装的宿主能力 `webxui.svelte_file_write` 写入，因而不在卡片中。扩展也不检查文件在回合结束时是否仍存在，已经删除的临时 PS1 仍会显示。
- Agent 的内置工具与宿主工具目录没有可读取本地图片的 `read_image`；需求阶段 `req_chat_init`/`req_chat_add` 会把 `wb_requirement_mode` 返回的参考图 attachments 传给 `agent.chat`，但 `workbench.pipeline.json` 的 `proto_chat` 没有 `attachments` 输入。原型会话只能尝试 `read_file`（二进制 UTF-8 失败）后用 PowerShell + `System.Drawing` 逐像素测量参考图，产生了上述临时脚本。
- 参考图是需求附件（例如 `.scratch/todo/attachments/requirement/d5cce3286f2fb6b6.png`）；`agent.chat` 已支持把工作区图片导入内部附件并作为多模态图片输入（#198）。`wb_requirement_mode` 已返回当前需求的 `attachments`。
- 当前 `home.svelte` 在编辑器打开后还会触发 PageCodec 静态字面量/ARIA/SVG/动态文本限制；编辑器侧由 WebXUI 仓 ADR-0017、ADR-0018 单独修复。

## 决策

1. **原型阶段传递参考图**：在流水线的 `proto_open` 之后、`proto_prompt` 之前增加只读 `proto_attachments` 节点（调用已绑定的 `webxui.wb_requirement_mode`），`proto_chat.in.attachments` 读取它返回的需求附件；从 requirement 续跑或直接从 prototype 启动都能拿到同一份参考图。复用现有 `agent.chat` 图片导入路径，不新增 Agent 图片读取工具。
2. **提示词停止像素探针**：`prototype.md` 明确参考图/附件随本轮消息提供时直接查看，不要用 PowerShell/Python 逐像素测量，不要生成 `imgprobe*.ps1` 之类的临时脚本；视觉判断使用图片和项目样式/构建结果。同步 `skills/webxui` 源与宿主共享副本。
3. **改动文件卡片展开宿主调用**：produced-files 扩展递归展开 `tools_call`/`batch` 包装，识别 WebXUI `svelte_file_write`（规范名/显示名）的 `workspace`、`kind`、`name`，映射为真实 `webxui/pages|components/<name>.svelte` 路径；普通 `write_file`/`edit_file` 行为不变。
4. **只列出仍存在的最终文件**：新增 Agent 只读能力 `file_exists`（不读取内容，复用安全的路径解析），前端扩展通过 `context.actions.fileExists` 过滤已删除的探针文件；能力不可用或查询异常时保留显示，避免误隐藏交付物。
5. **不改旧接口语义**：`produced-files` 仍只在本轮结束后展示、不进入模型上下文；`chat`/文件/预览能力权限与路径边界不变。

## 取舍与边界

- 不给原型 Agent 增加新的任意文件系统访问权限；参考图仍走既有图片附件与 8MiB/工作区边界。
- `file_exists` 只返回存在性和元数据（不返回内容），`read_only` 自动放行；对已删除文件返回 `exists:false`。删除识别不解析任意 shell 命令，不靠猜测。
- 路径映射只覆盖明确的 Svelte 页面/组件写入能力；其它插件私有的写入工具若未通过标准文件工具暴露，未来需要各自接入映射或在返回结果中报告路径。
- 当前页面在编辑器中是否可编辑还依赖 WebXUI 仓 ADR-0017/0018；本 ADR 只负责参考图输入与 Agent 文件汇总。

## 验证方式

- WebXUI 流水线单测断言 `proto_chat` 传入 attachments 且 `proto_attachments` 输入含 project/requirement/effort；`cargo test --offline` 与前端 `workbench-ui-test` 全量。
- Agent extension 单测（Node）：顶层 write/edit、`tools_call`、`batch` 嵌套、WebXUI page/component 路径；已删除文件过滤；`cargo test`、`node tests/ui-dom.test.mjs`（本机若受 Edge `--dump-dom` 限制，用 CDP 真实页面冒烟补充）与 `size-lint`。
- 新 `file_exists` 能力测试（文件存在/不存在/越界拒绝与 manifest 一致性）、构建安装 Agent/WebXUI 后在真实会话确认参考图随原型 prompt 传入、改动文件卡片显示 `home.svelte` 而不显示已删除探针。
- 验证结果（2026-12-30）：Agent 全量 **213 passed**（含 `file_exists` 存在/缺失/越界用例和 manifest 能力一致性）；WebXUI 插件串行全量 **194 passed**（含 `proto_chat` 附件和 `proto_attachments` 节点结构回归）；新增 `produced-files.test.mjs` 通过（`tools_call`/`batch` 展开、Svelte page/component 路径、删除过滤、动作桥）；WebXUI 源码 `pnpm test` 188 文件 / **1418 passed**，真实 `home.svelte` 已通过 PageCodec 解析/往返/编译；`size-lint` 仍为既有 5 条违规（`agent.js` 生产行数还减少 3 行），`git diff --check` 通过。已构建并替换安装 Agent 0.41.153、WebXUI 0.3.211，安装二进制 SHA-256 与构建产物一致；WebXUI 插件包内含最新编辑器 bundle `svelte-DvqmuDc8.js`，`D:/svcd/data/skills/webxui` 已同步且与源一致。
