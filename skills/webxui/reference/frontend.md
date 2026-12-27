# WebXUI 复杂项目前端参考（ADR-0068）

## 目录

- `webxui/current.json`：页面源（唯一事实源）
- `webxui/components/*.svelte`：项目内自定义组件（Svelte 5 单文件，项目级 catalog）
- `webxui/ui-pack/`：需要复用的 UI Pack 源
- `webxui/tests/*.test.mjs`：前端纯逻辑测试（开发阶段 Node 运行）
- `src/main.rs`：Rust 后端（标准工程 src/ 只放后端）
- `package/`：打包根（`package/manifest.json` + 编译后的 `payload/web`）

## 页面 action

- 内置动作 `functionCall`：`setData`（写页面 dataModel）、`callComponent`（调用组件命令）、`openOverlay`/`closeOverlay`、`plugin.action`、`runActions`。
- 宿主动作 `functionCall`：`capability.invoke`（调用后端/插件能力）、`flow.*`、`run.*`；`capability.invoke` 示例：

```json
{"functionCall":{"call":"capability.invoke","args":{"address":"<app>.state","input":{"op":"load"}}}}
```

- 不再使用业务 `event` 动作 + 事件脚本方案；不写 `webxui/events/`，不暴露 `window.wxPage`。

## 后端 state 能力（标准 complex 项目生成）

项目后端 `src/main.rs` 提供 `state` 能力，JSON 状态写到插件 data 目录，原子写、文件缺失/非法回空状态、写入失败静默降级内存态；只做持久化，不做 todo 业务规则。操作：`load`、`save`、`delete`、`get`、`set`、`patch`。页面通过 `capability.invoke` 调用，结果按 resultPointer 回写 dataModel。

## UiStore（只存临时 UI 状态）

内置组件，使用 sessionStorage（刷新保留、关标签清除），不持久化任务等业务数据；不提供全局 JS API。用现有 A2UI 双向绑定：

- props：`storageKey`（sessionStorage key，默认 `webxui.ui`）、`value`（绑定到页面 dataModel 路径；catalog `bindings: ["value"]`）；
- 页面通过现有 `functionCall`（`setData`/`capability.invoke`）改 dataModel，UiStore 自动写入 sessionStorage；挂载时从 sessionStorage 恢复并写回绑定值；
- 不通过 `callComponent` 调任意组件方法（框架只支持配置型 action 命令）。

## 自定义组件

- 先查 `components()`：内置 -> 已导入 -> UI Pack -> 组合；真正缺组件才新建。
- 项目内组件放 `webxui/components/<Name>.svelte`；Svelte 5 单文件，import 只允许 `svelte` / `svelte/*`，不支持相对导入/npm 包；需要浏览器 API 时默认客户端岛（`only`），显式声明才 SSR。
- 编译/校验由 WebXUI 项目前端编译完成；通过后才能被页面 snapshot 引用；交付说明写清“为什么内置组件不够”。
- 已有可复用组件打包成 UI Pack 用 `import_component`/UI Pack 安装，不写全局 data 目录的项目内组件不放这里。

## 构建/发布

WebXUI 用 QuickJS 编译 `webxui/current.json` + 项目内组件为 AOT 交互站点并写 `package/payload/web`；标准本地发布在 `template.build` 前执行；`build.sh` 只做 Rust 构建和 `out/<name>` 产出。构建/发布/运行时不需要 Node；开发测试可用 Node。

