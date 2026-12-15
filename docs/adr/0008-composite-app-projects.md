# 复合应用工程走现有发布管线，打包器仍是宿主 plugin bundle

- **Date:** 2026-12-16（修订：运行时由宿主直跑，包内不带 supervisor）
- **Status:** accepted
- **Related:** [webxui#135](https://github.com/webxxxxx/webxui/issues/135)（规格）、[plugins#68](https://github.com/webxxxxx/plugins/issues/68)（实施）

## Context

WebXUI 项目要发布为一个标准 `.spk`（复合应用包：UI + flow + 依赖插件 + 配置；子插件由 svcd 直接装载监督，运行时在 plugin-manager，不在包内带 supervisor）。用户要求沿用本仓现有 plugins 发布管线，由宿主 `plugin bundle` 支持打复合包，不在 webxui 里重写打包器。

现状：`plugin-tools build` 跑 `build.json` 的构建命令，再把 `package/` 交给宿主 `plugin bundle`；CI 的 `sign` job 用发布钥重签并 `plugin verify`；`package/` 是唯一打包根。

## Decision

1. WebXUI 的“发布”只导出**应用工程**：符合本仓插件目录布局（`.plugin.json`、`build.json`/`build.sh`、`package/`），其中 `package/` 含静态 UI 产物、manifest 骨架、flow 定义文件、依赖组件 `.spk`（完整包）或引用锁（精简包）。导出可下载 zip 或写到指定目录。
2. 发布继续走 `plugin-tools build` → 宿主 `plugin bundle`：`plugin bundle` 增加复合包模式，负责校验/解包依赖组件、聚合能力/flow/配置 tabs 的 manifest、重算 `files[]` 与签名；`plugin verify` 同时校验完整包与精简包；组件运行时由 svcd 直接提供，包内不注入 supervisor。
3. 本仓模板、插件工程布局文档、`plugin-tools` 与 CI 增加复合应用工程适配；CI 签名流程与发布钥不变。
4. WebXUI 不复制打包器；本地有 `plugin-tools` 时可在导出后顺手调用同一条构建命令。
5. 依赖 `.spk` 由导出端从本机 svcd 已安装版本导出（利用现有 export），不足平台从商店或用户提供目录取；缺平台或商城无版本在发布前报错列出。
6. 每个公共平台各出一个 `.spk`；平台取依赖交集。

## Considered alternatives

- 在 webxui 插件里实现 tar/manifest/签名打包：会复制宿主打包逻辑、两处分叉，否决。
- 新建独立发布管线：与现有 CI 签名/商店流程割裂，否决。

## Consequences

- 本仓新增一种应用工程布局的约定与文档/模板适配；
- 复合包装配与签名校验逻辑集中在宿主 `plugin bundle`；
- 跨仓依赖：组件运行时与复合包格式由 plugin-manager 提供（ADR-0067/0068），本仓只负责工程布局与发布到 `plugin bundle`。
