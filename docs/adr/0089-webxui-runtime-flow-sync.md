# 0089 flow 幂等同步核心抽到 webxui-app-runtime::flows

## 背景与事实

- WebXUI 插件的 `workbench/flows.rs` 实现了 flow 定义的幂等注册/清理：`sync_one` 比对已有定义，一致返回 unchanged，否则带 revision CAS upsert；`register`/`cleanup`/`sync_directory` 供启动随包同步与 `wb_flows_register/wb_flows_cleanup` 能力使用。
- 该实现是通用的宿主 flow/2.0 定义安装语义，不属于工作台业务；之前只存在于 WebXUI 插件内部。
- 打包成复合应用 `.spk` 的 flow（`package/flows/*.json` + manifest `flows[]`）由宿主 `AppFlowInstall` 在安装/升级/卸载时幂等安装，不需要应用 Rust 运行时重复实现。标准 spk 若携带 flow 依赖同样应由打包产物写进 manifest/package，而不是在 `src/main.rs` 里复制安装代码。
- 宿主 `svcd.flow_def_put` 等 flow 管理工具目前只授权给 `webxui` 插件；普通 app 插件不能自注册 flow，应用 flow 走宿主 manifest 安装。

## 决策

- `webxui-app-runtime` 新增 `flows` 模块：
  - `FlowSyncHost`（flow_def/put_flow/delete_flow）；
  - `PeerFlowHost` 通过 `Peer` 调用 `svcd.flow_def*`；
  - `sync_one` / `register` / `cleanup` / `sync_directory` / `sync_directory_with`（支持安装前改写定义，如工作台 max_model_steps）；
  - 单测覆盖幂等 unchanged、upsert、cleanup、目录同步与 transform。
- WebXUI 插件 `workbench/flows.rs` 的幂等注册/清理/目录同步改为调用 runtime 模块；保留 `FlowHost` 扩展 trait（含运行控制/截图）与 `wb_pipeline_start` 等工作台业务逻辑；`PeerFlowHost` 仍是 WebXUI 侧适配。
- 标准模板 `SDK_GIT_REV` 升级到包含 `flows` 模块的新 SDK commit；WebXUI 插件自身通过本地 path 依赖 runtime（位于插件仓库内）。
- 打包 spk 的 flow 安装继续由宿主 `AppFlowInstall` 幂等完成；后续标准 Svelte 发布若需要收集 flow 依赖，应在发布装配阶段把定义写进包内，而不是 app runtime 自注册。

## 验证

- runtime crate 单测 4 项通过（state + flow）。
- WebXUI 插件 flow 同步测试、standard_project 测试通过。
- 插件重新构建安装；导出源码 ZIP 使用新 git rev 可编译。
