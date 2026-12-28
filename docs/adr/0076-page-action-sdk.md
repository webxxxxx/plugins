# ADR-0076：标准项目 SDK 的 createPageAction

- 状态：Accepted（2026-12-28）
- 关联：issue #185、ADR-0075、源码仓 ADR-0016
- 范围：`plugins/webxui/package/payload/web/svelte-kit/sdk/`、`plugins/webxui/src/standard_project.rs`

## 背景

源码仓新编辑器以 `PageDoc` 为唯一编辑模型，`PageCodec` 把带动作的页面写成
`actions={{ <event>: createPageAction([...steps], data) }}`，默认从
`../lib/webxui/page-action` 导入。PageAction 的步骤只包含宿主能力地址与 input；
input 中可以出现 `{ path }` 数据引用，编辑器写常量时还会用 `$literalJson` 包裹
字面量，避免带 `path`/`call` 字段的普通对象被误认成引用。

## 事实

- 标准项目的 `webxui/lib/webxui/` 来自插件的 `svelte-kit/sdk/`，由
  `standard_project::install_builtin_components` 按“缺文件才复制”的方式安装。
- 当前 SDK 只有 `host-sdk.ts`（`createHostSdk().invoke(address, input)`）、
  `http.ts`、`json.ts` 和 `index.ts`；没有 `page-action` 模块，所以新编辑器生成的
  带动作页面无法编译。
- 插件已有 `shared/literal-args.ts` 的 `decodeLiteralValue`；SDK 自身不能依赖
  编辑器运行时代码，只能依赖 SDK 相邻文件与 `shared/` 下的项目文件。
- 新 SDK 文件会被复制到已有项目，但已有项目的 `index.ts` 不会因“缺文件才复制”
  被覆盖，因此生成代码应直接导入 `../lib/webxui/page-action`，不能依赖 index 重导出。

## 决策

1. 新增 `sdk/page-action.ts`，导出：

   ```ts
   createPageAction(steps, data?): () => Promise<unknown>
   ```

   每次调用按顺序执行 `kind: "invoke"` 步骤，用 `createHostSdk().invoke(address, input)`
   调宿主能力；返回值是最后一步结果。
2. 执行前先解析 input 里的 `{ path }` 数据引用（从传入的 `data` 读取，找不到为
   `undefined`），再调用 `decodeLiteralValue` 解包 `$literalJson`；解析顺序保证字面量
   对象不会被误当引用。`data` 可省略，此时按 `{}` 处理。
3. 额外在 `sdk/index.ts` 重导出 `page-action`，方便新项目使用；生成代码仍使用
   `../lib/webxui/page-action` 直接路径，兼容不会被覆盖的旧项目 index。
4. 不改 `host-sdk.ts` 的既有行为；2026-12-28 后续已补本地能力地址
   （`webxui.data.set` / `webxui.overlay.open` / `webxui.overlay.close`）与能力结果
   写回 dataModel，与源码仓 PageRenderer 合同一致，详见 ADR-0077 与源码仓 ADR-0016。

## 验证

- `cargo test standard_project::tests::install_builtin_components_copies_kit_and_keeps_user_edits`
  断言 `webxui/lib/webxui/page-action.ts` 被复制且包含 `createPageAction`。
- 源码仓 `tests/page-codec.test.ts` 生成 `createPageAction([...], data)` 并验证
  生成页面通过 Svelte 编译器语法检查；动作数据引用与字面量解包的运行时等价契约由
  源码仓 PageRenderer 测试对照。
- 2026-12-28：Rust 脚手架测试通过；用临时 tsx 脚本验证了多步能力调用、`{path}`
  数据引用解析以及 `$literalJson` 解包后的宿主调用体。
