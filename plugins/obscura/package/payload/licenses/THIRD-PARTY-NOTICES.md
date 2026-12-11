# 第三方组件

## Obscura

- 版本：`0.2.9`
- 项目：<https://github.com/h4ckf0r0day/obscura>
- 源码：<https://github.com/h4ckf0r0day/obscura/tree/v0.2.9>
- 许可：Apache License 2.0（全文见同目录 `Obscura-LICENSE`）

Obscura 以独立可执行文件的形式放在 `payload/bin/obscura-engine`（Windows 为
`obscura-engine.exe`），由本插件通过子进程调用；插件本身不链接 Obscura 的代码。
二进制来自官方 release：

<https://github.com/h4ckf0r0day/obscura/releases/tag/v0.2.9>

官方 Linux 构建要求 glibc 2.35+；Windows 包会同时带上 `vcruntime140.dll` 和
`vcruntime140_1.dll`。官方包内嵌 V8，V8 的 BSD 许可与版权信息随 Obscura 二进制
分发，详见上游源码树中的 `LICENSE` 与 `crates/` 内的第三方声明。

## Noto Sans SC

- 版本：`main` 分支的 `Sans/Variable/TTF/Subset/NotoSansSC-VF.ttf`（构建时固定 SHA-256）
- 项目：<https://github.com/notofonts/noto-cjk>
- 许可：SIL Open Font License 1.1（全文见同目录 `NotoSansSC-OFL.txt`）

字体放在 `payload/fonts/NotoSansSC-VF.ttf`，截图时通过
`obscura serve --font-dir payload/fonts` 加载，用来补齐 Obscura 渲染器缺少的
中文字形。插件不修改字体文件。
