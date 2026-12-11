# 第三方组件

## Lightpanda Browser

- 版本：`1.0.7`
- 项目：<https://github.com/lightpanda-io/browser>
- 源码：<https://github.com/lightpanda-io/browser/tree/1.0.7>
- 许可：GNU Affero General Public License v3.0（全文见同目录 `Lightpanda-LICENSE`）

Lightpanda 以独立可执行文件的形式放在 `payload/bin/lightpanda-engine`，由本插件
通过子进程调用；插件本身不链接 Lightpanda 的代码。二进制来自官方 release：

<https://github.com/lightpanda-io/browser/releases/tag/1.0.7>

对应源代码可从上面的源码地址获得，满足 AGPL 对源码提供的要求。

## Noto Sans SC

- 版本：`main` 分支的 `Sans/Variable/TTF/Subset/NotoSansSC-VF.ttf`（构建时固定 SHA-256）
- 项目：<https://github.com/notofonts/noto-cjk>
- 许可：SIL Open Font License 1.1（全文见同目录 `NotoSansSC-OFL.txt`）

字体放在 `payload/fonts/NotoSansSC-VF.ttf`，只在截图（PNG/PDF）时通过
`lightpanda fetch --render-font` 加载，用来补齐 Lightpanda 内置 DejaVu 字体缺少的
中文字形。插件不修改字体文件。
