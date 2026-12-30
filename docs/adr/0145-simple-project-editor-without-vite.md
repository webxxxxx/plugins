# ADR-0145：简单项目页面编辑与预览不依赖 Vite

## 背景与事实

- 2026-12-30 用户报告：在简单项目 `proj-fe8f063a987b`（工作区 `C:\Users\zh\.webxui\projects\test-996e84c1`）新建页面 `test` 后，第一次能打开但不能编辑；回到主页再打开时提示：
  `Svelte 页面预览失败：项目 proj-fe8f063a987b 不是标准 Vite 工程：缺少 C:\Users\zh\.webxui\projects\test-996e84c1\webxui\package.json`。
- 该死工作区只有 `.webxui/project.json` 与 `webxui/` 下的 `components/forms/host/lib/pages/service/shared/styles`，没有 `webxui/package.json`、`vite.config.ts` 等 Vite 工程文件。
- 工作台 `plugins/webxui/package/payload/web/projects/app.js` 的 `renderPreview(file, page, seq)` 对 `file.svelte === true` 的页面调用 `invoke("svelte_build", { project_id: file.id })`；`src/svelte_pages.rs::build` 约 627 行检查 `webxui/package.json`，缺失即返回“项目 … 不是标准 Vite 工程：缺少 …”，随后 `renderPreview` 的 `catch` 在约 812 行弹出 `Svelte 页面预览失败：…`。
- 编辑器本身（WebXUI ADR-0025）已在浏览器内用 `svelte/compiler` 编译预览，源码来自插件的 `svelte_preview_sources` 只读能力，不调用 `svelte_build`、不需要 Node/pnpm；工作台这条路径却仍把 Svelte 页面交给 Vite 构建。
- 新页面模板在 `src/files.rs` 约 379 行由 `save_file` 新增页面时写入：
  `<main data-wx-id="root" class="p-6">\n  <h1 class="text-2xl font-bold">{title}</h1>\n</main>`。
  其中 `<h1>` 没有 `data-wx-id`。WebXUI 经典 `parseSveltePage` 因此报“组件 h1 缺 data-wx-id”，编辑器退到扩展语法只读模式；用临时探针验证：旧模板经典解析失败、扩展语法投影成功（6 个节点），给 `<h1>` 加上 `data-wx-id="title"` 后经典解析得到 `[main, h1]`。这正是“能打开但不能编辑”。
- 当前 `workbench::store::create_project` 对新简单项目仍调用 `standard_project::ensure_scaffold` 与 `install_builtin_components`；标准工程文件可以作为可选完整构建/导出/发布脚手架保留，但简单项目的页面编辑与预览不能再依赖它。

## 决策

1. **工作台 Svelte 页面统一进入浏览器编辑器**：`projects/app.js` 的 `renderPreview` 遇到 `file.svelte === true` 时直接 `openEditor(file.id, page.name)` 并返回，不再调用 `svelte_build` 或 `invoke("status")`，不再用 iframe 加载 `/svelte/<project>` 预览路由。简单项目页面的打开、切换后再次打开、编辑和预览都由 `editor/svelte.html` 的浏览器内编译完成，不依赖 Vite/Node，也不需要 `webxui/package.json`。旧的非 Svelte 页面预览分支保留。
2. **新页面模板可被经典 PageCodec 解析**：`files.rs` 新增页面模板给标题节点 `data-wx-id="title"`；同时把无效的 Tailwind 工具类改为等价的内联样式（`main` 的 `padding: 24px`、`h1` 的 `font-size: 24px; font-weight: 700`），简单项目即使没有 Tailwind/脚手架也能得到预期初始样式。
3. **旧模板安全迁移**：`svelte_pages::read` 读取页面源码时，仅当源码与旧的“空脚本 + `main data-wx-id=root class=p-6` + 无锚点 `h1 class=text-2xl font-bold`”模板逐字匹配（标题任意但不含换行/尖括号）时，原子写回新模板并返回新源码与 hash；其他任何源码（含用户改过的页面、组件）保持原样，不做通用改写。旧简单项目里的 `test.svelte` 第一次在编辑器打开时即自动修复，随后可正常进入经典编辑模式。
4. **文档与测试**：更新插件 README、工作台 runbook 与宿主技能说明；`workbench-ui-test.mjs` 断言工作台不再调用 `svelte_build` 且 Svelte 页面走 `openEditor`；Rust 测试覆盖新模板锚点与旧模板迁移（不匹配源码不动）。

## 取舍与边界

- 不删除 `create_project` 的 Vite scaffold，也不删除 `svelte_build`/发布/导出路径；简单项目只是“编辑/预览不需要 Vite”，标准工程文件仍是可选完整构建与发布的前提。无 scaffold 的旧简单项目也能编辑和预览。
- 简单项目点击页面现在会直接进入编辑器（等价于原来的新建页/编辑图标入口），不再在工作台内嵌 `/svelte/<id>` iframe；这是移除对构建产物依赖后的统一入口。
- 迁移只识别完全一致的旧自动生成模板，避免误伤用户源码；不会改写 `webxui/components` 或其他文件。首次读取会写盘一次，之后源码稳定。
- 浏览器内编译的已知边界（第三方 npm import、`import.meta`、`?raw`、动态 import、二进制资源 import）仍沿用 ADR-0025/0144，不在本决策中扩大。

