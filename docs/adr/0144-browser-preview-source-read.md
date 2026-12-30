# ADR-0144：浏览器实时预览的只读项目源码能力

> 更新（blob 传输）：`svelte_preview_sources` 支持可选 `blob:true`：插件把完整源码结果写成宿主 blob（`svcd_plugin::blob::BlobWriter`），返回 `structuredContent.$blob`，避免大 JSON 占用 RPC 帧；RPC 分页保留为旧宿主/无 blob 能力时的兜底。编辑器通过 `invokeResult` + `/api/v1/blobs/<id>` 读取。

## 背景与事实

- WebXUI ADR-0025 把编辑器预览与 AI Refine 从 Node/Vite island 构建改为浏览器内 Svelte 编译，编辑器需要一次性读取项目 `webxui/` 下的页面、组件、TS/TSX helper、`.svelte.ts`、CSS 与 JSON 源码来解析相对 import。
- 现有 `svelte_file_read` 只支持单个 page/component（`kind` + `name`），无法读取 `components/layout.ts`、`service/*.ts`、`lib/*.ts`、`app.css`、`styles/*.css`；现有 `svelte_build({island:true})` 需要 Node/pnpm，与无 Node 预览目标冲突。
- 编辑器与插件同属 WebXUI 信任边界；源码读取应保持只读、限制在已登记项目的 `webxui/` 目录、跳过依赖/构建/缓存/历史目录，并设置大小上限。
- 插件 `package/manifest.json` 的能力声明与 `src/main.rs` 的 `CAPABILITIES` 必须一致（已有测试强制）。

## 决策

1. 新增只读 capability `svelte_preview_sources`：
   - 参数为 `project_id`，可选 `blob`、`after`（上一页最后一个路径游标）与 `limit_bytes`（默认 250000，限制在 16 KB–1 MB）；通过工作台项目记录解析主工作区，读取 `<workspace>/webxui/` 下的源码。
   - 返回本页 `files`（相对 `webxui/` 的 POSIX 路径 → UTF-8 源码）、`next`（下一页游标，结束为 null）、`chunk_bytes`、`root`、`workspace`，以及 `built`（`webxui/dist/index.html` 是否存在）。`built` 只用于编辑器决定“独立打开”是否可用，不参与编译。
   - 收集扩展名：`.svelte`、`.ts`、`.mts`、`.js`、`.mjs`、`.css`、`.json`；跳过 `node_modules`、`dist`、`.vite`、`.git`、`tests`、`target`、`out`、`.workbench`、`.scratch`、`versions`；跳过 `.d.ts` 和非 UTF-8 文件。
   - 单文件超过 2 MiB 会跳过并列入 `skipped`；总数超过 4096 或总大小超过 16 MiB 时返回明确错误，不截断源码；所有路径从项目根内部拼接，不跟随符号链接/越界路径。
   - 该能力不调用 Node、pnpm、Vite，也不写文件。
2. 在 `src/main.rs` 注册能力并更新 `package/manifest.json` 的 `capabilities`；补齐 Rust 测试（目录过滤、大小限制、返回 `built` 标记）与声明一致性测试。
3. 相关文档同步：插件 README、工作台 runbook、宿主技能说明更新“编辑器预览/AI Refine 不需要 Node；`svelte_build` 是可选完整构建/导出”；ADR-0143 补充浏览器预览替代 Node 构建的事实。
4. 保留 `svelte_build` 及 pnpm 工具目录修复，不破坏已有完整构建/导出能力与测试。

## 取舍与边界

- 能力只读、只在已登记项目内。实测 `D:\bd` 约 1 MB / 256 个文本文件，宿主 RPC 单帧上限约 1 MiB，一次返回全部源码会导致控制请求超时（收集本身约 8 ms）；因此大结果走宿主 blob（`blob:true`，约 1.16 MB blob；RPC 只返回 `$blob`/size），RPC 分页（约 250 KB/页）作为不支持 blob 时的兜底。编辑器按项目缓存，当前页面源码通过快照覆盖。
- 不解析/不转换源码：Svelte/TS/ESM 编译完全在编辑器浏览器内完成；插件不引入第二套编译器。
- 只收集项目内模块；不支持第三方 npm 包源码读取，浏览器编译器会对这类 import 明确报错，而不是静默调用 Node。

## 验证方式

- Rust 单测覆盖收集文件、跳过目录、大小限制、`built` 标记与 capability 声明一致。
- 真实宿主调用 `svelte_preview_sources` 返回 `D:\bd` 的 `home`/`search` 与组件/helper/CSS 文件，且不产生 Node 进程或写文件。
- 编辑器浏览器冒烟在只实现 `svelte_preview_sources`、无 `svelte_build` 的 mock 宿主上完成预览与 AI Refine；真实宿主验证无 `svelte_build` 请求。

## 验证结果（2026-12-30）

- Rust：`svelte_preview` 定向测试 4 项（文件收集与目录过滤、`built` 标记、分页不丢不重、缺失目录错误）通过；`declared_capabilities_match_the_manifest` 通过；webxui 插件 Rust 全量 **214 passed**（含提示词回归）。
- 真实宿主：`svelte_preview_sources` 分页返回 `D:\bd` 源码；真实编辑器加载 `home`/`search` 的浏览器预览期间只出现 `svelte_preview_sources` RPC（各页分页拉取），未出现 `svelte_build`、未启动 Node 构建；真实 AI Refine 应用后也只出现 `svelte_file_write` 写盘。
- 真实 `D:\bd`：`home`/`search` 无 iframe、无语法面板，`home` 输入框工作；真实模型修改 `search.svelte` 页脚版权后浏览器预览立即显示新文案，随后写回文件；验证结束恢复 `search.svelte`，`D:\bd` 保持用户原有改动（`home.svelte`）不变。
- WebXUI 全量：**193 个文件 / 1451 passed**，typecheck、`build:editor`（主包 `svelte-Bdeqr2iw.js` + `compiler-DJyXfc0j.js` / `live-preview-compiler-D83J4IhD.js` 按需 chunk）与 mock 浏览器冒烟通过；编辑器最终安装与真实验证见 ADR-0025。
- 说明：真实 `D:\bd` 当前 `home.svelte` 有用户通过 AI 保留的改动，本轮验证以当前文件为基线，只读验证不回退、不覆盖。
- blob 传输：真实 `svelte_preview_sources({project_id,blob:true})` 返回 `{"$blob":"sha256:...","size":1162897}`；`/api/v1/blobs/<id>` 读取 1,162,897 字节 JSON（256 个文件，`built:true`）。真实编辑器加载 `home`/`search` 时每页仅 1 次 `svelte_preview_sources` RPC（合计 2 次）+ 2 次 blob GET，未出现 `svelte_build`；真实模型 AI Refine 应用后仍只有 1 次 `svelte_file_write`，预览立即更新。
- 安装状态：上一轮真实安装（PID 12240）仍承载 blob 版主包 `svelte-w1-FVUFC.js`，尚未包含顶栏移除；最终重装、哈希校验与真实顶栏图标验证在 #226 修复一并完成后回写（见 ADR-0145 与 runbook §105）。
