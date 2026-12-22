---
name: webxui
description: 用 webxui 插件能力创建或修改 WebXUI 项目、页面/画布、数据表和自定义组件时使用：project_create 建项目 → page_add 建页 → page_context/page_outline 读上下文 → page_apply 或 draft_open/apply/commit 提交语义 ops → page_preview_image/page_export 验收。包含 ops 形状、baseRevision 冲突、组件/事件/边界的踩坑与验收命令。
---

# WebXUI：AI 创建页面手册

外部 AI 通过插件能力创建 WebXUI 页面：能力地址是 `webxui.<能力名>`（例如 `webxui.page_add`），参数是 JSON 对象。按下面的顺序做；需要完整能力表时读 [REFERENCE.md](REFERENCE.md)（从插件 manifest 生成）。

**执行顺序：建项目/页面 → 读上下文与组件 → 选编辑路径并提交 ops → 按需建表/资产 → 预览或导出验收。**

## 0. 硬约束

1. **先建项目再建页。** `project_create` 不创建默认页面；`page_add` 是创建画布（页面）的入口。所有 `id` 都是项目**文件 id**（`list_files` 返回的 `files[].id` 或 `project_create` 传入的 id），不是 `app.id`/显示名；两者可能不同。
2. **改页面只走语义 ops。** 统一用 `page_apply` 或 `draft_*`（`draft_apply`/`draft_commit`）；`save_file` 是整份文件/旧页面流程，AI 不要用它覆盖项目。
3. **写入前先读。** 先 `page_context` 拿到当前 `revision`、`snapshot`、`responsive`；所有页面 ID、组件类型、prop、action 都必须来自上下文或组件清单，不编造。
4. **`baseRevision` 是 CAS。** 提交遇到修订变化/`CONFLICT` 时停止写入，重新 `page_context` 再决定；不要把旧 `baseRevision` 重试到底。
5. **完成要有证据。** 修改后至少 `page_context` 或 `page_outline` 确认结构；给了预览/导出要求时再跑 `page_preview_image` / `page_export`。

页面名规则：`[a-z0-9][a-z0-9_-]{0,63}`（小写字母/数字开头；如 `home`、`order_detail`）。`page_add` 可传 `snapshot` 初始化；不传则生成只有 `root` Column 的空画布。

## 1. 建项目与页面

```json
webxui.project_create({ "id": "myapp", "name": "我的应用" })
webxui.page_add({ "id": "myapp", "name": "home", "title": "首页" })
```

- 返回里带 `revision`；后续写入用这个修订号（或重新调用 `page_context` 获取）。
- 页面已存在会报错；新建前可 `page_outline` 或 `page_context` 查看。
- 修改项目信息用 `webxui.save_project_meta({ "id": "myapp", "newId"?: "new-id", "name"?: "新名称", "visibility"?: "private"|"public" })`；`newId` 会移动项目目录并同步迁移 `/f/<id>/assets/` 引用。

## 2. 读上下文与组件

| 能力 | 用途 |
|---|---|
| `webxui.components()` | 看内置组件名和导入组件的 catalog 条目 |
| `webxui.page_outline({ "id", "page"? , "editId"? })` | 看页面列表、surfaceId、组件 id/类型摘要 |
| `webxui.page_context({ "id", "page"?, "editId"? })` | 拿指定页的 `revision` 与 `page`（含 snapshot、responsive 等）；写 ops 前必读 |
| `webxui.status()` | 检查渲染引擎/预览服务是否 ready（异常时用） |

`page_context` 的 `snapshot` 是 canonical A2UI 文档：`components` 里每个节点有 `id` 和 `component`；根节点固定是 `root`。编辑已有页面时从上下文里抄已有组件的结构、prop、action。

## 3. 选择编辑路径

### 3.1 一次性修改：`page_apply`

适合一次明确的结构/属性修改。内部会打开临时草稿 → 应用 ops → 用 `baseRevision` CAS 提交；失败自动丢弃临时草稿。

