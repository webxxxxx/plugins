# 0107 原生投放容器只认结构性标签

## 背景与事实

- ADR-0100 让所有 `native: true` 且 manifest 有 `children` 槽的元素都通过 `isChildrenContainer`，于是 `span/p/h1/a/button/label/...` 也成了画布投放容器。
- 点击选中手柄进入插入模式/拖拽时，指针点到文本标签会优先命中为容器，把源节点塞进文本标签里；用户反馈“通用元素点击手柄行为异常”，树/画布 drop 位置也不符合文本标签直觉。
- PageCodec 仍允许所有非 void 原生标签带 children；只是编辑画布的几何投放容器应收窄。

## 决策

- 在 `native-elements.ts` 增加 `NATIVE_CONTAINER_NAMES`（`div/section/article/aside/header/footer/nav/main/ul/ol/li/figure/blockquote`）与 `isNativeContainerName`。
- `isChildrenContainer` 对原生元素仅当 `isNativeContainerName(component)` 为 true 时按 manifest children 槽返回 true；文本/交互标签不是投放容器。
- 内置组件仍走原 Row/Column/List/Grid 及 native 判断逻辑；不改 PageCodec 的 children 能力、不改 move 命令校验。

## 验证

- 测试：`div/section` 是容器，`span/h1/button` 不是；原生移动测试继续通过；
- 完整 vitest、构建安装。
