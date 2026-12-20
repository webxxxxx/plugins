# Mermaid 随包文件说明

`mermaid.min.js` 是 [Mermaid](https://mermaid.js.org/) 官方发布版 `11.17.2` 的预构建
UMD 单文件（MIT，许可证见同目录 `LICENSE`），由上游直接发布为压缩产物；本仓库没有修改，
也不在本地重新打包。它作为内置 Mermaid 扩展的懒加载依赖随 Agent 插件分发，首次命中
`mermaid` 围栏后才加载。

- 版本：Mermaid 11.17.2（官方 npm 包 `mermaid@11.17.2` 的 `dist/mermaid.min.js`）
- 许可证：MIT（`LICENSE` 为上游原文件）
- SHA-256：`581ed7d74bd9048d0e3a91363927d72ef22942d7722546b27f7cc29e35390eb8`

这是 `README.md` §10.2 “vendor 只放源码”规则的明确例外：上游只提供该压缩构建，升级时
应整体替换该文件、`LICENSE` 与本说明中的版本/校验和，并运行 Agent 的 Mermaid UI 回归。