```json
webxui.page_apply({
  "id": "myapp",
  "page": "home",
  "baseRevision": 1,
  "ops": [
    {
      "kind": "addComponent",
      "parentId": "root",
      "component": { "id": "hero", "component": "Column", "children": [] }
    },
    {
      "kind": "addComponent",
      "parentId": "hero",
      "component": { "id": "title", "component": "Text", "text": "你好" }
    }
  ]
})
```

返回 `revision`、`page`、`diff`、`installedComponents`、`summary`。

### 3.2 多步修改：草稿

适合需要分批生成、检查、撤销的编辑。

1. `draft_open({ "id": "myapp", "baseRevision"?: 1 })` → 返回 `editId`（草稿只在内存，不污染项目）
2. `page_context({ "id": "myapp", "editId": "...", "page": "home" })` 读取草稿状态
3. `draft_apply({ "editId": "...", "page": "home", "ops": [...] })` 原子应用一组 ops
4. 需要时 `draft_undo({ "editId": "..." })` 撤销最近一次 apply
5. `draft_commit({ "editId": "...", "checkpoint"?: false, "label"?: "..." })` 按 `baseRevision` CAS 写回并返回新 revision
6. 放弃时 `draft_discard({ "editId": "..." })`；草稿默认 30 分钟过期，过期后重新 `draft_open`

**注意：** `draft_apply` 的 `page` 可省略（项目只有一页时默认该页；多页必须传）；草稿上应用的 ops 校验/scope 与 `page_apply` 同一套。

### 3.3 自然语言候选：`page_propose`

不确定组件 prop/action 或想让模型生成方案时，用 `page_propose({ "id": "myapp", "instruction": "把首页改成...", "page"?: "home", "editId"?, "format"?: "ops"|"express", ... })`。它只返回候选 `proposals` 与待安装的 `components`（已编译/校验），**不修改草稿或文件**。拿到候选里的 ops 后再用 `page_apply` 或 `draft_apply` 应用；模型生成失败时它会内部重试，不要自己拼未校验的 Express。

## 4. Ops 参考（全部六种）

| kind | 字段 | 要点 |
|---|---|---|
| `setProp` | `componentId, prop, value` | `value` 不能是 `null`，必须符合该组件 Catalog 的类型/枚举；设置 action 时 `prop` 写 Catalog 的 action 键（如 `action`），`value` 是 action 对象 |
| `addComponent` | `parentId, component, index?, slot?` | `component` 至少含唯一 `id` 和 `component` 类型；父容器要有 `children` 槽或显式 `slot`；单 `child` 槽容器（如 Card）自动落入 |
| `removeComponent` | `componentId` | 不能删 `root`；删除容器会连同其静态子树删除 |
| `moveComponent` | `componentId, parentId, index, slot?` | 移动节点到新父/槽/索引 |
| `replaceComponent` | `componentId, component` | 替换组件类型/属性；`component.component` 必填，原有 action 需要保留时显式带上 |
| `setPageAction` | `event, action` | 页面级生命周期事件；`action` 为 `null` 表示删除；只能整页作用域（不选组件或选中 `root`） |

组装规则：

- **先父后子**：先 `addComponent` 空容器，再逐个把子组件 add 进去；不要在父组件的 `children` 里预填还没 add 的 id。
- **引用新 id 的 op 写在创建之后**；一个 item 内 ops 按顺序执行。
- **action** 值二选一：`{ "event": { "name": "事件名", "context"?: {...} } }` 或 `{ "functionCall": { "call": "函数名", "args"?: {...} } }`。内置动作（`setData`、`callComponent`、`openOverlay`、`closeOverlay`、`runActions`、`plugin.action`）和宿主动作（`capability.invoke`、`flow.*`、`run.*`）要走 `functionCall`；`capability.invoke`/`flow.start` 的目标是固定地址，组件目标参数用 `{"target":"组件 id"}`。
- **条件显示**：组件或 setProp 可写 `visible` 为布尔、`{ "path": "/data" }` 或 `{ "path": "/data", "nonEmpty": true }`。
- **布局容器**：`Column`/`Row`/`Grid`/`List` 等接 `children`；`Card` 只有一个 `child` 槽，先放一个容器再放多项；`Modal`/`Tooltip`/`Popover` 等有多个 child 槽时 `slot` 必须显式指定。
- **scope**：`page_apply`/`draft_apply` 可选 `scopeIds`（默认根/整页）；自然语言 refine 的选区范围规则也适用于 ops，超出 scope 改父级/兄弟会被拒绝。
- **自定义组件**：`page_apply`/`draft_apply` 可带 `components`（AI 生成的组件草稿），校验阶段用扩展 catalog，组件在提交/接受时才安装；也可先 `webxui.import_component({ "archive": <blob> })` 再使用其组件名。

