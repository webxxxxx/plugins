# ADR-0139：svelte_build 可选生成页面 Island Bundle

## 背景与事实

- WebXUI 编辑器要把源码模式 Svelte 页面直接挂载到 Shadow DOM 画布（WebXUI 仓 ADR-0020），不再用 iframe；画布运行时需要每个项目页面的可挂载编译产物，而不是整个 `index.html` 应用。
- 现有 `svelte_build({ project_id })` 只执行 `pnpm run build`（主应用 Vite 构建），产物是 `webxui/dist/index.html` 和带 hash 的 assets；它不能直接给编辑器提供页面组件的 `mount` 入口。
- 标准项目 `webxui/lib/pages.ts` 已 eager 导入全部 `pages/*.svelte`，`webxui/app.css` 导入全站样式；`vite.config.ts` 使用 `@sveltejs/vite-plugin-svelte`。
- 已在真实 `D:\bd` 上做原型验证：在 `webxui/dist` 生成临时 Vite library 入口（导入 `../lib/pages` 和 `../app.css`，导出 `mountPage(name,target)`），执行 `pnpm exec vite build --config dist/.webxui-island-vite.config.ts`，生成 `island.js` 90,742 字节与 `island.css` 23,255 字节（114 个模块、无外部 import）。在 Shadow DOM 中挂载 `home` 得到 94 个带 `data-wx-id` 的节点，按钮颜色/尺寸正确且无 console error。
- 用户已否决 iframe 画布；不接受“编译后转 PageDoc”/SSR 静态快照作为完整可编辑方案。此能力只服务编辑器画布，不改变主应用发布、G2 截图或 Agent 的构建语义。

## 决策

1. `svelte_build` 增加可选布尔参数 `island`（默认 false）。传 `island:true` 时，在主应用构建成功后，再生成临时入口/配置并执行第二个 Vite library 构建；`island.js` 自包含，`island.css` 提取全部页面/组件/全局样式。返回值新增 `island: { js, css }`。
2. 生成器只写 `webxui/dist` 下的临时入口/配置和 `dist/islands/` 输出；不改 `pages/`、`lib/`、Vite 配置或其他 tracked 文件。临时文件在构建后清理；产物可被下一次主应用构建覆盖/删除。
3. 输出契约固定为 `dist/islands/island.js` 和 `dist/islands/island.css`，便于编辑器直接读取文本、以 Blob URL 动态 import，不需要再新增读取能力或跨域模块请求。没有 `island:true` 时不执行第二个构建、不读取 island 产物，现有的 `ok/stage`、`workspace/scope`、`preview_path`、`stdout/stderr` 形状保持不变。
4. island 构建失败时，`svelte_build` 返回 `ok:false, stage:"island"` 和可读错误，不返回只能静态展示的假 bundle；编辑器必须显示失败，不允许无提示回退 iframe。工作树/缺失 `lib/pages.ts`/缺失 `app.css` 同样明确失败。
5. 同步更新 manifest 的 `svelte_build.inputSchema`（`island` 布尔可选）、skills/webxui 与 README 的说明；不新增独立能力名，不改变 `tools_search` 中既有工具名。

## 取舍与边界

- island 入口只挂载 `pages/*.svelte` 组件，不导入 `lib/App.svelte`、router 或未来项目自定义应用级 provider；页面依赖应用级 context/全局外壳时可能无法独立运行。这是第一版明确边界；需要完整应用 runtime 时另立 ADR。
- 生成配置仅使用 Svelte 插件、项目 root 和依赖图中的相对导入；项目自定义 Vite 别名/插件暂不支持。失败按 island stage 暴露，不静默忽略。
- `island.js`/`island.css` 包含所有页面和其依赖，体积随项目增长；编辑器的首次构建会多一次 Vite 构建，后续页面切换使用编辑器内存缓存。性能优化（按页/按哈希缓存、dev server）不在第一版范围。
- 这是给编辑器 Shadow DOM 用的构建产物；正式发布、G2 截图与工作台预览仍走原主应用构建和预览服务，不依赖 island 入口。

## 验证方式

- Rust 单测覆盖 `island` 参数解析、生成器内容/路径、island 构建缺失前置文件时的错误 stage；`svelte_build` 无 `island` 的现有测试保持。
- WebXUI 编辑器全量前端、typecheck、`build:editor`；浏览器冒烟使用假 island JS 验证 Shadow DOM 挂载、点选与 AST 写回；真实 Vite island 构建在 `D:\bd` 执行并检查 `island.js`/`island.css` 与运行时。
- 插件全量 Rust 测试、工作台前端测试、`svelte_build` 真实宿主验证；确认未传 `island` 的现有工作台/Agent 构建输出未回归。
- 验证结果：
  - 新增 `svelte_islands` 单测 2 项通过（生成器自包含、缺 `pages.ts` 时不写项目文件并返回 `stage:"island"`）；全量 Rust **210 passed**，工作台前端 **44 passed**；`workbench_stage_prompts_do_not_require_tailwind` 在最终 prompt 文案上通过。
  - 真实宿主调用 `webxui.svelte_build({project_id:"proj-9aa71b222992"})`：`ok:true`、无 `island` 字段；调用 `{project_id, island:true}`：`ok:true`、返回 `island.js` 86,456 字符 / `island.css` 23,253 字符，对应磁盘文件 90,742 / 23,255 字节。生成的 `island.js` 含 `mountPage`、无外部 import；`dist/islands/island.js|css` 可由预览服务稳定提供。
  - 安装后的 WebXUI 0.3.211（PID 43060）编辑器源码页画布使用该 island 在 Shadow DOM 中挂载，真实 `D:\bd` 的 `home`/`search` 无 iframe，点选与属性/文本编辑通过（详见 WebXUI 仓 ADR-0020 与 runbook §100）。
  - 宿主共享技能 `D:\svcd\data\skills\webxui` 的 `SKILL.md`、`REFERENCE.md`、`reference/frontend.md` 已与仓库源哈希一致。
  - 已知边界：island 入口不包含应用 shell/router，使用标准 `lib/pages.ts` 与 `app.css`，仅配置 Svelte 插件；自定义 Vite 插件/别名、应用级 context、window 全局隔离、结构编辑不在第一版范围。
