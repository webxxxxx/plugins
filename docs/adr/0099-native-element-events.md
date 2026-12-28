# 0099 原生 HTML 元素事件（PageAction）接入

## 背景与事实

- PageDoc 的事件模型是 `PageAction`：manifest 的 `actions` 声明可配置键，PageCodec 把 `actions={{ key: { steps: [...] } }}` 写成该键字段，PageRenderer 的 `attachActions` 为每个键生成回调，组件再调用回调。
- 原生元素 manifest（`src/page-doc/native-elements.ts`）目前只有 props/slots，没有 `actions`；PageCodec 原生分支没有写回 actions；PageNode 原生分支也没有把 DOM 事件挂到 `prepared.props.actions`。因此 ActionEditor 看不到事件，点击/输入不会执行动作。
- 现有组件（Button/Card/Image 等）已经使用 `actions` 键 `click`/`action` 等，ActionEditor 按 `manifest.actions` 渲染事件卡片。

## 决策

- 原生元素声明可配置 `actions`：
  - 所有标签：`click`；
  - `input`/`textarea`：额外 `input`、`change`、`focus`、`blur`、`keydown`。
- PageCodec 原生分支写真实 DOM 事件属性：`onclick={createPageAction([...], data)}`、`oninput={...}` 等；解析时 `parseNativeActionAttribute` 把 `on<key>` 解析成同键 PageAction（兼容旧 `actions` 解析），动作字段存在组件根上（`component.click` 等）。最终页不再把 `actions` 当普通 HTML 属性。
- PageRenderer 在原生元素实际 DOM 节点上按 `prepared.props.actions` 的键注册 `addEventListener`，清理时移除；回调仍走现有 PageAction 能力调用链，不执行任意 JS。同时保留现有 `__wxActions` 桥。
- ActionEditor/Inspector 自动通过 `manifest.actions` 显示原生事件；AI prompt 说明原生事件写法，禁止 `onclick` 内联脚本。
- 终态页面（标准 Svelte 构建）仍由 PageRenderer 渲染，动作回调在宿主 `runtime` 提供时执行。

## 验证

- PageCodec 往返原生 `actions`（click/input）；
- PageRenderer 点击原生 `button` 与输入 `input` 触发 runtime.invoke；
- ActionEditor/inspector 能列出原生 actions；
- 完整 vitest、构建安装。
