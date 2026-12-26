# 发布历史与回滚计划（v1 主线票 13 领域切片）

## Status

Accepted（2026-12-26，主线票 13；发布历史/回滚计划领域能力已交付；宿主 manifest 查询、store 签名/本地安装/回滚重装已有 ADR 0022 的真实宿主追加验证；`publish`/`publish_app`/`publish_workspace` 改为 BackgroundRuntime accepted+task_id，见修订）。

## Context

S3（ADR-0011）已落地 `workspace_publish` 装配层与同步 `publish_workspace` 能力（template.build
组件 → 闭包 → 临时物化 → `publish_app` → store 发布 → 写 `releases/<version>.json`）。票 13
要求：G4 后异步任务发布、宿主插件 manifest 传递依赖查询、store 签名/本地安装/回滚重装 E2E、
发布元数据与 git、简单项目发布回归、幂等/审计。当前环境没有可运行的真实宿主/store/template
安装链路，本票先补发布历史/回滚计划领域能力与测试。

## Decision

1. **`wb_releases_list {project_id}`**：读取 `<workspace>/releases/*.json`（忽略非 json/无 version），
   按 `publishedAtMs` 再按 version 排序；返回 `releases`、`total`、`latest`、`previous`，每项带上
   `releasePath` 便于 UI/flow 定位。无发布时返回空数组与 null。
2. **`wb_release_rollback_plan {project_id, to_version?}`**：
   - 无 `to_version` 时取 default 上一版本（仅 1 个版本时报错）；指定版本不存在时报错；
   - 返回 `{from_version, to_version, action:"reinstall_previous", target(完整发布元数据),
     install:{requires_host_install:true, components, all_spk_exist, arguments}}`；
     `arguments` 在单组件时带 `path`（spk 路径）、`mode`、`platform`，多组件保留组件清单；
   - **只生成计划，不执行安装**；真实回滚由宿主按计划重装旧版本产物（不改写 git 历史，
     数据迁移走 `hooks.postInstall` 幂等，见 spec）。
3. **发布元数据来源**：继续使用 S3 `publish_workspace` 写出的 `releases/<version>.json`
   （appId/version/sourceRevision/publishedAtMs/mode/platform/target/components/flows/result），
   不新增第二份发布事实。发布仍是 `publish_workspace` 同步能力；异步化留后续。

## 验证

- `src/workbench/tests.rs::releases_history_and_rollback_plan_use_workspace_metadata`：
  临时工作区写 0.1.0/0.1.1 两个发布元数据与 spk 文件；list 返回 2 条、latest 0.1.1、previous 0.1.0；
  默认回滚计划 from 0.1.1 → 0.1.0、all_spk_exist=true、单组件 arguments.path 指向 spk；
  显式 to_version 0.1.1 生效；不存在版本 9.9.9 报错。
- workbench 测试累计 17 项通过；manifest 能力 114 项一致。

## 未完成（票 13 剩余；需后续接线/真实环境）

- `publish_workspace` 异步化（BackgroundRuntime `accepted+task_id`、重启 interrupted、幂等/取消/审计）
  未做，仍为同步能力。
- 宿主 `svcd.plugin_manifest`（传递依赖 manifest 查询）及 webxui 权限未加；外部依赖闭包仍依赖
  既有 descriptors/targets/store 链路。
- 真实 store 签名发布、本地安装（受限 `svcd.install` 权限）、上一版本重装/回滚 E2E、发布产物
  运行冒烟、失败/签名失败/安装失败分支、审计与幂等未验证；简单项目发布回归未在本票执行。
- assets/静态文件打包迁移未新增；外部依赖缺失的错误分支未专项测试。

## 修订（2026-12-26）：发布能力异步化

webxui 的 `publish`/`publish_app`/`publish_workspace` 已立即返回 `accepted + task_id`，实际工作由
`BackgroundRuntime` 的隔离 Webui 快照完成（独立导出目录/缓存，共享 Engine worker 池）；页面经
`wb_tasks_get` 轮询，任务重启标 `interrupted`。本 ADR 中“发布仍是同步能力 / 异步化留后续”的
描述由本条取代。同一应用/工作区的并发提交复用运行中的任务（返回原 task_id），避免同版本发布
竞态；发布任务不支持中途取消（`wb_tasks_cancel` 返回 `cancelled:false`），能力返回 accepted 后宿主
调用作业已结束，取消它不会停止后台发布。
