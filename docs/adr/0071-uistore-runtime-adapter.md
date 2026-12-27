# ADR-0071：UiStore 补齐运行时适配器

- 状态：Accepted（2026-12-28；实施票 #170）
- 关联：`WebXUI` 源码仓 `src/runtime/component-loaders.ts`、`src/runtime/components/UiStoreAdapter.svelte`、`src/runtime/component-adapters.ts`、ADR-0068、ADR-0070

## 背景

todo 重新生成的新原型在编辑器打开时出现：

`Uncaught RuntimeAdapterError: runtime 缺少 UiStore 的适配组件（implementation.web=UiStore）`

## 事实

- ADR-0068 新增了内置 `src/components/UiStore.svelte` 与 `src/a2ui/basic.ts` catalog 的 `UiStore` 条目（`implementation.web = "UiStore"`, `bindings:["value"]`）。
- WebXUI 运行时由 `src/runtime/component-adapters.ts` 从 `ADAPTER_LOADERS` 派生适配器表；`component-loaders.ts` 的映射里没有 `UiStore`，`src/runtime/components/` 也没有 `UiStoreAdapter.svelte`。
- 编辑器预览/AOT 运行时用 `createRuntimeCatalog` 构建全量 catalog，在该组件上找不到适配器即抛错；UiStore catalog 单测只检查 manifest/props，没有覆盖 runtime adapter 完整性。
- 现有 `tests/runtime-lazy-adapters.test.ts` 检查 catalog 实现没有漏 loader；加入 UiStore 后该测试也会失败，能锁定回归。

## 决策

1. 新增 `src/runtime/components/UiStoreAdapter.svelte`：薄包装 `src/components/UiStore.svelte`，通过 `adapterView` 透传 props/attributes，通过 `bindingAccessor` 把 `value` 绑定为可写值（允许任意 JSON 值，缺省 `null`）。
2. `component-loaders.ts` 增加 `UiStore: () => import("./components/UiStoreAdapter.svelte")`，让 `component-adapters` 自动派生 `UiStore` 适配器；不改运行时 catalog 构建逻辑。
3. 重新生成 editor bundle 与 `wx-runtime`/`wx-helpers` 等运行时资产并同步插件；补跑 `runtime-lazy-adapters` 测试，确保 catalog 中所有 `implementation.web` 都有 loader。

## Implementation

- `src/runtime/components/UiStoreAdapter.svelte` 新增薄适配器，`value` 通过 `bindingAccessor<unknown>` 绑定（fallback null）。
- `src/runtime/component-loaders.ts` 新增 `UiStore` loader，`component-adapters.ts` 自动派生。
- 重新生成 editor、aot-bundle、server-helpers/svelte-server、wx-runtime/wx-helpers、export-plan、component-client、source-kit 并同步插件。

## 取舍

- UiStore 适配器只是薄包装，不新增页面/全局命令；临时状态仍通过 `value` 双向绑定同步 sessionStorage。
- 不把 UiStore 改成全局 runtime 特殊分支；保持所有内置组件走同一 loader/适配器契约。

## Verification

- `pnpm vitest run tests/runtime-lazy-adapters.test.ts`：**4 passed**（catalog 所有实现均有 loader/适配器）。
- 插件 `cargo test precompiled_component_clients_cover_the_builtins`：通过。
- 已合并 main、发布 webxui v0.3.205 并部署；todo 原型预览清缓存刷新后不再报 RuntimeAdapterError。

