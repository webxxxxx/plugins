# ADR-0148：工作台启动/返回时不得因上次页面选择自动跳编辑器

## 背景与事实

- 2026-12-30 用户反馈：“现在一启动 webxui 就默认打开了 test 页面是什么情况”。
- 工作台 `plugins/webxui/package/payload/web/projects/app.js` 的 `remember()` 把最近选择的 `{kind,fileId,page,...}` 写进 `localStorage["webxui.workbench.state"]`；`boot()` 先 `restore()` 该选择，再加载文件/文档，最后 `renderStage()`。
- ADR-0145 后，`renderPreview(file,page,seq)` 对 `file.svelte === true` 的页面直接 `openEditor(file.id, page.name)`（不再调 `svelte_build`）。因此如果保存状态是 `{kind:"page", fileId:"proj-fe8f063a987b", page:"test"}`，启动工作台会恢复页面选择 → `renderStage` → `renderPreview` → 立即跳转 `editor/svelte.html?...page=test`。
- 真实复现（headless，访问工作台前注入该 localStorage，再新 token 打开工作台）：最终 URL 为 `/plugin-ui/webxui/<token>/editor/svelte.html?project=proj-fe8f063a987b&page=test&file=proj-fe8f063a987b`，标题“WebXUI Svelte 编辑器”。这说明并非工作台默认入口变了，而是“上次选中页面恢复 + 页面直接进编辑器”的联动回归。
- 编辑器自身在无 `page` 参数时也会 `readActivePage` 恢复上次页面，这是编辑器内部行为；本次只处理工作台启动/返回路径，不改变编辑器中显式打开页面的记忆。

## 决策

1. 在工作台 `boot()` 恢复并加载文件之后、`renderStage()` 之前，如果恢复出的选中项是 `kind === "page"` 且对应 `file.svelte === true`，将它降级为 `{ kind: "project", fileId }`（项目总览），不调用 `openEditor`。启动/返回工作台时因此落在项目总览；显式点击页面/编辑按钮仍按 ADR-0145 进入编辑器。
2. 不改动 `renderPreview` 的显式点击行为，不改编辑器自身的 last-page 记忆，不改变工作台对数据表/复杂项目选择状态的恢复。
3. 增加工作台 UI 静态测试：断言启动路径存在“Svelte page 选择降级为 project”的处理，以及 `renderPreview` 仍会在用户显式选择页面时 `openEditor`。
4. 重装后真实浏览器验证：预置 `localStorage` 页面选择后打开工作台，最终 URL 停在 workbench、不跳编辑器；从工作台点击 test 页面仍进编辑器。

## 取舍与边界

- 启动时不再恢复“上次页面预览”是刻意行为：简单项目页面现在由编辑器承载，恢复预览会在返回工作台时立即再次跳转，形成进出循环。用户仍可在项目总览一键点击页面进入编辑器。
- 已保存的旧 localStorage 状态无需清理：boot 每次都会做降级；后续用户点击项目/数据表后 `remember()` 会写入新的状态。
- 只针对 `file.svelte === true` 的页面；旧非 Svelte 页面预览的恢复行为保留。

## 验证方式

- 单元/静态：`node plugins/webxui/scripts/workbench-ui-test.mjs` 断言启动降级与显式页面入口逻辑。
- 真实浏览器：打开工作台并写入 `webxui.workbench.state` 为 page/test 后重开新 token 工作台，最终 URL 不得包含 `editor/svelte.html`；随后点击 test 页面入口应跳转编辑器。
- 重装插件并确认 `D:\bd` 的用户 `home.svelte` 改动不变。

## 验证结果（2026-12-30）

- 工作台 UI 测试 `node scripts/workbench-ui-test.mjs` **46 passed**（新增启动降级断言），`node --check package/payload/web/projects/app.js` 通过；插件 Rust 全量 218 passed（本次无 Rust 改动）。
- 真实复现修复前（最终安装前）：预置 `localStorage["webxui.workbench.state"]` 为 `{kind:"page",fileId:"proj-fe8f063a987b",page:"test"}` 后打开新 token 工作台，最终 URL 跳到 `editor/svelte.html?project=proj-fe8f063a987b&page=test`。
- 修复后（WebXUI 0.3.211，最终 PID **16572**）：同一预置状态下打开工作台，最终 URL 停留在 `/plugin-ui/webxui/<token>/`，标题“WebXUI · 项目”，不再自动跳编辑器；随后点击项目总览的 `test` 页面入口，仍正常进入 `editor/svelte.html?project=proj-fe8f063a987b&page=test`。`D:\bd` 保持用户原有 `home.svelte` 改动。
