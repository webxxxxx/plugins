# 工作区发布装配层：服务端闭包、组件构建与发布元数据

## Status

Accepted（2026-12-26，S3 前置 spike；完整端到端接线前的最小实现）。

## Context

现有发布链路（WebXUI 发布对话框）由浏览器拼装 `descriptors` / `flowDefinitions` / 依赖包：从宿主读取编辑器描述符与插件 manifest，取 flow 定义，把本机 `.spk` 上传成 blob，然后调 `publish_app`（`publish_project` → `template.build` → `store.publish`）。这条链路有三处缺口，使「走 UI 那套、经接口自动化」做不完整：

1. 服务端没有装配入口：工作区里的 `package/flows/` 与生成的 Rust 组件不在发布闭包里（`publish_project` 只认宿主描述符/传入的包 blob）；`publish_project` 不读工作区组件。
2. 长任务、重启中断、幂等、审计没有定义；`publish_app` 需要 300s/600s 的 template/store 调用。
3. 发布版本元数据、产物位置与回滚（重装上一版本）没有落盘约定；未签名本地安装需要 Admin 的 `svcd.install`。

## Decision

1. **新增 `workspace_publish` 装配模块**（webxui 插件内），并以新能力 `publish_workspace` 暴露。工作区布局固定为：
   - `<workspace>/webxui/current.json`：WebXUI 项目文件（`webxui-file/1`，含 `app` 元数据与页面）；
   - `<workspace>/package/flows/<app>.<flow>.json`：应用 flow 定义，**必须带固定 bindings**，id 必须以 `<app>.` 开头且与文件名一致；
   - `<workspace>/components/<id>/`：生成的 Rust 组件工程（`package/manifest.json` + `.plugin.json`），`id` 不能等于应用 id；至少有一个页面/flow 引用其能力，否则装配直接报错（不允许静默丢组件）。
2. **服务端装配 descriptors**（`assemble`）：
   - 从宿主只读管理接口取编辑器描述符（`svcd.flow_descriptors`）与宿主能力目标（`svcd.flow_targets`），把 `svcd`/`svc`/`file`/`script`/`url` 等宿主能力补成 hostProvided 能力行（与浏览器侧同一规则）；
   - 把工作区组件的 capabilities 加入能力行、把 manifest 视图加入 `plugins`；组件能力与宿主能力地址冲突直接报错；
   - 为工作区 flow 合成固定 bindings 描述符，并把固定 bindings 的 provider 展开为 flow 依赖（工作区组件 / 宿主插件能力行 / 宿主 target / 未知 provider 标记缺项）；
   - 用既有 `publish::plan` 算闭包与校验；计划里每个 flow 的定义由工作区文件或宿主 `svcd.flow_def` 补齐。
3. **组件构建与闭包**：`publish_workspace` 对每个工作区组件工程调 `template.build`（`verify: true`，目标平台），把产出的 `.spk` 作为 `packages` 条目（field 直接指向本地产物路径+大小）交给既有 `publish_app`；`closure_packages` 确保计划 `requirements` 里的每个工作区组件都有构建产物，外部依赖不在这层提供、由现有引擎走 store 下载回退。
4. **复用既有发布引擎**：`publish_workspace` 用 `workspace_file_id`（工作区路径的稳定哈希）把项目临时物化到 WebXUI files，带 `app`/`descriptors`/`flowDefinitions`/`packages` 调现有 `publish_app`，发布后清理物化文件（`bind_workspace` 落地前的替代；事实源仍在工作区）。simple 项目继续走原 UI 发布路径，不改。
5. **发布元数据**：成功后写 `<workspace>/releases/<version>.json`（原子替换）：`appId`、`version`、`sourceRevision`（`git rev-parse HEAD`，非 git 工作区为 null）、`publishedAtMs`、`mode`、`platform`、`target`、组件产物、flows 与发布结果摘要。`previous_release` 按 `publishedAtMs` 找上一版本，供回滚重装使用。
6. **本 spike 的限制（主线接线项）**：
   - 宿主插件 manifest 查询（`/api/v1/plugins/:id/manifest`）尚未走管理接口，装配只补工作区组件 manifest；宿主插件的传递依赖闭包在主线加 `svcd.plugin_manifest`（或等价只读工具）后补齐；
   - `publish_workspace` 同步执行、同步调用 `publish_app`；主线按 S2 的 `BackgroundRuntime`/长任务契约包成异步（accepted + task_id + 完成事件/flow 信号）；
   - 未签名本地安装（`allow_insecure_install`）与已签名安装、回滚重装：本 spike 只落 `previous_release` 与元数据，安装动作需 S1 的受限 install 权限/S3 后续接线；文档不把 Admin `svcd.install` 通用开放；
   - 工作区资源（assets）暂不迁移；临时物化不复制 assets；
   - 幂等键/重启中断的重试与审计在主线围绕 `BackgroundRuntime` 的 task 记录实现。

## Consequences

- 工作区应用（含 Rust 组件 + flows）可以由接口完成「装配 → 校验闭包 → 构建组件 → 走既有发布引擎发布到本地签名 store」，不再依赖浏览器拼装描述符/flow 定义/包字段；simple 项目原发布路径不变。
- 发布前即可发现三类问题：flow id 不在应用命名空间、组件未被引用、组件构建产物缺失；闭包始终包含工作区组件 spk 与 flow 文件。
- 复用 `publish::plan`/`publish::render_project`/`publish_app`，没有第二套闭包规则；新增的装配逻辑有独立模块与单测（5 项）与全量 webxui 测试（141 项）覆盖。
- 剩余端到端项（真实 daemon + store 签名发布 + 本地安装 + 回滚重装 + 异步/幂等）需在主线集成环境继续；本 spike 的 `publish_workspace` 能力已具备相同的服务端装配入口。
