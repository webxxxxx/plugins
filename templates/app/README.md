# __NAME__

复合应用工程（没有语言构建步骤）：`package/payload/web/` 放 AOT 静态 UI，`package/flows/` 放自带 flow 定义，依赖插件按平台放在 `platforms/<triple>/components/*.spk`。

```sh
# 单平台开发：默认打精简包，--fat 打完整包
plugin-tools build --platform x86_64-unknown-linux-musl
plugin-tools build --platform x86_64-unknown-linux-musl --fat
```

`.plugin.json` 的 `bundle` 写 `fat` 或 `thin`（默认），发布流水线沿用这个选择。`package/manifest.json` 没有外层 `exec`，能力/flow/配置 tabs 由宿主 `plugin bundle` 从依赖组件聚合。