## 5. 表、资产、应用元数据

- 建表：`webxui.table_add({ "id": "myapp", "table": { "key": "orders", "name": "订单", "fields": [...] } })`；批量校验/保存用 `plan_table_change`/`save_tables`。
- 上传资源：`webxui.upload_asset({ "fileId": "myapp", "blob": <blob>, "name": "logo.png", "mime": "image/png" })`；页面里用 `/f/<id>/assets/<stored>` 引用。
- 应用元数据：`webxui.save_app_meta({ "id": "myapp", "app": { "id": "myapp", "name": "...", "version": "0.1.0", "entryPage": "home" } })`；入口页 `entryPage` 必须存在。

## 6. 预览、导出与发布

| 能力 | 结果 |
|---|---|
| `webxui.page_preview_image({ "id", "page"?, "editId"?, "width"?, "height"? })` | 返回 PNG `$blob`；桌面 WebView2 优先，否则 Obscura；都没有则返回 `available:false, skipped:true, reason`，不阻塞流程 |
| `webxui.page_export({ "id", "page"?, "editId"?, "format": "svelte"\|"json"\|"aot"\|"runtime" })` | svelte 源码 / JSON 快照 / AOT HTML / runtime 站点 ZIP blob |
| `webxui.export_project_source({ "id", "app"?, "outDir"? })` | 标准 spk 源码工程（含 `build.sh [aot\|runtime]`），可写目录或返回 zip |
| `webxui.export_svelte_project({ "id" })` | 可编辑的 SvelteKit 源码工程（页面/组件 Svelte 源码、样式、资源、静态构建配置），返回 zip |
| `webxui.publish_plan({ "id" })` | 发布前依赖/平台/缺项检查 |
| `webxui.publish_project({ "id", "mode"? })` / `webxui.publish_app(...)` | 导出发布工程 / 发布应用闭环（按票面配置目标） |

导出/预览前先确认修改已 `commit`（或 `page_export` 使用草稿 `editId` 时确认草稿未过期）。预览图尺寸/宽高会被夹取到允许范围；桌面壳未运行时自动回退。

## 7. 失败处理速查

| 现象 | 处理 |
|---|---|
| `CONFLICT` / revision 已变 | 停止提交，重新 `page_context` 读取最新 revision，合并/重做后再 apply |
| `OUT_OF_SCOPE` | 改 ops 的 `scopeIds` 或去掉越界修改；不要绕过校验直接改整份文件 |
| `INVALID_OP` / 未知组件或 prop | 回读 `page_context`/`components`，或先用 `page_propose` 生成；不要猜字段 |
| 草稿不存在/已过期 | 重新 `draft_open`；不要复用旧 `editId` |
| 页面已存在 / 项目不存在 | 先 `page_outline`/`project_create`；用唯一页面名 |
| 预览返回 skipped | 正常降级，不是失败；需要图片时检查桌面壳/Obscura 是否可用 |
| 导出 `runtime` 返回 blob | 包含多页与导入组件；按 blob 处理，不要当 JSON 解析 |

## 8. 完整能力表

全部能力、描述、必填参数与可选参数见 [REFERENCE.md](REFERENCE.md)。旧版单页接口（`save_page`/`list_pages`/`get_page`/`delete_page` 与 `create_file`/`save_file` 等）仍在，但创建项目页面请优先用 `project_create` + `page_add` + `page_apply`/`draft_*`。
