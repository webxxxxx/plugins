# 发布 UI 与直接接口统一（S3 收口）

## Status

Accepted（2026-12-26；前端不再装配描述符/flow/依赖包；宿主补只读查询面；本机 publish UI 冒烟通过）。

## Context

S3 的 `publish_workspace` 已在服务端装配工作区发布，但旧 WebXUI 项目发布对话框
（`projects/app.js`）仍在前端调用 `/api/v1/editor/descriptors`、`services`、`flows/targets`、
`plugins/{id}/manifest`、`flows/{id}/definition` 与 `/api/v1/export/{id}/spk`，自己拼
`descriptors/flowDefinitions/packages`，导致 UI 发布与直接接口发布两套逻辑，违反
“前端只调用接口、不加复杂逻辑”的要求。

## Decision

1. **服务端统一装配**（`src/main.rs`）：
   - `server_descriptors()` 经 `PeerHostSource` 调宿主 `flow_descriptors`、`flow_targets`，
     补齐宿主提供能力行，并从能力/flow 依赖出发 BFS 调 `svcd.plugin_manifest` 取 manifest
     （含 `dependencies`）形成 `descriptors.plugins`；
   - `descriptors_for(arguments)`：入参显式带 `descriptors` 仍兼容（离线/测试），否则服务端装配；
     `publish_plan` / `publish_project` 均改用它；
   - `flow_definition(id, arguments)`：`flowDefinitions` 入参优先，否则向宿主读
     `svcd.flow_def`（webxui 已获只读权限）；找不到才报错；
   - `publish_app` 仍由服务端完成 store 版本计划、导出、template.build、store 发布。
2. **前端只调用接口**（`package/payload/web/projects/app.js`）：删除
   `pluginViewPlugins` / `fetchDescriptors` / `fetchFlowDefinition` / `collectInstalledPackages`；
   `publish_plan` 只传 `{id, app, target}`；`publish_app` 只传 `{id, mode, app, target}`；
   前端不读取描述符/flow 定义/插件 manifest/导出 spk，不再上传包 blob。
3. **宿主只读查询面**（plugin-manager `3e2ab230`）：
   - 新增 `svcd.plugin_manifest`（User/Read，control method `plugin.manifest`），返回 manifest
     视图且视图包含 `dependencies`（HTTP manifest API 同样受益）；
   - `svcd_tool_allowed` 对 webxui 只读开放 `svcd.plugin_manifest`；
   - `denied_flow` 仅对 webxui 的 `Def` 读放开任意 flow（发布装配读取用户 flow 定义）；
     flow 写/删/运行仍限自有 flow；
   - `Endpoint::for_method` 把 `plugin.manifest` 登记为 User，管理表 tier 校验通过；
   - 宿主全量 2176 测试通过。
4. **本机部署与验证**：宿主 release（gui/flow/http）覆盖到 `D:\svcd` 并重启；webxui SPK
   replace 安装；真实宿主 headless Edge `publish-smoke.mjs` 通过（失败 0，清理测试项目，
   无控制台异常），其中计划由服务端装配且不再有前端 descriptors 入参。

## 附：S5 大结果 blob 的清理时机

- `daemon/bridge.rs::fit_result` 对超过帧预算（1 MiB）的桥回复调用
  `platform::storage::put_bytes`，内容寻址落到 `<data_dir>/temp`（本机 `D:\svcd\data\temp`）；
  暂存 `temp/incoming/` 导入后立即删除，blob 保留。
- 清理由 supervisor 周期扫描：`temp_cleanup_interval_secs` 默认/本机 300s，
  `temp_retention_secs` 默认/本机 7200s；按 mtime 删除超过 retention 的 blob/临时文件，
  即最后 touch 后约 2h～2h05m；interval=0 关闭清理。宿主解析/读取 blob 参数会 touch mtime；
  插件拿到 path 后自行读不刷新 mtime，长任务需在 TTL 内读取或重新解析。
- 显式删除：`DELETE /api/v1/blobs/{id}`（forget_blob）、安装交接 `release/release_id`、
  `DELETE /api/v1/file/{id}`；S5 bridge blob 不随调用/run 结束自动释放，没有引用计数。

## 追加：彻底统一为 canonical `publish` 能力

- `webxui.publish` 成为 UI 与直接接口共用的唯一发布能力：入参带 `workspace` 走工作区发布
  （workspace_publish 装配 + template.build + `publish_app` 引擎），带 `id` 走 WebXUI 项目发布；
  `publish_app`/`publish_workspace` 保留为兼容别名。
- `publish_plan` 同时支持 `workspace` 与 `id`：workspace 时调用 `workspace_publish::assemble`
  得到依赖闭包并叠加 store 发布计划；不再要求前端传 `descriptors`/`flowDefinitions`/`packages`。
- 旧发布对话框的 `runJob` 从 `publish_app` 改为 `publish`；发布计划仍走 `publish_plan`。
- 验证：本机真实宿主 + headless Edge `publish-smoke.mjs` 再次失败 0；manifest 116 能力一致；
  flow 随包定义已切换到 callbacks（ADR-0023）。

## 仍待完成

- 发布异步化（BackgroundRuntime `accepted+task_id`/重启 interrupted/取消/审计）、真实
  store 签名/本地安装/回滚重装 E2E、本地未登记依赖组件的导出/提供者回退（当前服务端解析
  走 store；UI 不再上传本机 spk 作为兜底）仍需后续接线。
- 工作区/工作台发布 UI 的按钮与状态尚未接到统一接口；本轮统一的是旧项目发布对话框与
  服务端直接接口的装配入口。

## 追加：真实本地安装验证

- `e2e-install-app@0.1.0` 经 canonical `publish` 产出的签名 valid/trusted SPK 可用宿主
  `plugin install --strategy replace` 安装（列表出现，状态 stopped），并可用
  `plugin uninstall --purge --force` 清理；测试 flow/项目/catalog 包/索引已清理。
- 仍待：上一版本重装/回滚（需要 workspace releases 元数据与两个版本）与真实 store 远程签名发布。

## 追加：工作区发布与回滚重装真实验证

- 临时 complex 工作区（`webxui/current.json` + `package/flows/<app>.flow.json`，flow 带固定 `bindings:{}`）：
  `publish_plan {workspace}` 通过（1 flow、下一版本 0.1.0），两次 `publish {workspace}` 分别产出
  0.1.0 / 0.1.1，并写出 `releases/0.1.0.json`、`releases/0.1.1.json`；
  `wb_release_rollback_plan` 返回 `from_version=0.1.1, to_version=0.1.0, action=reinstall_previous,
  all_spk_exist=true`。
- 真实回滚重装：宿主依次 `plugin install` 0.1.1（列表显示 0.1.1）再 `plugin install` 0.1.0
  （列表显示 0.1.0），验证了上一版本重装（降级）路径；随后 `plugin uninstall --purge --force`，
  测试包/索引/项目/工作区已清理。
- 仍待：真实远程 store 签名发布（GitHub/Gitee）、工作区发布 UI 按钮、零依赖 app 清单与旧 catalog effect。
