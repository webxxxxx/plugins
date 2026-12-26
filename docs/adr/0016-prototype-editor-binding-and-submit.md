# 原型编辑工作区绑定、明确提交与 refine 校验

## Status

Accepted（2026-12-26，主线票 10；服务端与协议落地；2026-12-27 现有编辑器工作区模式换绑已实现：`editor/index.html?workspace=1&project=<id>&page=<name>` 读取工作区 `webxui/current.json`，保存经 `wb_editor_submit` 写回并生成修订）。

## Context

票 07 把需求/规格/票据/Decision 落到工作区文件，但 WebXUI 编辑器原先把项目文件存在插件 data 的
`files/<id>/`（页面/资源/版本/表/发布导出/refine 会话等），与工作区源文件隔离。票 10 要求：
`bind_workspace` 把所有取根绑到 `<workspace>/webxui/`；编辑器内保存只写草稿，不产生修订；
明确「提交」才形成 change-set 修订；提交要检测过期（不覆盖外部修改）；提交后以确定性校验/修复
（v1 不做 AI refine）生成新文档；编辑器提交/取消/错误通过 iframe `postMessage` 协议归属到流水线；
simple 项目保持现有编辑器路径。

## Decision

1. **`wb_bind_workspace {project_id}`**：校验 complex 项目，确保 `<workspace>/webxui/{pages,assets,
   versions,tables,exports,refine}` 与 `components/`、`releases/` 存在；返回稳定 `binding_id`
   （`bind-<hash(project|workspace)>`）、`file`（`<workspace>/webxui/current.json`）、
   `roots`（project/pages/assets/versions/tables/exports/refine/flows/components/releases/
   artifacts/decisions 的绝对路径）、工作区 `revision` 与当前项目文件内容。路径只取项目登记里
   规范化过的工作区绝对路径，不接受调用方任意路径。
2. **草稿与提交分离**：
   - `wb_editor_draft_open`：读当前 `webxui/current.json` 写入 `.workbench/editor-draft.json`
     （含 `base_revision`、content、saved_at_ms），已存在草稿则恢复；不产生工作区修订。
   - `wb_editor_draft_save {content}`：只更新草稿文件，不动项目文件/修订；返回 `base_revision`、
     `current_revision`、`stale`（外部修订变化只提示，不丢草稿）。
   - `wb_editor_draft_discard`：删草稿恢复打开前版本。
   - `wb_editor_submit {content?, base_revision?, message?, notify?}`：提交前 `base_revision`（参数或
     草稿记录）必须等于当前工作区 revision，否则返回 `stale_revision`（不写文件、不投信号、保留草稿）；
     通过后做确定性校验/修复 → 写 `webxui/current.json` → `commit` 生成一次工作区修订 →
     删除草稿；`notify: {run_id, wait_id?, signal?, key?}` 存在时经 `FlowHost::signal_run`
     调宿主 `svcd.flow_run_signal`（`id/signal/key/payload{project_id,revision,submitted:true}`，
     默认 signal `prototype.submitted`），返回 `signal` 结果。
3. **refine 校验（v1 确定性；`wb_editor_refine_check` 只算不写）**：
   - 必须对象；`format` 缺失补 `webxui-file/1`，存在但不等于该值报错；缺失 `id` 用 project id、
     缺失 `name` 用 project title；`app` 缺失补 `{id: slug,title}`，缺失 `app.id` 用 slug；
   - `pages` 缺失补空数组（空数组记录 `pages_empty` 提示但不失败）；页对象必须；缺 `name` 生成
     `page-<n>`、重复 name 追加 `-2/-3…`；缺 title 用 name；缺 snapshot 补
     `{surfaceId: name, components: []}`；snapshot 缺 surfaceId 用 name、缺 components 补空数组；
     snapshot 非对象报错；
   - `revision` 数值 +1、`updatedAt` 刷新；所有修复以 `{rule, path, message}` 列出并返回
     `fix_count`；保留 app/tables/migrations/visibility 等已有字段。
   - 过期/格式错误导致不写文件；修复不会覆盖调用方显式给的值（只补缺/去重/补默认）。
4. **iframe/postMessage 协议（纯逻辑模块）**：`package/payload/web/workbench-editor-bridge.mjs`
   定义 `protocol: 1`、消息 `wb.editor.{ready,dirty,saved,submit,cancel,error}`、`bindingId`、
   `requestId`、对象 `payload`；只接受同源（`origin === selfOrigin`，拒绝 `null`/跨源）、
   `bindingId` 必须等于当前绑定、未知 type/版本不符/空 requestId/非对象 payload 一律忽略并给
   reason；提供 `createEditorMessage`、`parseEditorMessage`、`revisionStale`、`takeNewRequest`
   （requestId 去重，重复提交只处理一次）。控制页发送时用绑定 id，收到 submit 后调用
   `wb_editor_submit` 并回 `saved`/`error`；具体现有编辑器页面的 iframe 接线与 postMessage 收发
   留待下一步。
5. **simple 项目**：不进入该绑定；现有项目页/编辑器 `editor/index.html?file=<id>` 路径不改。

## 兼容性

- 新增 6 个 `wb_*` 能力（manifest/CAPABILITIES 同步）；不改现有 WebXUI 编辑器和文件存储；
  不迁移旧 data/files 项目（v1.1 后置）。
- `FlowHost` 增加带默认实现的 `signal_run`；现有流程注册测试不受影响，`PeerFlowHost` 实现
  真实 `svcd.flow_run_signal`。
- 草稿/提交都只写工作区文件，插件 data 无新增事实源。

## 验证

- Rust：`src/workbench/tests.rs` 新增 2 项（workbench 累计 14 项通过）：
  - bind 返回全部根并建目录；draft open/save 不产生工作区修订；外部工件写入使提交报
    `stale_revision` 且不投信号；带当前 base 提交后 `webxui/current.json` 修复（重复页名/缺
    title/snapshot 补默认）并生成新修订、删除草稿、`svcd.flow_run_signal` 参数含 id/signal/key/
    revision；discard 删草稿；
  - refine_check 对非法 format 报错、缺字段给出修复且不改磁盘文件。
- Node：`scripts/workbench-editor-test.mjs` 4 组通过（同源校验、消息往返与畸形帧拒绝、创建校验、
  stale/requestId 去重）；`node --check` 通过。
- manifest 能力一致性测试通过。

## 已知限制

- 工作区编辑器 v1 采用新标签打开 `editor/index.html?workspace=1&project=<id>&page=<name>`；
  编辑器保存经 `wb_editor_submit` 直接写回 `webxui/current.json` 并生成工作区修订（每 700ms
  自动保存会产生一次修订，暂未接草稿保存/显式提交按钮）；`workbench.html` 仍是新标签跳转，
  未内嵌 iframe 或走 postMessage 提交信号。工作区资源上传与编辑器内版本管理在 v1 禁用。
- 真实浏览器已验证工作区编辑器打开 test1 的 test1 页并修改页面标题后写回 current.json，
  且恢复原标题（两次保存各生成一次修订）。
- v1 不做 AI refine；只补缺/去重等确定性修复，不识别所有 A2UI 语义问题。
- 草稿文件是单个 `.workbench/editor-draft.json`（单项目单写会话假设）；多标签/多会话并发草稿
  未隔离。
- 路径校验依赖项目登记时的规范化路径；符号链接逃逸的严格校验留给绑定真实文件系统时补全。
