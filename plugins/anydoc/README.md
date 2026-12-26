# anydoc

本地文档转换插件：把 Word、PowerPoint、Excel、OpenDocument、RTF、EPUB、CSV 和 PDF
转成 GitHub-Flavored Markdown。引擎是 [firecrawl/anydoc](https://github.com/firecrawl/anydoc)
（Rust crate，MIT），全部在本机完成：不联网、不上传、不需要 Office 或 Python。

## 能力

| 能力 | 说明 |
|---|---|
| `convert` | `path` 是文档路径（或 `input` 收 `$blob`）；返回 `{markdown, needsOcr, bytes}`，PDF 混排时另带 `pages` 与 `textPages`；给 `images_dir` 时导出嵌入图片 |
| `assemble` | `parts` 是 `[{page, markdown}]`；按页码拼成整份文档，返回 `{markdown, pages, bytes}` |
| `clear_data` | 清空插件数据目录（`<plugin>/data`），返回 `{removed, bytes, failed}` |
| `bundle` | 把 Markdown 与导出的图片打成 zip 交回调用方（blob）：`markdown` 是字符串或 `$blob`，`dir` 是图片目录 |

```sh
plugin call anydoc convert --arguments '{"path":"D:\\inbox\\report.docx"}'
```

返回的 JSON：

- `markdown`：整份文档的 Markdown
- `needsOcr`：PDF 里有扫描页时为 `true`（此时 `markdown` 是空串）
- `pages` / `pageCount`：`needsOcr=true` 时给出待识别的页码（1 起）与总页数
- `textPages`：`needsOcr=true` 时其它页的 Markdown，`[{page, markdown}]`，交给 `assemble` 用
- `bytes`：Markdown 的 UTF-8 字节数

**纯文字 PDF 直接由 anydoc 出整份 Markdown**（与不带 OCR 的环境完全一致）；只有出现
扫描页时才走 `needsOcr` + `assemble` 的混合路径。

支持格式：`doc` `docx` `docm` `odt` `rtf` `epub` `pdf` `ppt` `pptx` `ppsx`
`xls` `xlsx` `xlsb` `ods` `odp` `csv`。格式按文件内容识别，扩展名只作兜底
（CSV 没有签名，必须靠扩展名）；PDF 里混排的图片与文本都按 anydoc 的模型输出。

## 扫描件：只把图片页交给 ocr，其余由 anydoc 出

anydoc 不做 OCR。一页扫描件会让整份 PDF 失败（缺页的输出不算完整），所以本插件
对 PDF 逐页判断：

```
anydoc.convert
  ├─ 全部页有文字层 → 直接出整份 Markdown
  └─ 有扫描页       → {needsOcr, pages:[5,7], textPages:[{page:1,markdown:…}, …]}
                        │
                        ├─ ocr.ocr 只识别 pages 那几页
                        │
                        └─ anydoc.assemble 把 textPages 与 OCR 结果按页码拼成整份
```

扫描页只做 OCR，文字页仍然是 anydoc 的 Markdown（标题层级、表格、列表都保留），
最后按原页码顺序拼成一份。跨页结构（跨页表格、脚注、目录链接）在混合路径里会退化成
逐页拼接——纯文字 PDF 不走这条路，没有这个损失。

跨插件调用可以经宿主 `svcd.call` 桥（core 或其他插件，不能调自己；见仓库 README 的
`Peer` 一节），也可以交给 flow 编排。这个示例选择用 `examples/anydoc-to-markdown.flow.json`
做多步编排与重试，本插件不直接耦合另一个插件。

`examples/anydoc-to-markdown.flow.json` 就是这条 flow：

```sh
svc flow upsert examples/anydoc-to-markdown.flow.json
curl -s -X POST http://127.0.0.1:8787/api/v1/runs \
  -H 'content-type: application/json' \
  -d '{"flow":"anydoc-to-markdown","bindings":{},"input":{"path":"D:\\inbox\\scan.pdf"}}'
```

它的输出是 `{markdown, via}`：

- `via=anydoc`：整份直接转换（Office 文档、纯文字 PDF）
- `via=ocr`：整份都是扫描页，文字全来自 OCR
- `via=anydoc+ocr`：文字页来自 anydoc，扫描页来自 ocr，按页码拼回整份

要装 ocr 插件：`plugin install ocr-<version>-<platform>.spk`。

## 网页

`payload/web/index.html` 是一个不依赖别处的页面，宿主反代到
`/plugin-ui/anydoc/<token>/`（令牌用 `POST /api/v1/plugins/anydoc/ui-token` 取）：

1. 选择或拖入文档 → 页面用 `POST /api/v1/blobs` 上传（流式落盘，不走 1 MiB 的
   能力帧），拿到 `sha256:…`；
2. 调 `convert` 时参数是 `{"input": {"$blob": "<id>"}}`，宿主把它物化成
   `{path, size}`，插件读那份临时文件；
3. 转换结果直接在页面里预览并下载：没有图片时下载 `<原名>.md`；勾了导出图片且
   确实有图时，先把 Markdown 传成 blob，再调 `bundle` 把 `名称.md` 与 `images/*`
   打成一个 zip 下载（都是浏览器落盘，服务端不留文件）。md 里的链接就是
   `images/1.png`，解压后与 zip 内的 `images/` 对应，预览能显示图片；
4. 勾了“同时导出图片”时 `images_dir` 是相对路径，落到 `<plugin>/data/images/<时间戳>/`；
5. `清空数据目录` 调 `clear_data`，删 `<plugin>/data` 下的所有内容（目录本身和
   插件配置都保留）。

网页只做直接转换：扫描件 PDF 会提示用 `anydoc-to-markdown` flow（OCR 需要 ocr 插件）。

## 配置

`config/config.json`：

```json
{
  "read_root": "",
  "max_bytes": 67108864
}
```

- `read_root` 留空表示不做路径边界；设置后相对路径从该目录解析，绝对路径必须落在
  该目录内。
- `max_bytes` 是单个文档的大小上限（默认 64 MiB）。anydoc 会把整份文件读进内存，
  所以它也是内存闸门：超过就拒绝，不去试解析。

`images_dir` 的解析顺序：绝对路径按 `read_root` 判边界；相对路径先按 `read_root`
拼，没有 `read_root` 就落到插件数据目录 `<plugin>/data/`（网页用的就是这条）。

**Markdown 里的图片链接固定写成 `images/<文件名>`**，与磁盘上的目录名无关：
`bundle` 打包时 zip 内同样是 `images/<文件名>`，解压后 md 与图片在同一层，
Markdown 预览器能直接显示。

图片在 Markdown 里的位置：渲染器只把嵌入图片写成 alt 文本，所以按块定位——
独占一段的图片（alt 即该段文字）原地替换成 `![alt](图片)`；段里有文字就插在这段
文字之后；图片没有 alt、整段只有图片时，插在上一个块结束的位置（文档顺序不变）。
一个块在 Markdown 里找不到时才进 `skipped`，不会静默丢图。

`--check-config` 会校验上面的键（`plugin editconfig` 保存前宿主会跑一次）。

## 双模式

清单里 `modes: ["service", "tool"]`：

- **service**：宿主常驻一个进程，`notify` 就绪，调用走协议通道；适合 flow 反复转换。
- **tool**：停着的时候按需起一次 `<exec> convert`，读完 stdin 的一次调用就退出；
  适合 MCP/CLI 偶尔转一份文件。

两条路径共用同一份 `convert` 实现。

## 构建

```sh
plugin-tools build --dir plugins/anydoc --platform x86_64-pc-windows-msvc
```

`package/` 是唯一打包根；`target/`、`dist/` 不进包。第三方许可见
`package/payload/licenses/anydoc-LICENSE`（anydoc 与它的直接依赖都是 MIT/Apache-2.0）。
