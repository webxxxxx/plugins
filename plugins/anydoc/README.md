# anydoc

本地文档转换插件：把 Word、PowerPoint、Excel、OpenDocument、RTF、EPUB、CSV 和 PDF
转成 GitHub-Flavored Markdown。引擎是 [firecrawl/anydoc](https://github.com/firecrawl/anydoc)
（Rust crate，MIT），全部在本机完成：不联网、不上传、不需要 Office 或 Python。

## 能力

| 能力 | 说明 |
|---|---|
| `convert` | `path` 是文档路径；返回 `{markdown, needsOcr, bytes}` |

```sh
plugin call anydoc convert --arguments '{"path":"D:\\inbox\\report.docx"}'
```

返回的 JSON：

- `markdown`：整份文档的 Markdown
- `needsOcr`：PDF 里有扫描页、anydoc 读不出来时为 `true`（此时 `markdown` 是空串）
- `pages` / `pageCount`：`needsOcr=true` 时给出待识别的页码与总页数
- `bytes`：Markdown 的 UTF-8 字节数

支持格式：`doc` `docx` `docm` `odt` `rtf` `epub` `pdf` `ppt` `pptx` `ppsx`
`xls` `xlsx` `xlsb` `ods` `odp` `csv`。格式按文件内容识别，扩展名只作兜底
（CSV 没有签名，必须靠扩展名）；PDF 里混排的图片与文本都按 anydoc 的模型输出。

## 扫描件：交给 ocr 插件

anydoc 不做 OCR。扫描或纯图片的 PDF 会返回 `needsOcr=true` 而不是“少几页的
Markdown”，这样调用方不会把缺页的结果当成完整文档。

**插件之间没有调用通道**（宿主没有开放，`README.md` §“插件不互相调能力”），所以
“OCR 部分接 ocr 插件”由 flow 编排完成，本插件不直接调另一个插件：

```
anydoc.convert ──成功──> 输出 Markdown
      │
      └─needsOcr──> ocr.ocr（同一份 PDF，ocr 插件自己按页光栅化并识别）
```

`examples/anydoc-to-markdown.flow.json` 就是这条 flow：

```sh
svc flow upsert examples/anydoc-to-markdown.flow.json
curl -s -X POST http://127.0.0.1:8787/api/v1/runs \
  -H 'content-type: application/json' \
  -d '{"flow":"anydoc-to-markdown","bindings":{},"input":{"path":"D:\\inbox\\scan.pdf"}}'
```

它的输出是 `{markdown, via}`：`via=anydoc` 表示 anydoc 直接转换，`via=ocr` 表示
扫描件走了 ocr 插件。要装 ocr 插件：`plugin install ocr-<version>-<platform>.spk`。

混排 PDF（几页有文字层、几页是扫描图）也会整份走 OCR：anydoc 对这类文档不返回
部分结果（缺页的输出不算完整），所以 flow 让 ocr 插件从第 1 页识别到最后一页。
只想识别扫描页时，直接调 `ocr.ocr` 并用 `pages` 选页。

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
