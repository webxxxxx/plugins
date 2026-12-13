# anydoc

本地文档转换插件：把 Word、PowerPoint、Excel、OpenDocument、RTF、EPUB、CSV 和 PDF
转成 GitHub-Flavored Markdown。引擎是 [firecrawl/anydoc](https://github.com/firecrawl/anydoc)
（Rust crate，MIT），全部在本机完成：不联网、不上传、不需要 Office 或 Python。

## 能力

| 能力 | 说明 |
|---|---|
| `convert` | `path` 是文档路径；返回 `{markdown, needsOcr, bytes}`，PDF 混排时另带 `pages` 与 `textPages` |
| `assemble` | `parts` 是 `[{page, markdown}]`；按页码拼成整份文档，返回 `{markdown, pages, bytes}` |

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

**插件之间没有调用通道**（宿主没有开放，`README.md` §“插件不互相调能力”），所以
这条路是 `examples/anydoc-to-markdown.flow.json` 里的 flow 编排，本插件不直接调
另一个插件。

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
