# export · 通用报表导出（先提供 excel）

工具型插件：当前一个能力 `excel`（模板导出 `.xlsx`），模板 IR、数据绑定、显示层合并和公式求值都在共享库
[`sdk/report`](../../sdk/report) 里，后续的 `word` / `pdf` / `png` 导出复用同一套中间层。

## 能力

| 能力 | 说明 |
| --- | --- |
| `excel` | 导出 `.xlsx`：`type=template`（默认）按 xlsx/JSON 模板；`type=simple` 用 `rows`+`columns` 直接出表。省略 `output` 返回 `$blob`（服务模式，可给网页下载），否则写文件并返回 `{path, bytes, sheet, rows, merges, warnings}` |

参数（stdin JSON）：

```json
{
  "type": "template",
  "template": { "url": "https://…/tpl.xlsx" },
  "data": { "path": "D:/data/rows.json" },
  "output": "D:/out/report.xlsx",
  "sheet": "月报",
  "merge": [
    { "direction": "column", "columns": ["dept"], "key": ["dept"], "value": "first" }
  ]
}
```

- `type`：`template`（默认）或 `simple`。
- `template`（template 模式必填）：URL 字符串 / 文件路径字符串 / `{"url"}` / `{"path"}` / `{"json": {…}}` / 内联 JSON 模板。
  文件按内容识别：`PK` 开头按 xlsx 解析，否则按 JSON 模板解析。
- `data`（template 模式必填）：URL 字符串 / 文件路径字符串 / `{"url"|"path"|"json"}` / 内联 `{header, rows, footer}`，也可以直接给 `rows` 数组。
- `rows`（simple 模式必填）：对象行数组；`columns` 可选，字段名字符串或 `{key, title}`，省略时取第一行字段。首行自动写表头并加粗。
- `output`：输出 `.xlsx` 的路径（字符串或 `{"path": "…"}`）；建议绝对路径。**省略或 `null` 时不写文件，返回 `$blob`**（要求插件在 service 模式的宿主临时目录里运行）；此时 `filename` 指定下载文件名（默认 `report.xlsx` / `export.xlsx`，自动补 `.xlsx`）。
- `sheet`：template 模式默认找第一张带 `{{#body}}` / `{{/body}}` 的表；simple 模式默认 `Sheet1`。
- `merge`：显示层合并规则，见下。

URL 由插件自己用 `ureq` 下载（默认 60s 超时，最大 128 MiB）。

## 数据格式

```json
{
  "header": { "title": "销售月报", "month": "2026-12" },
  "rows": [
    { "dept": "华东", "name": "A", "qty": 2, "amount": 10.5 },
    { "dept": "华北", "name": "C", "qty": 4, "amount": 30 }
  ],
  "footer": { "note": "制表人" }
}
```

- `rows` 必须是对象数组；`header` / `footer` 可省略。
- 占位符 `{{字段}}`：header 带从 `data.header` 取，body 每行从 `data.rows[i]` 取，footer 带从 `data.footer` 取；
  取不到时回退到数据根对象。支持嵌套点路径（`{{summary.total}}`）。
- 整格就是一个 `{{字段}}` 时保留值类型（数字还是数字，布尔还是布尔）；混在文字里时转成字符串拼接。
- 缺字段会报错并点名单元格，不静默留空。

## Excel 模板（.xlsx）

模板是普通的 Excel 工作簿，由设计者在 Excel/LibreOffice 里排好版。约定：

- **三段带**：用整行标记 `{{#body}}`（开始）和 `{{/body}}`（结束）划出 body 模板行；
  两行标记上方是 header 带，下方是 footer 带。标记行本身在输出里去掉。
- **占位符**：任意单元格文本里的 `{{字段}}`，按所在带绑定数据。
- **行映射**：body 模板行按每条数据复制（模板里多行 body 会作为一组整体复制）；header/footer 位置随 body 长度平移。
- **公式**：模板里照常写 Excel 公式（在 Excel 里也能直接预览）。展开时按「模板行 → 输出行」的映射改写引用：
  - body 行里的 `=C4*D4` 每复制一行就指向对应的新行；
  - 页脚里写 `=SUM(C4:C4)`（引用 body 模板行），范围会扩成覆盖展开后的整个 body；
  - 范围写法要覆盖 body 模板行（例如 `C4:C4`），不要只写单个单元格引用。
- **样式**：calamine 0.40 的 `worksheet_style()` 读出的字体、填充、边框、对齐、数字格式、保护会转成跨格式样式重画；
  列宽、行高（含隐藏）由本插件另读 sheet XML 的 `<cols>` / `<row>` 补齐（并换算 OOXML 列宽里的 0.7109375 padding）。
- 模板自带的合并会保留，body 带里的合并随每条数据复制。

**不保留**（rust_xlsxwriter 只能写新工作簿，模板重画时不会带过去）：图片、图表、条件格式、数据验证、冻结窗格、打印设置。
模板请只用单元格值、样式、合并、列宽行高和公式。

