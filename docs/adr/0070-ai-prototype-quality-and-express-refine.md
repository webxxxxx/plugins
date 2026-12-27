# ADR-0070：AI 原型质量、Express refine 容错与原型重做入口

- 状态：Accepted（2026-12-28；实施票 #169）
- 关联：`plugins/webxui/package/prompts/{prototype,dev-ticket}.md`、`plugins/webxui/src/workbench/flows.rs`、WebXUI 源码仓 `src/editor/express/parser.ts`、`assets/edit-core.js`、ADR-0068、ADR-0069

## 背景

todo 重新生成（req-0009）过程中暴露三个体验问题：
1. 原型阶段生成的 `webxui/current.json` 视觉/内容质量差：页面把「原型基线（req-0009）…」实现说明渲染成正文 `protoNote`；主列表没有示例任务数据，评审时只有空骨架；菜单项常驻页面；整体未对照原始参考图 `D:\\test\\.scratch\\test\\attachments\\requirement\\798b752b9d0ae580.png` 还原。
2. 编辑器 AI refine 反复报 `Express 第 5 行第 78 列：期望 :，收到 =`，run 状态 `stopped / provider-error`；用户要求「修改为如图」无法应用。
3. 开发票 7 的 agent 在写代码前做了 200+ 次工具调用，阅读已安装 WebXUI 插件的 payload、二进制字符串、`source-kit.json`、编辑器 bundle 来逆向发布/编译链，迟迟没有修改 `webxui/`。

## 事实

- `prototype.md` 只要求「snapshot 保持最小」，没有要求读取参考图/基线 spec、填充示例数据、隐藏浮层、禁止把实现说明写进 UI；req-0009 无附件，真实参考图在 req-0003 spec 中（路径 `.scratch/test-req-0003/../attachments/requirement/798b752b9d0ae580.png`），原型 agent 没有加载它。
- 当前原型 `current.json` 的 `protoNote` 文本为「原型基线（req-0009）：单页 home；菜单为首页浮层…」；`menuOverlay` 相关按钮在预览中直接可见；`viewTasks` 没有示例数据。
- `src/editor/express/parser.ts` 的语句层和参数层都兼容 `=` 与 `:`，但对象字面量 `parseValue` 的 map 分支只调用 `expectPunct(":")`；模型在 `style={background = "surface-2"}` 或嵌套对象里写 `=` 时解析失败。`refine-remote.ts` 会重试 3 次并把 `refineRepair` 反馈给模型，但模型重复相同写法后最终以 provider-error 停止；refine session 只保留错误，未保留原始响应。
- `dev-ticket.md` 要求读取事实/ADR，但没有禁止读取已安装插件源码/内部生成物；agent 把「验证标准发布/真宿主点击」误解成要自己逆向平台编译链。
- `wb_pipeline_start` 只接受 `project_id` 和 `start_stage`，不接收 `requirement_id`/`effort`，无法只为已有需求从 prototype 重跑；`wb_requirements_implement` 在已有 spec 和 tickets 时会从 development 续跑，因此 G2 后发现原型质量差时不能只重做原型。

## 决策

1. **原型提示词**：`prototype.md` 必须要求读取需求、当前 spec、基线 spec/参考图（存在时用 read_image）与当前 `webxui/current.json`；按参考图和已确认基线还原布局/视觉/文案；禁止把需求编号、AC、spec、实现说明、protoNote、占位提示等写进产品 UI；动态列表/卡片必须带代表性示例数据（如 2–3 条任务及分组/排序展示态）供评审；浮层/菜单默认隐藏或有可见触发器；结构从简、视觉与内容必须完整可评审。
2. **开发提示词**：`dev-ticket.md` 明确「不要逆向已安装插件的 payload、二进制、source-kit、编辑器 bundle 或插件源码来找实现细节；使用已加载的 webxui 页面工具与文件编辑；平台工具失败记录明确错误/票据失败，不要继续在平台内部探查；先落最小可编译实现再验证」。
3. **Express 对象字面量兼容 `=`**：`parser.ts` 的 map 分支接受 `:` 或 `=` 作为字段分隔符（与语句/参数层一致）；保留语法错误提示；新增单测覆盖 `style={background = "surface-2", borderRadius = 12}` 及嵌套对象。
4. **原型重做入口**：`wb_pipeline_start` 接受可选 `requirement_id`/`effort` 并透传到 flow input；G2 后发现原型质量差时，可取消当前 run 后只从 `prototype` 阶段重跑该需求，不重做需求/规格/票据。保持原有 `project_id`/`start_stage` 行为和活跃 run 去重。
5. **题库/文档**：更新 ADR/runbook；WebXUI 源码仓提交 parser 修复并重新生成 `edit-core.js`；插件 release 后重新生成 todo 原型并重新走 G2。

## Implementation

- `plugins/webxui/package/prompts/prototype.md` 重写为参考图/基线优先、禁止内部说明文字、动态列表示例数据、浮层默认隐藏等质量硬要求。
- `plugins/webxui/package/prompts/dev-ticket.md` 增加开发阶段边界，禁止逆向已安装插件内部生成物。
- WebXUI 源码 `src/editor/express/parser.ts` 对象字面量兼容 `=`；`tests/editor-express.test.ts` 新增用例；重新生成 `edit-core.js`、`source-kit.json`，重建 editor bundle 并同步插件 `package/payload/web/editor`。
- `plugins/webxui/src/workbench/flows.rs` 的 `wb_pipeline_start` 透传可选 `requirement_id`/`effort`；`tests.rs` 补断言。

## 取舍

- 不放宽 Express 的其它语法（`$/path = value` 仍按既有规则拒绝）；仅对象字段分隔符容错。
- 原型示例数据只是评审态，开发阶段需改为后端 state 加载；不要求原型连真实数据。
- `wb_pipeline_start` 仍不允许跨需求并发原型；同一项目已有活跃 run 时仍先去重，不改变调度语义。

- WebXUI 源码：`pnpm vitest run tests/editor-express.test.ts` **11 passed**（含新增对象字段 `=` 用例）。
- 插件全量 `cargo test`：**253 passed**（含 `wb_pipeline_start` 透传断言）。
- editor bundle 已重建并同步；`edit-core.js`/`source-kit.json` 已更新。
- 发布 webxui v0.3.204 后，用 `wb_pipeline_start(project_id, requirement_id, effort, start_stage=prototype)` 重新生成 todo 原型。

