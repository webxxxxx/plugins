# WebXUI 标准项目前端参考（ADR-0075）

## 目录

- `webxui/pages/*.svelte`：页面源（标准 Svelte 5 + 项目现有 CSS/内置组件样式，唯一事实源）
- `webxui/components/*.svelte` + `<Name>.component.json`：通用内置与项目组件（schema v1）
- `webxui/lib/App.svelte`、`router.svelte.ts`、`pages.ts`：应用壳与共享 hash 路由
- `webxui/lib/webxui/*`：宿主模块 SDK（`createHostSdk`：invoke / flow.* / plugin action），模块 import，不使用全局状态桥
- `webxui/shared/*`、`webxui/styles/*`：组件 helper 与 tokens/responsive/interactions 样式
- `webxui/tests/*`：前端测试（开发阶段 Node 运行，发布链不调用）
- `src/main.rs`：Rust 后端（标准工程 `src/` 只放后端，提供 `state` 等能力）
- `package/`：打包根（`package/manifest.json` + Vite 产物 `payload/web`）

## 页面与组件

- 页面用标准 Svelte 5，默认保持经典 PageCodec 可编辑：runes（`$state/$derived/$props`）、项目现有 CSS/class；根组件 `data-wx-id="root"`、每节点唯一 `data-wx-id`，只用内置组件或原生 HTML/SVG，不 import 项目自定义组件；动态数据写 `let data = $state({...})` 静态对象/数组字面量，绑定用 `bind:<prop>={data.xxx}`，列表/条件只用 PageCodec 支持形式（`{#each data.rows as item, index}` 单组件模板、单分支 `{#if data.flag}`），不写复杂表达式/keyed each/each else/页面级 script 副作用/`{@html}`。经典模式事件只写 `onclick={createPageAction([...], data)}` / `oninput={...}`（从 `../lib/webxui/page-action` 导入），普通函数事件会进入扩展模式；文字只用静态文本或单一数据路径，`{#each}` 不能用裸 `{item}` 文本，要显示对象字段（如 `{item.label}`）。确需任意 Svelte 事件、路由、localStorage、onMount 或常见语法（动态表达式、keyed each、each else、`{#await}`/`{#key}`/`{#snippet}`/`{@html}` 等）时，允许作为 PageDoc 扩展模式页面：编辑器会在 Shadow DOM 画布运行编译页面，带 `data-wx-id` 的元素可在画布点选，右侧「页面语法节点」可编辑静态/动态属性、事件与指令表达式、文本/插值和常见控制流表达式；脚本正文、RAW 节点、节点插入与跨父级拖拽/移动仍走源码；同级上移/下移与删除在节点面板完成。仍须 `svelte_build`，并在回复中说明属性/表达式可编辑、同级节点可上移/下移/删除，而脚本正文与节点插入/跨父级移动需源码或真实预览，不能声称整页可被可视化拖拽编辑。先读项目 `package.json`/app.css/现有组件，不凭空引入新的 CSS 框架；状态用 runes + sessionStorage，不写额外页面 JSON 或单独的原型数据 JSON。
- 组件通过 `component.json` 声明 props/slots/events；编辑器属性面板/AI 指南读取它，运行时不依赖它。缺失/非法清单阻塞构建。
- 内置组件：`../components/Button.svelte`、`../components/Card.svelte` 等（60 个通用 UI）；会话/平台集成类组件不在内置目录。
- UI Pack 组件安装后位于 `../components/<Name>/<entry>.svelte`（目录含 `component.json` 与可选 assets）。

## 宿主模块 SDK 与后端 state

```ts
import { createHostSdk } from "../lib/webxui/host-sdk";
const sdk = createHostSdk();
const state = await sdk.invoke("<app-id>.state", { op: "load" });
```

- `sdk.invoke(capability, args)`、`sdk.startFlow`、`sdk.submitFlow`、`sdk.approveFlow`、`sdk.signalFlow`、`sdk.pauseRun`、`sdk.continueRun`、`sdk.cancelRun`；使用同源 `/api/v1`，不暴露 `window.wxPage`/全局状态桥。
- 后端项目 `src/main.rs` 的 `state` 能力：`load`/`save`/`delete`/`get`/`set`/`patch`，原子写 `data/state/state.json`；只做持久化，不做业务规则。
- 临时 UI 状态用 runes + `sessionStorage`，不作为业务持久化来源。

## 构建/发布

- `build.sh` 顺序：`pnpm install`（有锁时 `--frozen-lockfile`）→ `pnpm run build` → 复制 `webxui/dist` 到 `package/payload/web` → `cargo build`；Node 只用于构建/预览，运行时不需要 Node。
- 发布走标准 spk 打包/发布入口（complex 的 G2/G4 由工作台管理）。