## JSON 模板

和 xlsx 模板落到同一套中间层（`Template`：header/body/footer 三段带），不需要 Excel：

```json
{
  "sheet": "月报",
  "styles": { "title": { "bold": true, "font_size": 18, "align": "center" } },
  "columns": [ { "width": 18 }, { "width": 12 } ],
  "header": {
    "rows": [
      { "height": 26, "cells": [
        { "col": 1, "colspan": 3, "text": "销售月报", "style": "title" }
      ] },
      { "cells": [ { "col": 1, "text": "月份：{{month}}" } ] }
    ]
  },
  "body": {
    "rows": [
      { "cells": [
        { "col": 1, "text": "{{dept}}" },
        { "col": 2, "text": "{{qty}}" },
        { "col": 3, "formula": "=B{row}*2" }
      ] }
    ]
  },
  "footer": {
    "rows": [
      { "cells": [
        { "col": 1, "text": "合计" },
        { "col": 2, "formula": "=SUM(B{body.start}:B{body.end})" }
      ] }
    ]
  }
}
```

- 单元格字段：`col`（1 起始，可省略按顺序）、`text` / `value` / `formula` 三选一、
  `colspan` / `rowspan`、`style`（对象或 `styles` 里的名字）。
- 样式字段：`bold` `italic` `underline` `strikethrough` `font`/`font_name` `font_size`/`size` `color` `bg`/`background`/`fill`
  `align` `valign` `wrap` `number_format` `border` `border_color` `locked` `hidden`；颜色 `#RRGGBB`。
- JSON 模板的公式用行号占位符：`{row}`（当前输出行，1 起始）、`{body.start}`、`{body.end}`（body 第一行/最后一行，1 起始）。
- `columns` 可以有 `{"width": 18}`、`{"hidden": true}` 或直接写数字宽度。
- JSON 模板也可以带顶层 `"merge": […]` 合并规则。

## 显示层合并（`merge`）

合并只改显示：**body 行数不变**，被合并区域里除左上角以外的单元格值被清空并合并到左上角。每项规则：

| 字段 | 说明 |
| --- | --- |
| `direction` | `column`（默认，纵向合并连续行）或 `row`（横向合并同一行里相邻且值相同的列） |
| `columns` | 要合并的列：body 字段名（`"dept"`）或列字母（`"A"`），也可用 1 起始整数 |
| `key` | 判定哪些行/列同组的列；默认等于 `columns` |
| `value` | 合并后左上角保留/生成什么值：`first`（默认）/`last`/`nonempty`/`sum`/`count`/`avg`/`min`/`max`/`join` |
| `separator` | `join` 的分隔符，默认 `,`（去重后按原顺序拼） |

- `column`：连续多行在 `key` 列的值相等时，把这些行的 `columns` 单元格纵向合并。
- `row`：同一行里 `columns` 中相邻且值相等的单元格横向合并。
- 合并的 key 列必须是值格，不能是公式格；`sum`/`avg` 等聚合策略不能用于含公式的合并区域。
- **合并会清掉被覆盖单元格的原值**，而 `SUM` 只看得到留下来的左上角。合并规则在公式求值前应用，
  所以不要把参与 `SUM` 的列合并掉，或者把它的 `value` 设成 `sum`。规则之间/与模板合并区域重叠会报错。

## 公式

服务端用 `svcd-report` 的内置求值引擎算出结果，写文件时用 `Formula::set_result(...)`
把缓存值一并写入单元格：Excel 打开显示正确、calamine 等读取方立刻能读到算好的数。

支持：

- 运算符：`+ - * / ^`、`&`、比较 `= <> < > <= >=`、括号、百分号、一元负号；
- 引用：`A1`、`$A$1`、`A1:B2`、同表的 `Sheet!A1`；
- 函数：`SUM` `AVERAGE` `COUNT` `COUNTA` `MIN` `MAX` `ROUND` `ABS` `INT`
  `IF` `AND` `OR` `NOT` `CONCAT`/`CONCATENATE` `LEN` `LEFT` `RIGHT` `LOWER` `UPPER` `TRIM`。
- 不支持的函数、非法公式、循环引用会**报错并点名单元格**（不会写一个错的缓存值）。

## 构建与测试

```sh
# 共享中间层
cd sdk/report && cargo test

# 插件（4 个端到端测试：xlsx 模板、JSON 模板、URL 来源、错误参数）
cd plugins/export && cargo test

# 打包并安装（本机 Windows）
cd plugins/export
plugin-tools build --platform x86_64-pc-windows-msvc
plugin-tools check dist/export-0.1.0-x86_64-pc-windows-msvc.spk
plugin install dist/export-0.1.0-x86_64-pc-windows-msvc.spk
```

## 后续格式

`word` / `pdf` / `png` 能力会作为同一个插件的更多 capability 加入：它们复用 `svcd-report` 的
模板解析、布局映射、显示层合并和公式求值，只替换最后一步渲染器（当前只有 `plugins/export/src/xlsx.rs`）。