## 验证方式

- `node plugins/webxui/scripts/workbench-ui-test.mjs`：工作台 UI 静态/纯逻辑测试全部通过，包含不调用 `svelte_build` 和 Svelte 页面走 `openEditor` 的断言。
- `cargo test --offline svelte_pages`：新模板含 `data-wx-id="title"`，旧模板迁移后含锚点且 hash 与读回源码一致，非模板源码不被改写。
- WebXUI 解析探针/测试：用新模板源码调用 `parseSveltePage` 得到 `[main, h1]`，不再进入只读扩展模式。
- 重装插件后在真实简单项目 `proj-fe8f063a987b` 验证：从工作台打开旧 `test` 页面不出现 `svelte_build` RPC、不出现 Vite/`package.json` 错误，页面进入可编辑画布；迁移后页面源码含 `data-wx-id="title"`。不修改 `D:\bd` 用户的 `home.svelte`。

## 验证结果（2026-12-30）

- Rust：`cargo test --offline svelte_pages` 8 项通过（新增模板锚点、旧模板迁移一次、编辑过的页面与组件不迁移）；webxui 插件 Rust 全量 **217 passed**；工作台 UI **45 passed**（含不调用 `svelte_build`、Svelte 页面走 `openEditor` 的静态断言）；`node --check plugins/webxui/package/payload/web/projects/app.js` 通过。
- 真实简单项目（重装 WebXUI 0.3.211，最终 PID 1588）：工作区 `C:\Users\zh\.webxui\projects\test-996e84c1` 没有 `webxui/package.json`；从工作台总览点击页面 `test` 直接进入 `editor/svelte.html?project=proj-fe8f063a987b&page=test`。旧模板在首次 `svelte_file_read` 时迁移为带 `data-wx-id="title"` 的内联样式模板；编辑器处于经典编辑态（无 `data-source-page-preview`、无语法面板、`data-preview-mode="false"`，结构树 `main root` + `h1 title`），选中 `title` 后在属性面板把标题改为“简单项目可编辑”，文件自动写回；再恢复为 `test`，再次写回。全程请求计数：`svelte_build` **0**、`get_file` 2、`svelte_file_read` 2、`svelte_file_write` 2，页面无 Vite/`package.json` 错误。
- 迁移后的真实页面源码为带 `data-wx-id="root"`（`style="padding: 24px"`）与 `data-wx-id="title"`（`style="font-size: 24px; font-weight: 700"`）的可编辑模板，标题文本保持 `test`；用户原有 `D:\bd\webxui\pages\home.svelte` 改动未触碰，`D:\bd` 状态仍只有该文件修改。
- 安装包内编辑器主包 `svelte-BCxoZSUI.js`、CSS `svelte-r0MpGk7a.css` 与构建产物 SHA-256 一致；`svelte_build` 仍作为可选完整构建/导出保留，简单项目页面编辑/预览不再经过它。
- 后续安装更新（2026-12-30，草稿变换修复）：编辑器主包更新为 `svelte-BnQpo96E.js`、安装 PID 7636；简单项目真实页面草稿模式已验证图片/文字/容器选框对齐，见 WebXUI ADR-0026 与 runbook §106。
- 后续安装更新（2026-12-30，AI 截图素材修复）：编辑器主包更新为 `svelte-BIfyYGcU.js`、安装 PID 2004；简单项目草稿 AI Refine 截图已验证包含任务卡片图片，见 WebXUI ADR-0027 与 runbook §107。
- 后续安装更新（2026-12-30，草稿图片保护）：编辑器主包更新为 `svelte-pXJJItyx.js`、安装 PID 1796；简单项目草稿小删除框不再触发 AI 删除任务卡片图片，见 WebXUI ADR-0028 与 runbook §108。
- 最终安装（2026-12-30，含源码 ZIP 导出修复）：WebXUI 0.3.211 PID **1532**，主包 `svelte-pXJJItyx.js`；简单项目无 `Cargo.toml` 时也能导出源码 ZIP，见 ADR-0146 与 runbook §109。
- 最终安装更新（2026-12-30，源码 ZIP 补齐构建脚手架）：WebXUI 0.3.211 PID **11036**，简单项目导出的 ZIP 现含 `build.sh`、`build.json`、`Cargo.toml`、`package/manifest.json` 等标准构建文件，原工作区不被补写，见 ADR-0147 与 runbook §110。
- 最终安装更新（2026-12-30，工作台启动恢复修复）：WebXUI 0.3.211 PID **16572**；启动/返回工作台不再自动打开上次的 `test` 页面编辑器，显式点击页面仍进入编辑器，见 ADR-0148 与 runbook §111。
