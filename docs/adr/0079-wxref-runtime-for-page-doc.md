# 0079 PageDoc 直出 Svelte 时的 `$wxRef` 运行时

## 背景与事实

- 旧 A2UI 运行时在读取绑定值和 props 时用 `resolveDataRefs` 解析 dataModel 内 `{ "$wxRef": "/pointer" }`；PageDoc/PageCodec 直出的页面只写 `let data = $state({...原始 dataModel...})`，未解析引用，`Calendar bind:value={data.date}` 收到引用对象后显示 `[object Object]`。
- 编辑器 Inspector 的 `boundValueOf` 直接读 `pointerValueAt(dataModel, path)`，同样把引用对象交给标量输入框。
- `$wxRef` 语义保持旧行为：读取时按根数据实时解引用并跟随目标变化；写入仍落到原绑定路径；普通字符串不解析；缺失/循环为 undefined。

## 决策

1. 共享 `src/shared/data-refs.ts` 增加 `bindDataRefs(root)`：对 `$state` 根对象返回 Proxy，get 时用 `resolveDataRefs(value, root)` 实时解析，set 落到原路径。
2. PageCodec 写出含 `$wxRef` 的 dataModel 时生成：
   `let __wxData = $state({...}); const data = bindDataRefs(__wxData);`
   并从 `../lib/webxui/data-refs` 导入；支持 `dataRefsImport` 选项，解析器识别该生成形态并保留 import 路径，往返不丢引用。
3. PageRenderer 在 `readScopedValue`、模板数组、绑定 getter、props/动作值解析处统一使用共享 `resolveDataRefs`；编辑器 Inspector 绑定值显示同样解引用。
4. 标准组件 kit 同步 `data-refs.ts` 到 `lib/webxui/data-refs.ts`；页面动作运行时在 `{path}` 解析后也解析 `$wxRef`。
5. 编辑器适配器读取旧页面时，若 dataModel 含 `$wxRef` 且源码没有 `bindDataRefs`，自动写回升级后的页面源码，避免必须手动编辑一次才能生效。

## 验证

- 单测：`data-refs.test.ts`、PageRenderer 预览跟随、PageCodec 生成/往返/Svelte compile。
- 真实编辑器：打开含旧 `$wxRef` 页面自动升级；Calendar Inspector 绑定值不再显示 `[object Object]`。
- 真实构建预览：输入日期后 Calendar 跟随显示对应年月，无 `[object Object]`。
