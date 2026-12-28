# 0097 通用原生 HTML 元素可编辑层

## 背景与事实

- PageDoc 目前只允许 webxuiCatalog 内置组件；`src/page-codec` 只接受 `../components/<Name>.svelte` 组件标签和静态 props，AI 无法使用原生 div/span 等标签表达布局。
- 标准项目最终渲染 `.svelte` 源码；PageRenderer 是编辑预览；PageCodec 必须能双向读写，选中/树/命令依赖 `getComponent(catalog, name)` 的 manifest。
- 直接把原生元素加入 `webxuiCatalog.components` 会改变组件面板、文档覆盖与既有 70 组件契约；不需要这样做。

## 决策

- 新增 `src/page-doc/native-elements.ts` 声明一组原生元素：div/section/article/aside/header/footer/nav/main/span/p/h1-h6/ul/ol/li/a/img/button/label/input/textarea/hr/br/figure/figcaption/blockquote/pre/code。
- `ComponentManifest` 增加 `native?: boolean`；`getComponent` 在 catalog 找不到时回退到原生 manifest，不改变 webxuiCatalog 组件集合和面板。
- 原生元素 props：`class`、`style`（内联 CSS 字符串）、`text`（静态文本）、`title`、`role`、`ariaLabel`、常用标签属性（href/src/alt/type/name/placeholder/value/disabled/target/rel/rows/loading/for），以及 box/flex 布局 props；非 void 元素支持 children 槽。
- PageCodec：
  - 解析 RegularElement 原生标签为 PageComponent（component=小写标签名）；不要求 import；直接文本/静态字符串表达式归入 `text`；
  - 写回时原生标签不写 import，text 以转义文本子节点写出，style/布局 props 合并为内联 style，void 标签自闭合；
  - 编辑器命令跳过原生元素的 closed style 校验（允许 CSS 字符串）。
- 加载时 `sanitizeSnapshotStyles` 跳过原生元素，保留字符串 `style`（否则重新进入页面会丢样式）。
- PageRenderer：原生节点用 `<svelte:element>` 渲染原生标签，输出 data-wx-id/data-wx-surface；布局 props 与受控样式随 style 字符串合并；canvas 选择/树/属性依赖现有 data-wx-id 链路。
- AI prompt：指南列出原生元素与约定，规则允许原生标签 + class/style/text；用户明确要求原生标签/原生布局时，必须输出带 data-wx-id 的原生元素，不得回退到 Column/Row/Text 等内置组件。原生元素暂不进入组件面板，由 AI 或源码使用。

## 验证

- PageCodec roundtrip：原生根/子元素、text、class、style 字符串、void img；
- PageRenderer 渲染原生标签并带 data-wx-id；
- 编辑器可给原生元素设置 class/style/文本，树/选择可用；
- 既有 catalog/palette 测试保持 70 组件不变；完整 vitest、构建安装。
